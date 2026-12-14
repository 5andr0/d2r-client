//! Local licence signal before the player screens open (Windows only for now).
//!
//! The client ships no game data and reads the player's installed Diablo II: Resurrected. This check adds a local
//! sign that the installed copy belongs to an account that owns the game: the Battle.net app writes
//! `HKCU\Software\Blizzard Entertainment\Battle.net\Launch Options\OSI` (`OSI` is D2R's product code) when it starts
//! the game, and its `ACCOUNT_TS` string holds the Unix time of that sign-in. Retail offline play needs an online
//! sign-in at least every 30 days, so the client asks for one within the same window.
//!
//! What the check reads: the `ACCOUNT_TS` timestamp, nothing else. It never reads, decrypts or sends the login
//! token (`WEB_TOKEN`, `ACCOUNT`, `ACCOUNT_STATE`), never contacts Blizzard and never touches the game process.
//!
//! This local check cannot prove ownership. A modified build or registry entry can pass it.
//! Other platforms are unchecked. CrossOver, Wine and Proton keep the key in the prefix's `user.reg`.
//! It is unverified whether every Battle.net launch updates `ACCOUNT_TS`, whether launching the game
//! directly updates it and whether Steam installations write the key.
//!
//! Only the player entries run it (`realm` without `--check`, `cinema` without `--check`, `--ui-preview`); the
//! headless checks and test drivers do not.

use std::time::Duration;

/// The longest time since the last Battle.net sign-in for D2R (retail's offline sign-in interval).
pub(crate) const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// A sign-in time this far ahead of the local clock still counts (clock drift); later ones are refused.
const CLOCK_SLACK: Duration = Duration::from_secs(24 * 60 * 60);
/// The Battle.net app's launch options for D2R (product code `OSI`), under `HKEY_CURRENT_USER`.
pub(crate) const KEY: &str = r"Software\Blizzard Entertainment\Battle.net\Launch Options\OSI";
/// The sign-in time, a decimal Unix time in seconds stored as a registry string.
pub(crate) const VALUE: &str = "ACCOUNT_TS";

/// The outcome of the check for one reading of [`VALUE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Signed in through Battle.net this long ago, within [`MAX_AGE`].
    Recent(Duration),
    /// No launch of D2R through the Battle.net app for this Windows user (no key or no value).
    Missing,
    /// The value is not a Unix time.
    Malformed,
    /// The last sign-in is older than [`MAX_AGE`].
    Stale(Duration),
    /// The sign-in time lies more than [`CLOCK_SLACK`] after the local clock.
    Future,
}

impl Verdict {
    pub(crate) fn passes(&self) -> bool {
        matches!(self, Verdict::Recent(_))
    }
}

/// Judges one reading of [`VALUE`] (`None`: key or value absent) at Unix time `now`.
pub(crate) fn judge(value: Option<&str>, now: u64) -> Verdict {
    let Some(value) = value else { return Verdict::Missing };
    let Ok(at) = value.trim().parse::<u64>() else { return Verdict::Malformed };
    if at > now.saturating_add(CLOCK_SLACK.as_secs()) {
        return Verdict::Future;
    }
    let age = Duration::from_secs(now.saturating_sub(at));
    if age > MAX_AGE {
        Verdict::Stale(age)
    } else {
        Verdict::Recent(age)
    }
}

/// The player-facing text for a refused verdict.
pub(crate) fn refusal(verdict: &Verdict) -> String {
    const START: &str = "Start Diablo II: Resurrected once through the Battle.net app and sign in, then start this \
                         client again.";
    let reason = match verdict {
        Verdict::Recent(_) => return String::new(),
        Verdict::Missing => "No Diablo II: Resurrected launch through the Battle.net app was found for this Windows \
                             user."
            .to_string(),
        Verdict::Malformed => "The Battle.net launch record of Diablo II: Resurrected could not be read.".to_string(),
        Verdict::Stale(age) => format!(
            "The last Battle.net sign-in for Diablo II: Resurrected was {} days ago. Like the game's own offline \
             mode, this client needs a sign-in within the last {} days.",
            age.as_secs() / 86_400,
            MAX_AGE.as_secs() / 86_400
        ),
        Verdict::Future => "The Battle.net launch record of Diablo II: Resurrected lies in the future. Check the \
                            system clock."
            .to_string(),
    };
    format!("{reason}\n\n{START}\n\nThis client needs your own licensed copy of Diablo II: Resurrected.")
}

