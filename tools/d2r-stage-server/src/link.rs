//! The server end of the stage's control channel (`d2r_stage_scene::control`): the client's hello, its world-ready
//! and recorded-frame reports, and the server's messages (arm, hero steps, verdict, close).

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use d2r_stage_scene::control::{Down, Up, PROTOCOL};

/// Accepts one connection on `listener` before `deadline` (polled, so a client that never comes ends the run).
pub fn accept_until(listener: &TcpListener, deadline: Instant, what: &str) -> Result<TcpStream, String> {
    listener.set_nonblocking(true).map_err(|e| format!("{what}: {e}"))?;
    loop {
        match listener.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false).map_err(|e| format!("{what}: {e}"))?;
                s.set_nodelay(true).ok();
                return Ok(s);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(format!("{what}: nobody connected in time"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("{what}: {e}")),
        }
    }
}

/// How long the client may take to say hello after it connected.
const HELLO_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Link {
    writer: Mutex<TcpStream>,
    ready: AtomicBool,
    frame: AtomicU32,
    /// The client said bye or its control connection ended.
    gone: Arc<AtomicBool>,
    /// The client's run folder (its `--out`).
    pub out: PathBuf,
}

impl Link {
    /// Accepts the client's control connection and reads its hello; the reader thread then tracks the client.
    pub fn accept(listener: &TcpListener, deadline: Instant) -> Result<Arc<Link>, String> {
        Self::accept_with(listener, deadline, HELLO_TIMEOUT)
    }

    fn accept_with(listener: &TcpListener, deadline: Instant, hello_timeout: Duration) -> Result<Arc<Link>, String> {
        let stream = accept_until(listener, deadline, "the client's control connection")?;
        stream.set_read_timeout(Some(hello_timeout)).ok();
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| format!("control socket: {e}"))?);
        let mut first = String::new();
        reader.read_line(&mut first).map_err(|e| format!("the client's hello: {e}"))?;
        let out = match Up::parse(first.trim_end()) {
            Ok(Up::Hello { version, out }) if version == PROTOCOL => PathBuf::from(out),
            Ok(Up::Hello { version, .. }) => return Err(format!("the client speaks control protocol {version}, this server {PROTOCOL}")),
            other => return Err(format!("the client's first control line is not a hello: {other:?}")),
        };
        // The reader is a duplicated socket handle: on Windows it keeps the options it was cloned with, so its own
        // timeout is cleared (the original's too, for symmetry). The world can take far longer than 20 s to be ready.
        reader.get_ref().set_read_timeout(None).map_err(|e| format!("control socket: {e}"))?;
        stream.set_read_timeout(None).ok();
        let link = Arc::new(Link {
            writer: Mutex::new(stream),
            ready: AtomicBool::new(false),
            frame: AtomicU32::new(0),
            gone: Arc::new(AtomicBool::new(false)),
            out,
        });
        let l = link.clone();
        std::thread::Builder::new()
            .name("stage-control".into())
            .spawn(move || {
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Err(e) => {
                            eprintln!("STAGE server: the control channel failed: {e}");
                            break;
                        }
                        Ok(_) => match Up::parse(line.trim_end()) {
                            Ok(Up::Ready) => l.ready.store(true, Ordering::Release),
                            Ok(Up::Frame(n)) => {
                                l.frame.fetch_max(n, Ordering::AcqRel);
                            }
                            Ok(Up::Bye) => break,
                            Ok(Up::Hello { .. }) => eprintln!("STAGE server: a second hello ignored"),
                            Err(e) => eprintln!("STAGE server: {e}"),
                        },
                    }
                }
                l.gone.store(true, Ordering::Release);
            })
            .map_err(|e| format!("control thread: {e}"))?;
        Ok(link)
    }

    pub fn send(&self, m: &Down) -> Result<(), String> {
        let mut w = self.writer.lock().map_err(|_| "the control writer lock is poisoned".to_string())?;
        w.write_all(format!("{}\n", m.line()).as_bytes()).map_err(|e| format!("control write ({}): {e}", m.line()))
    }

    /// Starts the recording at frame 0.
    pub fn arm(&self, total: u32) -> Result<(), String> {
        self.frame.store(0, Ordering::Release);
        self.send(&Down::Arm(total))
    }

    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// Frames the client has recorded since `arm`.
    pub fn frame(&self) -> u32 {
        self.frame.load(Ordering::Acquire)
    }

    pub fn gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_stage_scene::control::HeroStep;

    #[test]
    fn the_link_reads_hello_ready_frames_and_bye() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            writeln!(s, "{}", Up::Hello { version: PROTOCOL, out: "C:/runs/a b".into() }.line()).unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            assert_eq!(Down::parse(line.trim_end()).unwrap(), Down::Arm(9));
            writeln!(s, "ready\nframe 3\nframe 2\nbogus").unwrap();
            line.clear();
            r.read_line(&mut line).unwrap();
            assert_eq!(Down::parse(line.trim_end()).unwrap(), Down::Hero(HeroStep::Hover(None)));
            writeln!(s, "bye").unwrap();
        });
        let link = Link::accept(&listener, Instant::now() + Duration::from_secs(10)).unwrap();
        assert_eq!(link.out, PathBuf::from("C:/runs/a b"));
        link.arm(9).unwrap();
        let t = Instant::now();
        while link.frame() < 3 && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(link.ready());
        assert_eq!(link.frame(), 3, "a late smaller count never moves the clock back");
        link.send(&Down::Hero(HeroStep::Hover(None))).unwrap();
        client.join().unwrap();
        while !link.gone() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(link.gone());
    }

    /// Regression (GPU run 1, 1212): the hello's read timeout stayed on the reader's duplicated socket handle, so a
    /// world that took longer than it to be ready ended the link ("the client left before its world was ready").
    #[test]
    fn the_hello_timeout_does_not_end_a_quiet_link() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            writeln!(s, "{}", Up::Hello { version: PROTOCOL, out: "x".into() }.line()).unwrap();
            std::thread::sleep(Duration::from_millis(900));
            writeln!(s, "ready").unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let link = Link::accept_with(&listener, Instant::now() + Duration::from_secs(10), Duration::from_millis(200)).unwrap();
        let t = Instant::now();
        while !link.ready() && !link.gone() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(link.ready(), "the link ended while the client was quiet");
        client.join().unwrap();
    }

    #[test]
    fn a_wrong_protocol_or_no_client_is_an_error() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let err = Link::accept(&listener, Instant::now() + Duration::from_millis(100)).err().unwrap();
        assert!(err.contains("nobody connected"), "{err}");
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            writeln!(s, "hello 99 x").unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        let err = Link::accept(&listener, Instant::now() + Duration::from_secs(10)).err().unwrap();
        assert!(err.contains("protocol 99"), "{err}");
        client.join().unwrap();
    }
}
