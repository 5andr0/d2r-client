//! Shared spelling checks for stable relaunch and offline save discovery.
use std::path::Path;

// Require ordinary absolute paths. Check the original spelling before Path
// can normalize a dot, repeated separator, device prefix or alternate stream.
pub fn ordinary(path: &Path) -> bool {
    let Some(text) = path.to_str() else { return false };
    #[cfg(windows)]
    let relative = {
        let b = text.as_bytes();
        if b.len() < 3
            || !b[0].is_ascii_alphabetic()
            || b[1] != b':'
            || !matches!(b[2], b'/' | b'\\')
            || text.encode_utf16().count() >= 260
        {
            return false;
        }
        &text[3..]
    };
    #[cfg(not(windows))]
    let Some(relative) = text.strip_prefix('/').filter(|s| !s.contains('\\')) else { return false };
    path.is_absolute() && relative.split(['/', '\\']).all(legal_component)
}

fn legal_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with(['.', ' '])
        || part.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$")
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(*prefix).is_some_and(|tail| {
                matches!(
                    tail,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"
                )
            })
        })
}
