//! The launcher's session log.
//!
//! One file per launch in `%LOCALAPPDATA%\d2r-client\logs` (else the temp folder), named
//! `realm-<UTC stamp>-<pid>.log`. It holds the client and launcher revisions, the stage names,
//! the realm message trace (direction, protocol, id and length only), the client's stderr and
//! its world-load markers. Prompts, account names and passwords never reach it; a client line
//! that could carry the game ticket or a password is replaced by a placeholder. At 4 MiB the
//! file moves to `.start.log` once and later to `.previous.log`, as in the C# log.
//!
//! The logs were in `%LOCALAPPDATA%\D2RVS\logs` before. They stay there and
//! are not copied (diagnostics, up to gigabytes on a test host): when the new folder is made, the old one gets a
//! note file that names it and the first log says where the older logs are ([`note_older_logs`]).

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
pub const OMITTED: &str = "[credential-bearing diagnostic omitted]";

struct Writer {
    file: File,
    written: u64,
    rotated: bool,
}

pub struct RunLog {
    writer: Mutex<Option<Writer>>,
    path: Option<PathBuf>,
}

impl RunLog {
    /// Opens a new log and announces its path on stderr.
    pub fn open() -> Arc<RunLog> {
        let name = format!("realm-{}-{}.log", utc(false), std::process::id());
        let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from);
        let roots = [local.clone(), Some(std::env::temp_dir())];
        for root in roots.into_iter().flatten() {
            let folder = log_folder(&root);
            let fresh = !folder.exists();
            if fs::create_dir_all(&folder).is_err() {
                continue;
            }
            let older = if fresh { local.as_deref().and_then(|l| note_older_logs(l, &folder)) } else { None };
            let path = folder.join(&name);
            if let Ok(file) = OpenOptions::new().write(true).create_new(true).open(&path) {
                eprintln!("Session log: {}", path.display());
                let log = Arc::new(RunLog { writer: Mutex::new(Some(Writer { file, written: 0, rotated: false })), path: Some(path) });
                if let Some(line) = older {
                    eprintln!("{line}");
                    log.note(&line);
                }
                return log;
            }
        }
        eprintln!("Could not open a session log in LocalAppData or TEMP. Diagnostics will appear in this console.");
        Self::disabled()
    }

    /// A log that writes nothing (`--check`, `--help`, tests).
    pub fn disabled() -> Arc<RunLog> {
        Arc::new(RunLog { writer: Mutex::new(None), path: None })
    }

    pub fn note(&self, text: &str) {
        let mut guard = self.writer.lock().unwrap_or_else(|p| p.into_inner());
        let Some(writer) = guard.as_mut() else { return };
        let line = format!("{} {text}\n", utc(true));
        let result = (|| -> io::Result<()> {
            if writer.written >= CHUNK_BYTES {
                if let Some(path) = &self.path {
                    rotate(writer, path)?;
                }
            }
            writer.file.write_all(line.as_bytes())?;
            writer.written += line.len() as u64;
            Ok(())
        })();
        if result.is_err() {
            *guard = None;
            eprintln!("Session log write failed. Diagnostics will continue in this console.");
        }
    }

    pub fn stage(&self, stage: &str) {
        self.note(&format!("Stage: {stage}"));
    }

    /// Records the exit code; on failure points at the log.
    pub fn finish(&self, code: u8) -> u8 {
        self.note(&format!("Launcher exit {code}"));
        if code != 0 {
            if let Some(path) = &self.path {
                eprintln!("Session ended with exit {code}. Log: {}", path.display());
            }
        }
        code
    }

    /// Forwards the child's piped stdout and stderr to this console and the log.
    pub fn attach(self: &Arc<Self>, child: &mut Child) -> Vec<JoinHandle<()>> {
        let child_pid = child.id();
        let timing_run = std::env::var("D2R_EXIT_TIMING_RUN").ok().filter(|value|
            value.len() == 32 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        let mut readers = Vec::new();
        if let Some(stderr) = child.stderr.take() {
            let run = timing_run.clone();
            let log = Arc::clone(self);
            readers.push(thread::spawn(move || {
                let (console, relay) = console_relay(io::stderr());
                let end = log.read_stderr(stderr, &console);
                if let Some(run) = run { log_pipe_end(&log, &run, child_pid, "stderr", end); }
                finish_console_relay(console, relay);
            }));
        }
        if let Some(stdout) = child.stdout.take() {
            let run = timing_run.clone();
            let log = Arc::clone(self);
            readers.push(thread::spawn(move || {
                let (console, relay) = console_relay(io::stdout());
                let end = log.read_stdout(stdout, &console);
                if let Some(run) = run { log_pipe_end(&log, &run, child_pid, "stdout", end); }
                finish_console_relay(console, relay);
            }));
        }
        readers
    }

    fn read_stderr(&self, stream: impl Read, console: &SyncSender<String>) -> io::Result<()> {
        each_line(stream, |line| {
            let shown = redacted(line);
            self.note(&format!("client stderr: {shown}"));
            if !line.starts_with("[d2gs-header]") {
                forward_to_console(console, shown);
            }
        })
    }

    fn read_stdout(&self, stream: impl Read, console: &SyncSender<String>) -> io::Result<()> {
        each_line(stream, |line| {
            let shown = redacted(line);
            if line.starts_with("D2GS LoadSuccess, ") || line == "D2GS world loaded." || line.starts_with("world ") {
                self.note(&format!("client: {shown}"));
            }
            forward_to_console(console, shown);
        })
    }
}

