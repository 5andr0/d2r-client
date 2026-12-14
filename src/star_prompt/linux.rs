//! Native Linux/Unix desktop yes/no dialog via `zenity` or `kdialog` and browser launch via `xdg-open`.
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

pub(super) const OPEN_PROGRAM: &str = "xdg-open";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DialogTool {
    Zenity,
    Kdialog,
}

impl DialogTool {
    pub(super) const ALL: [Self; 2] = [Self::Zenity, Self::Kdialog];

    pub(super) const fn program(self) -> &'static str {
        match self {
            Self::Zenity => "zenity",
            Self::Kdialog => "kdialog",
        }
    }

    pub(super) fn args(self, title: &str, text: &str) -> Vec<String> {
        match self {
            Self::Zenity => vec![
                "--question".into(),
                format!("--title={title}"),
                format!("--text={text}"),
                "--ok-label=Yes".into(),
                "--cancel-label=No".into(),
                "--default-cancel".into(),
            ],
            Self::Kdialog => vec![
                "--title".into(),
                title.into(),
                "--defaultno".into(),
                "--yesno".into(),
                text.into(),
            ],
        }
    }
}

pub(super) fn has_display(get_env: impl Fn(&str) -> Option<OsString>) -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .into_iter()
        .any(|key| get_env(key).is_some_and(|value| !value.is_empty()))
}

#[cfg(unix)]
fn split_path_list(raw: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(raw)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

#[cfg(not(unix))]
fn split_path_list(raw: &OsStr) -> Vec<PathBuf> {
    raw.to_string_lossy()
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub(super) fn find_dialog_tool(
    path_env: Option<&OsStr>,
    is_executable: impl Fn(&Path) -> bool,
) -> Option<DialogTool> {
    let dirs = match path_env {
        Some(raw) => split_path_list(raw),
        None => vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")],
    };
    for tool in DialogTool::ALL {
        for dir in &dirs {
            if is_executable(&dir.join(tool.program())) {
                return Some(tool);
            }
        }
    }
    None
}

/// Only claim the one-time prompt marker when a graphical display and a supported dialog helper exist.
pub(super) fn can_ask_with(
    get_env: impl Fn(&str) -> Option<OsString>,
    is_executable: impl Fn(&Path) -> bool,
) -> bool {
    has_display(&get_env) && find_dialog_tool(get_env("PATH").as_deref(), is_executable).is_some()
}

pub(super) fn answered_yes(exit_code: Option<i32>) -> bool {
    exit_code == Some(0)
}

/// Probe dialog helpers in order, falling back only when a helper binary is absent (`NotFound`).
/// A non-zero exit code (No, Cancel, Escape, window close) or non-`NotFound` spawn error returns `false`.
pub(super) fn ask_with(
    title: &str,
    text: &str,
    mut run: impl FnMut(&str, &[String]) -> io::Result<Option<i32>>,
) -> bool {
    for tool in DialogTool::ALL {
        let args = tool.args(title, text);
        match run(tool.program(), &args) {
            Ok(code) => return answered_yes(code),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                eprintln!("Could not display the d2r-client star prompt ({error}).");
                return false;
            }
        }
    }
    false
}

pub(super) fn open_command(repository: &str) -> (&'static str, [&str; 1]) {
    (OPEN_PROGRAM, [repository])
}

#[cfg(all(unix, not(target_os = "macos"), not(test)))]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
}

#[cfg(all(unix, not(target_os = "macos"), not(test)))]
pub(super) fn can_ask() -> bool {
    can_ask_with(|key| std::env::var_os(key), is_executable_file)
}

#[cfg(all(unix, not(target_os = "macos"), not(test)))]
pub(super) fn ask() -> bool {
    use super::{PROMPT_TEXT, PROMPT_TITLE};
    use std::process::{Command, Stdio};

    ask_with(PROMPT_TITLE, PROMPT_TEXT, |program, args| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.code())
    })
}

#[cfg(all(unix, not(target_os = "macos"), not(test)))]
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
