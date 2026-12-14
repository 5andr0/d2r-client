//! The stage's control channel: one text line per message on a second loopback TCP connection between the client
//! (`d2r-client stage`) and the stand-in server (`d2r-stage-server`). The game connection carries only 1.14d frames;
//! everything a stage run needs beyond them goes here: the world ready, the recording clock and the hero's steps.
//!
//! ```text
//! server stdout  STAGE-SERVER listening game 127.0.0.1:P control 127.0.0.1:Q    (once both sockets listen)
//! client         hello 1 <out dir>          first line on the control connection
//! server         scene <fps> <frames> <ui 0|1> <name>
//! client         ready                      the world is resident with the hero (once)
//! server         arm <frames>               start recording at frame 0
//! client         frame <n>                  n frames recorded so far (after each recorded frame)
//! server         hero cast <skill> point <x> <y> | hero cast <skill> unit <type> <id>
//!                hero move <x> <y> walk|run | hero hover <type> <id> | hero hover off
//! server         disarm                     the last frame is recorded
//! server         done <text> | fail <text>  the verdict (stage.json is written before `done`)
//! server         close                      close the window (repeated until the game connection ends)
//! client         bye                        the client is leaving; the server ends
//! ```

use std::net::SocketAddr;

/// The protocol version in `hello`.
pub const PROTOCOL: u32 = 1;

/// The stdout line the server prints once both sockets listen (the spawner waits for it).
pub const LISTENING: &str = "STAGE-SERVER listening";