// The launcher may itself have a piped console. Keep its writes off the threads
// draining the client, including when the launcher console stops reading.
fn console_relay(mut output: impl Write + Send + 'static) -> (SyncSender<String>, Option<JoinHandle<()>>) {
    let (send, recv) = mpsc::sync_channel::<String>(256);
    let relay = thread::Builder::new()
        .name("client console relay".into())
        .spawn(move || {
            for line in recv {
                if writeln!(output, "{line}").is_err() {
                    break;
                }
            }
        })
        .ok();
    (send, relay)
}

fn forward_to_console(send: &SyncSender<String>, line: &str) {
    // A full queue skips the console copy. Session log entries are written by the reader.
    let _ = send.try_send(line.to_owned());
}

fn finish_console_relay(send: SyncSender<String>, relay: Option<JoinHandle<()>>) {
    drop(send);
    if let Some(relay) = relay {
        // Give normal consoles time to flush their tail without holding up child exit
        // if the console was abandoned. Dropping the handle detaches a blocked write.
        let deadline = std::time::Instant::now() + Duration::from_millis(200);
        while !relay.is_finished() && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
    }
}

fn rotate(writer: &mut Writer, path: &Path) -> io::Result<()> {
    let segment = path.with_extension(if writer.rotated { "previous.log" } else { "start.log" });
    writer.file.flush()?;
    let file = OpenOptions::new().write(true).create_new(true).open(path.with_extension("next.log"))?;
    let old = std::mem::replace(&mut writer.file, file);
    drop(old);
    if writer.rotated && segment.exists() {
        fs::remove_file(&segment)?;
    }
    fs::rename(path, &segment)?;
    fs::rename(path.with_extension("next.log"), path)?;
    writer.rotated = true;
    writer.written = 0;
    Ok(())
}

// Sample at the reader boundary, before the console relay tail and the log writer lock.
fn log_pipe_end(log: &RunLog, run: &str, child: u32, stream: &str, end: io::Result<()>) {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" { fn QueryPerformanceCounter(value: *mut i64) -> i32; }
        let mut qpc = 0i64;
        if unsafe { QueryPerformanceCounter(&mut qpc) } == 0 { return; }
        let (result, os_error) = match end {
            Ok(()) => ("eof", 0),
            Err(error) => ("read_error", error.raw_os_error().unwrap_or(-1)),
        };
        let wrapper = std::process::id();
        log.note(&format!("EXIT_PIPE_V1 run={run} wrapper={wrapper} child={child} stream={stream} result={result} os_error={os_error} qpc={qpc}"));
    }
    #[cfg(not(windows))]
    let _ = (log, run, child, stream, end);
}

fn each_line(stream: impl Read, mut f: impl FnMut(&str)) -> io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return Ok(()),
            Err(error) => return Err(error),
            Ok(_) => {
                while matches!(line.last(), Some(b'\n' | b'\r')) {
                    line.pop();
                }
                f(&String::from_utf8_lossy(&line));
            }
        }
    }
}

pub fn redacted(line: &str) -> &str {
    if is_sensitive(line) { OMITTED } else { line }
}