/// Runs the check for a player entry. Windows: reads [`VALUE`], shows the refusal in a message box and returns it as
/// the error. Other platforms: not checked yet, passes.
pub(crate) fn require() -> Result<(), String> {
    #[cfg(windows)]
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let verdict = judge(win::account_ts().as_deref(), now);
        if !verdict.passes() {
            let text = refusal(&verdict);
            win::message_box("Diablo II: Resurrected licence", &text);
            return Err(text);
        }
    }
    Ok(())
}

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// The [`super::VALUE`] string, `None` when the key or the value is absent or not a string.
    pub(super) fn account_ts() -> Option<String> {
        let (key, value) = (wide(super::KEY), wide(super::VALUE));
        let mut buf = [0u16; 64];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        // SAFETY: both names are NUL-terminated; `buf` holds `bytes` bytes and outlives the call. RRF_RT_REG_SZ
        // refuses other value types, and RegGetValueW terminates the string it writes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None; // absent, another type, or longer than any Unix time (ERROR_MORE_DATA)
        }
        let len = (bytes as usize / 2).min(buf.len());
        let text = &buf[..len];
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        Some(std::ffi::OsString::from_wide(&text[..end]).to_string_lossy().into_owned())
    }

    pub(super) fn message_box(caption: &str, text: &str) {
        let (text, caption) = (wide(text), wide(caption));
        // SAFETY: both strings are NUL-terminated and outlive the call; no owner window.
        unsafe { MessageBoxW(0, text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONWARNING) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_797_024_322;

    #[test]
    fn recent_sign_in_passes() {
        assert_eq!(judge(Some("1797024322"), NOW), Verdict::Recent(Duration::ZERO));
        assert!(judge(Some(&(NOW - 29 * DAY).to_string()), NOW).passes());
        assert!(judge(Some(&(NOW - 30 * DAY).to_string()), NOW).passes(), "the 30th day still counts");
        assert!(judge(Some(" 1797024000 "), NOW).passes(), "surrounding blanks");
    }

    #[test]
    fn refusals() {
        assert_eq!(judge(None, NOW), Verdict::Missing);
        assert_eq!(judge(Some(""), NOW), Verdict::Malformed);
        assert_eq!(judge(Some("-5"), NOW), Verdict::Malformed);
        assert_eq!(judge(Some("2026-10-29"), NOW), Verdict::Malformed);
        let stale = NOW - 30 * DAY - 1;
        assert_eq!(judge(Some(&stale.to_string()), NOW), Verdict::Stale(Duration::from_secs(30 * DAY + 1)));
        assert!(judge(Some(&(NOW + DAY).to_string()), NOW).passes(), "a day of clock drift");
        assert_eq!(judge(Some(&(NOW + DAY + 1).to_string()), NOW), Verdict::Future);
    }

    #[test]
    fn refusal_texts_name_the_remedy() {
        assert!(refusal(&Verdict::Recent(Duration::ZERO)).is_empty());
        for verdict in [Verdict::Missing, Verdict::Malformed, Verdict::Stale(Duration::from_secs(42 * DAY)), Verdict::Future]
        {
            let text = refusal(&verdict);
            assert!(text.contains("through the Battle.net app"), "{verdict:?}: {text}");
            assert!(text.contains("licensed copy"), "{verdict:?}: {text}");
        }
        assert!(refusal(&Verdict::Stale(Duration::from_secs(42 * DAY))).contains("42 days ago"));
    }
}