/// A hero step of the timeline, run by the client's play loop as the window's own action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeroStep {
    /// The right-hand cast of the confirmed right skill (`Action::Cast`): at a ground subtile or on a unit.
    Cast { skill: u16, aim: HeroAim },
    /// A walk or run request (`Action::Move`) to a subtile.
    Move { to: [u16; 2], run: bool },
    /// The scripted pointer hover (the portal script's `Hover` step) on an object (unit type, id), or off.
    Hover(Option<(u8, u32)>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeroAim {
    Point([u16; 2]),
    Unit { unit_type: u8, id: u32 },
}

/// Client to server.
#[derive(Clone, Debug, PartialEq)]
pub enum Up {
    Hello { version: u32, out: String },
    Ready,
    Frame(u32),
    Bye,
}

/// Server to client.
#[derive(Clone, Debug, PartialEq)]
pub enum Down {
    Scene { fps: u32, frames: u32, ui: bool, name: String },
    Arm(u32),
    Hero(HeroStep),
    Disarm,
    Done(String),
    Fail(String),
    Close,
}

fn num<T: std::str::FromStr>(w: Option<&str>, what: &str, line: &str) -> Result<T, String> {
    w.and_then(|w| w.parse().ok()).ok_or_else(|| format!("control line {line:?}: bad {what}"))
}

/// The rest of a line after `n` space-separated words (free text: a path, a verdict).
fn rest(line: &str, n: usize) -> String {
    line.splitn(n + 1, ' ').nth(n).unwrap_or_default().to_string()
}

/// One line of text: no line breaks inside.
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

impl Up {
    pub fn line(&self) -> String {
        match self {
            Up::Hello { version, out } => format!("hello {version} {}", one_line(out)),
            Up::Ready => "ready".into(),
            Up::Frame(n) => format!("frame {n}"),
            Up::Bye => "bye".into(),
        }
    }

    pub fn parse(line: &str) -> Result<Self, String> {
        let mut w = line.split(' ');
        Ok(match w.next() {
            Some("hello") => Up::Hello { version: num(w.next(), "version", line)?, out: rest(line, 2) },
            Some("ready") => Up::Ready,
            Some("frame") => Up::Frame(num(w.next(), "frame", line)?),
            Some("bye") => Up::Bye,
            _ => return Err(format!("control line {line:?}: unknown message")),
        })
    }
}

impl Down {
    pub fn line(&self) -> String {
        match self {
            Down::Scene { fps, frames, ui, name } => format!("scene {fps} {frames} {} {}", u8::from(*ui), one_line(name)),
            Down::Arm(n) => format!("arm {n}"),
            Down::Hero(HeroStep::Cast { skill, aim: HeroAim::Point([x, y]) }) => format!("hero cast {skill} point {x} {y}"),
            Down::Hero(HeroStep::Cast { skill, aim: HeroAim::Unit { unit_type, id } }) => format!("hero cast {skill} unit {unit_type} {id}"),
            Down::Hero(HeroStep::Move { to: [x, y], run }) => format!("hero move {x} {y} {}", if *run { "run" } else { "walk" }),
            Down::Hero(HeroStep::Hover(Some((t, id)))) => format!("hero hover {t} {id}"),
            Down::Hero(HeroStep::Hover(None)) => "hero hover off".into(),
            Down::Disarm => "disarm".into(),
            Down::Done(text) => format!("done {}", one_line(text)),
            Down::Fail(text) => format!("fail {}", one_line(text)),
            Down::Close => "close".into(),
        }
    }

    pub fn parse(line: &str) -> Result<Self, String> {
        let w: Vec<&str> = line.split(' ').collect();
        let at = |i: usize| w.get(i).copied();
        Ok(match (at(0), at(1)) {
            (Some("scene"), _) => Down::Scene {
                fps: num(at(1), "fps", line)?,
                frames: num(at(2), "frames", line)?,
                ui: num::<u8>(at(3), "ui", line)? != 0,
                name: rest(line, 4),
            },
            (Some("arm"), _) => Down::Arm(num(at(1), "frames", line)?),
            (Some("hero"), Some("cast")) => {
                let skill = num(at(2), "skill", line)?;
                let aim = match at(3) {
                    Some("point") => HeroAim::Point([num(at(4), "x", line)?, num(at(5), "y", line)?]),
                    Some("unit") => HeroAim::Unit { unit_type: num(at(4), "unit type", line)?, id: num(at(5), "unit id", line)? },
                    _ => return Err(format!("control line {line:?}: bad cast aim")),
                };
                Down::Hero(HeroStep::Cast { skill, aim })
            }
            (Some("hero"), Some("move")) => {
                let run = match at(4) {
                    Some("run") => true,
                    Some("walk") => false,
                    _ => return Err(format!("control line {line:?}: walk or run")),
                };
                Down::Hero(HeroStep::Move { to: [num(at(2), "x", line)?, num(at(3), "y", line)?], run })
            }
            (Some("hero"), Some("hover")) if at(2) == Some("off") => Down::Hero(HeroStep::Hover(None)),
            (Some("hero"), Some("hover")) => Down::Hero(HeroStep::Hover(Some((num(at(2), "unit type", line)?, num(at(3), "unit id", line)?)))),
            (Some("disarm"), _) => Down::Disarm,
            (Some("done"), _) => Down::Done(rest(line, 1)),
            (Some("fail"), _) => Down::Fail(rest(line, 1)),
            (Some("close"), _) => Down::Close,
            _ => return Err(format!("control line {line:?}: unknown message")),
        })
    }
}

/// The listening line: `STAGE-SERVER listening game <addr> control <addr>`.
pub fn listening_line(game: SocketAddr, control: SocketAddr) -> String {
    format!("{LISTENING} game {game} control {control}")
}

/// The (game, control) addresses of a listening line; None for any other line.
pub fn parse_listening(line: &str) -> Option<(SocketAddr, SocketAddr)> {
    let w: Vec<&str> = line.trim_end().strip_prefix(LISTENING)?.split_whitespace().collect();
    match w.as_slice() {
        ["game", game, "control", control] => Some((game.parse().ok()?, control.parse().ok()?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips() {
        let ups = [Up::Hello { version: PROTOCOL, out: "C:/b/stage tool/out run".into() }, Up::Ready, Up::Frame(41), Up::Bye];
        for m in ups {
            assert_eq!(Up::parse(&m.line()).unwrap(), m, "{}", m.line());
        }
        let downs = [
            Down::Scene { fps: 30, frames: 240, ui: true, name: "tp-look".into() },
            Down::Arm(240),
            Down::Hero(HeroStep::Cast { skill: 149, aim: HeroAim::Point([5120, 3210]) }),
            Down::Hero(HeroStep::Cast { skill: 74, aim: HeroAim::Unit { unit_type: 1, id: 0x104 } }),
            Down::Hero(HeroStep::Move { to: [10, 20], run: true }),
            Down::Hero(HeroStep::Move { to: [10, 20], run: false }),
            Down::Hero(HeroStep::Hover(Some((2, 0x101)))),
            Down::Hero(HeroStep::Hover(None)),
            Down::Disarm,
            Down::Done("240 frames in C:/out".into()),
            Down::Fail("the client left at frame 3 of 240".into()),
            Down::Close,
        ];
        for m in downs {
            assert_eq!(Down::parse(&m.line()).unwrap(), m, "{}", m.line());
        }
    }

    #[test]
    fn bad_lines_are_errors_and_text_stays_on_one_line() {
        assert!(Down::parse("hero cast 149 nowhere").unwrap_err().contains("bad cast aim"));
        assert!(Down::parse("arm x").unwrap_err().contains("bad frames"));
        assert!(Down::parse("dance").unwrap_err().contains("unknown message"));
        assert!(Up::parse("frame -1").unwrap_err().contains("bad frame"));
        assert_eq!(Down::Fail("a\nb\r\nc".into()).line(), "fail a b  c");
    }

    #[test]
    fn the_listening_line_names_both_sockets() {
        let game: SocketAddr = "127.0.0.1:50123".parse().unwrap();
        let control: SocketAddr = "127.0.0.1:50124".parse().unwrap();
        let line = listening_line(game, control);
        assert_eq!(line, "STAGE-SERVER listening game 127.0.0.1:50123 control 127.0.0.1:50124");
        assert_eq!(parse_listening(&format!("{line}\r\n")), Some((game, control)));
        assert_eq!(parse_listening("STAGE server: the client entered act 1"), None);
        assert_eq!(parse_listening("STAGE-SERVER listening game x control y"), None);
    }
}