/// Check both plain text and quoted argument lists. The ticket also occurs as
/// positional arguments, without a field name, in the client's play/attach command.
pub fn is_sensitive(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let keywords = ["--pwd", "--id", "--server", "--key", "--war3-key", "password", "ticket", "token", "hash", "account", "unique_name"];
    for keyword in keywords {
        let mut from = 0;
        while let Some(at) = lower[from..].find(keyword) {
            from += at + keyword.len();
            let rest = lower[from..].trim_start_matches(['"', '\'']);
            if rest.starts_with(['=', ':', ',']) || (rest.starts_with(char::is_whitespace) && !rest.trim_start().is_empty()) {
                return true;
            }
        }
    }
    for verb in ["play", "attach", "d2gs", "mcp", "server", "realmd", "pvpgn"] {
        let mut from = 0;
        while let Some(at) = lower[from..].find(verb) {
            let start = from + at;
            let end = start + verb.len();
            let word_start = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let rest = &lower[end..];
            let gap = rest.len() - rest.trim_start_matches([' ', '\t', '"', '\'', ',', '[', ':', '=']).len();
            if word_start && gap > 0 && ipv4_port(&rest[gap..]) {
                return true;
            }
            from = end;
        }
    }
    false
}

fn ipv4_port(text: &str) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    for part in 0..4 {
        let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if !(1..=3).contains(&digits) {
            return false;
        }
        i += digits;
        let separator = if part < 3 { b'.' } else { b':' };
        if b.get(i) != Some(&separator) {
            return false;
        }
        i += 1;
    }
    b.get(i).is_some_and(u8::is_ascii_digit)
}

/// The log folder below a local application data folder (`%LOCALAPPDATA%\d2r-client\logs`).
pub fn log_folder(root: &Path) -> PathBuf {
    root.join("d2r-client").join("logs")
}

/// The note file left in the older log folder.
pub const OLDER_NOTE: &str = "d2r-client-logs-moved.txt";

/// When `<local>\D2RVS\logs` (the older log folder) exists: writes a note there that names `new` and
/// returns the line for the first log. The older logs are not moved or changed.
pub fn note_older_logs(local: &Path, new: &Path) -> Option<String> {
    let old = local.join("D2RVS").join("logs");
    if !old.is_dir() {
        return None;
    }
    let text = format!(
        "d2r-client writes its session logs to\r\n  {}\r\nsince {}. The logs in this folder are kept as they were;\r\n\
         delete them by hand when they are no longer needed.\r\n",
        new.display(),
        utc(true)
    );
    let noted = fs::write(old.join(OLDER_NOTE), text).is_ok();
    Some(format!(
        "Older session logs stay in {}{}",
        old.display(),
        if noted { "" } else { " (the note file there could not be written)" }
    ))
}

/// UTC time: ISO 8601 with milliseconds, or the compact file-name form.
pub fn utc(iso: bool) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format_utc(now.as_secs(), now.subsec_millis(), iso)
}

