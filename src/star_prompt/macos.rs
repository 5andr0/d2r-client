//! Native macOS yes/no dialog via `osascript` and browser launch via `open`.

pub(super) const PROGRAM: &str = "osascript";
pub(super) const OPEN_PROGRAM: &str = "open";

const SCRIPT_LINES: [&str; 4] = [
    "on run argv",
    "activate",
    r#"display dialog (item 2 of argv) with title (item 1 of argv) buttons {"No", "Yes"} default button "No" cancel button "No""#,
    "end run",
];

/// Build `osascript` arguments passing `title` and `text` strictly through `argv`
/// with zero string interpolation into AppleScript source.
pub(super) fn dialog_args<'a>(title: &'a str, text: &'a str) -> [&'a str; 11] {
    [
        "-e",
        SCRIPT_LINES[0],
        "-e",
        SCRIPT_LINES[1],
        "-e",
        SCRIPT_LINES[2],
        "-e",
        SCRIPT_LINES[3],
        "--",
        title,
        text,
    ]
}

/// Only a successful `osascript` exit whose trimmed stdout explicitly reports `"Yes"` opens GitHub.
pub(super) fn answered_yes(success: bool, stdout: &[u8]) -> bool {
    if !success {
        return false;
    }
    let Ok(output) = std::str::from_utf8(stdout) else {
        return false;
    };
    matches!(output.trim(), "button returned:Yes" | "Yes")
}

pub(super) fn open_command(repository: &str) -> (&'static str, [&str; 1]) {
    (OPEN_PROGRAM, [repository])
}

#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn ask() -> bool {
    use super::{PROMPT_TEXT, PROMPT_TITLE};
    use std::process::{Command, Stdio};

    let args = dialog_args(PROMPT_TITLE, PROMPT_TEXT);
    match Command::new(PROGRAM)
        .args(args)
        .stdin(Stdio::null())
        .output()
    {
        Ok(output) => answered_yes(output.status.success(), &output.stdout),
        Err(error) => {
            eprintln!("Could not display the d2r-client star prompt ({error}).");
            false
        }
    }
}

#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn open(repository: &'static str) {
    use std::process::{Command, Stdio};

    let (program, args) = open_command(repository);
    if let Err(error) = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        eprintln!("Could not open the d2r-client project page ({error}).");
    }
}
