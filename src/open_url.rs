//! Strict HTTPS URL validation and cross-platform browser launch without shell interpolation.

const MAX_URL_LEN: usize = 2048;

/// Validate an `https://` URL for CLI options and browser launches.
///
/// Rejects non-HTTPS schemes, empty or invalid hosts, userinfo (`@`), whitespace,
/// control characters, quotes, backslashes, angle brackets, and non-ASCII bytes.
pub(crate) fn validate_https_url(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("--registration-url needs an https:// URL.".into());
    }
    if raw.len() > MAX_URL_LEN {
        return Err(format!("--registration-url exceeds {MAX_URL_LEN} bytes."));
    }
    let Some(rest) = raw.strip_prefix("https://") else {
        return Err("--registration-url must start with https://.".into());
    };
    if !raw.bytes().all(|b| {
        (0x21..=0x7E).contains(&b) && !matches!(b, b'"' | b'\'' | b'`' | b'\\' | b'<' | b'>')
    }) {
        return Err(
            "--registration-url must contain only printable ASCII characters without whitespace or quotes."
                .into(),
        );
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err("--registration-url needs a non-empty host after https://.".into());
    }
    if authority.contains('@') {
        return Err("--registration-url must not include userinfo (@).".into());
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if !valid_host(host) {
        return Err("--registration-url needs a valid hostname or IPv4 address.".into());
    }
    if let Some(port) = port {
        if port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().ok().is_none_or(|n| n == 0)
        {
            return Err("--registration-url has an invalid port number.".into());
        }
    }
    Ok(raw.to_string())
}

fn valid_host(host: &str) -> bool {
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.starts_with('-')
        || host.ends_with('-')
        || host.contains("..")
    {
        return false;
    }
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_command(url: &str) -> (&'static str, [&str; 1]) {
    ("open", [url])
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn linux_command(url: &str) -> (&'static str, [&str; 1]) {
    ("xdg-open", [url])
}

/// Open a validated `https://` URL in the system default browser.
///
/// Uses `ShellExecuteW` on Windows (no `cmd /C`), `open` on macOS, and `xdg-open` on Linux/Unix.
pub(crate) fn open_https_url(url: &str) -> Result<(), String> {
    let url = validate_https_url(url)?;
    #[cfg(test)]
    {
        let _ = url;
        Err("Browser launch is disabled during automated tests.".into())
    }
    #[cfg(all(windows, not(test)))]
    {
        win::open(&url)
    }
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let (program, args) = macos_command(&url);
        unix::spawn(program, &args)
    }
    #[cfg(all(unix, not(target_os = "macos"), not(test)))]
    {
        let (program, args) = linux_command(&url);
        unix::spawn(program, &args)
    }
    #[cfg(all(not(windows), not(unix), not(test)))]
    {
        let _ = url;
        Err("Opening a web browser is not supported on this platform.".into())
    }
}

#[cfg(all(windows, not(test)))]
mod win {
    use std::ptr::null;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    // The existing windows-sys feature set does not include Win32_UI_Shell.
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub(super) fn open(url: &str) -> Result<(), String> {
        let verb = wide("open");
        let target = wide(url);
        // SAFETY: Both UTF-16 strings are NUL-terminated and live through this call.
        // The URL was validated as strict printable ASCII https:// with no arguments or shell.
        let result = unsafe {
            ShellExecuteW(0, verb.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL)
        };
        if result <= 32 {
            return Err(format!("Could not open browser (Windows error {result})."));
        }
        Ok(())
    }
}

#[cfg(all(unix, not(test)))]
mod unix {
    use std::process::{Command, Stdio};

    pub(super) fn spawn(program: &str, args: &[&str]) -> Result<(), String> {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("Could not open browser ({error})."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_https_registration_urls() {
        for ok in [
            "https://example.invalid/register",
            "https://realm.example.org:8443/signup?ref=client#form",
            "https://192.0.2.10/account/create",
            "https://sub-1.example.co",
        ] {
            assert_eq!(validate_https_url(ok).as_deref(), Ok(ok), "expected valid: {ok}");
        }

        for bad in [
            "",
            "http://example.invalid/register",
            "HTTPS://example.invalid/register",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "https://",
            "https:///register",
            "https://user@example.invalid/register",
            "https://.example.invalid/register",
            "https://example.invalid./register",
            "https://example..invalid/register",
            "https://-example.invalid/register",
            "https://example.invalid:/register",
            "https://example.invalid:0/register",
            "https://example.invalid:70000/register",
            "https://example.invalid:abc/register",
            "https://example.invalid/register now",
            "https://example.invalid/reg\tister",
            "https://example.invalid/reg\nister",
            "https://example.invalid/\"register\"",
            "https://example.invalid/'register'",
            "https://example.invalid/`id`",
            "https://example.invalid/reg\\ister",
            "https://example.invalid/<script>",
            "https://example.invalid/caf\u{00e9}",
        ] {
            assert!(validate_https_url(bad).is_err(), "expected invalid: {bad:?}");
        }

        let too_long = format!("https://example.invalid/{}", "a".repeat(MAX_URL_LEN));
        assert!(validate_https_url(&too_long).is_err());
    }

    #[test]
    fn platform_commands_pass_url_directly_without_shell() {
        let url = "https://example.invalid/register";
        assert_eq!(macos_command(url), ("open", [url]));
        assert_eq!(linux_command(url), ("xdg-open", [url]));
        // Tests never launch a real browser.
        assert!(open_https_url(url).is_err());
    }
}