fn format_utc(seconds: u64, millis: u32, iso: bool) -> String {
    let days = (seconds / 86_400) as i64;
    let rem = seconds % 86_400;
    let (hour, minute, second) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // Days to civil date (H. Hinnant, "chrono-Compatible Low-Level Date Algorithms", public).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if iso {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    } else {
        format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}-{millis:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_formats() {
        assert_eq!(format_utc(0, 0, true), "1970-01-01T00:00:00.000Z");
        // 2026-11-28 03:44:46.123 UTC
        assert_eq!(format_utc(1_795_837_486, 123, true), "2026-11-28T03:44:46.123Z");
        assert_eq!(format_utc(1_795_837_486, 7, false), "20261128-034446-007");
        assert_eq!(format_utc(951_782_400, 0, true), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn sensitive_lines_are_detected() {
        for line in [
            "starting play 192.0.2.43:4000 0 29268 1 Name",
            "args [\"attach\", \"192.0.2.1:4000\", \"0\"]",
            "password: <value>",
            "D2R_REALM_GAME_PASSWORD=<value>",
            "D2R_REALM_PASSWORD=<value>",
            "game token 29268",
            "game_hash=5",
            "D2GS 192.0.2.1:4000",
            "MCP 192.0.2.2:6113",
            "server: 192.0.2.3:6112",
            "account=fixture",
            "GameTicket { address: 192.0.2.1, game_token: 7 }",
            "token 0xabcd",
            "hash=0xabcdef",
            r#"{"password":"synthetic-secret"}"#,
            r#"args ["--pwd", "synthetic-secret"]"#,
            "--id fixture",
            "--server example.invalid",
            "--pwd <value>",
            "ticket 1234",
        ] {
            assert!(is_sensitive(line), "{line}");
        }
        for line in [
            "[d2gs-header] s2c 0x01 len 1",
            "D2GS world loaded.",
            "display 1920x1080",
            "replay 192.0.2.2:5",
            "password",
            "play the game",
        ] {
            assert!(!is_sensitive(line), "{line}");
        }
    }

    #[test]
    fn both_client_streams_and_launcher_failure_log_omit_secrets() {
        let dir = std::env::temp_dir().join(format!("d2r-realm-relay-{}-{}", std::process::id(), utc(false)));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("session.log");
        let file = File::create(&path).unwrap();
        let log = Arc::new(RunLog {
            writer: Mutex::new(Some(Writer { file, written: 0, rotated: false })),
            path: Some(path.clone()),
        });
        // The channel is the input of the real console writer. Exercise the same
        // line decoding, filtering and log selection as attach, including an unterminated tail.
        let (console, received) = mpsc::sync_channel(16);
        log.read_stdout(
            b"ordinary output\r\nD2GS world loaded.\r\nworld game_hash=synthetic-secret\nplay 192.0.2.5:4000 123 456 1 Fixture\n--pwd synthetic-secret".as_slice(),
            &console,
        ).unwrap();
        assert_eq!(received.try_iter().collect::<Vec<_>>(), ["ordinary output", "D2GS world loaded.", OMITTED, OMITTED, OMITTED]);
        log.read_stderr(
            b"[d2gs-header] s2c 0x01 len 1\nconnection lost\nD2R_REALM_GAME_PASSWORD=synthetic-secret\nattach 192.0.2.5:4000 123 456 1 Fixture".as_slice(),
            &console,
        ).unwrap();
        assert_eq!(received.try_iter().collect::<Vec<_>>(), ["connection lost", OMITTED, OMITTED]);

        let client = dir.join("d2r-client.exe");
        fs::write(&client, b"fixture").unwrap();
        fs::write(dir.join(crate::launch::MANIFEST), "# fixture\nsource synthetic-secret\n").unwrap();
        let args = ["--client", client.to_str().unwrap(), "--dry-run", "--id", "fixture-account", "--charslot", "1", "--pwd", "fixture-password"];
        assert_eq!(crate::launch::run_with_log(&args.map(String::from), &log), 1);
        drop(log);
        let text = fs::read_to_string(path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        for marker in ["synthetic-secret", "fixture-account", "fixture-password", "192.0.2.5", "ordinary output"] {
            assert!(!text.contains(marker), "{text}");
        }
        assert!(text.contains("client: D2GS world loaded.") && text.contains("client stderr: connection lost"));
        assert!(text.contains("client stderr: [d2gs-header]") && text.matches(OMITTED).count() == 3);
        assert!(text.contains("Client preflight: Invalid d2r-realm.manifest entry on line 2."));
        assert!(text.contains("Launcher exit 1"));
    }

    #[test]
    fn log_writes_and_rotates() {
        let dir = std::env::temp_dir().join(format!("d2r-realm-runlog-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("realm-test.log");
        let file = OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        let log = RunLog { writer: Mutex::new(Some(Writer { file, written: CHUNK_BYTES, rotated: false })), path: Some(path.clone()) };
        log.stage("Account input");
        log.note("second");
        assert!(path.with_extension("start.log").exists());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(" Stage: Account input\n") && text.ends_with(" second\n"), "{text}");
        drop(log);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn logs_go_to_the_client_folder_and_older_logs_get_a_note() {
        let local = std::env::temp_dir().join(format!("d2r-realm-runlog-folders-{}", std::process::id()));
        let _ = fs::remove_dir_all(&local);
        let new = log_folder(&local);
        assert_eq!(new, local.join("d2r-client").join("logs"));
        // no older folder: nothing to say, nothing made
        assert_eq!(note_older_logs(&local, &new), None);
        assert!(!local.join("D2RVS").exists());
        // an older folder: a note, the older logs unchanged
        let old = local.join("D2RVS").join("logs");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("realm-old.log"), "old log").unwrap();
        let line = note_older_logs(&local, &new).unwrap();
        assert!(line.starts_with("Older session logs stay in ") && line.ends_with("logs"), "{line}");
        let note = fs::read_to_string(old.join(OLDER_NOTE)).unwrap();
        assert!(note.contains(&new.display().to_string()), "{note}");
        assert_eq!(fs::read_to_string(old.join("realm-old.log")).unwrap(), "old log");
        assert_eq!(fs::read_dir(&old).unwrap().count(), 2);
        fs::remove_dir_all(&local).unwrap();
    }
}
