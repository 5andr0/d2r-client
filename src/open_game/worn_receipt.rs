//! One-use evidence for the selected local classic save. The worker also
//! verifies the selection generation and the final host report before use.
use super::confirmed_gear::{self, ClassicTables};
use super::{SaveSink, SinkReport, s2c};
use d2_gs::open_game::UPLOAD_LIMIT;
use d2_save::layout::head::{Header, Params, Reader};
use d2_save::save_header::SaveHeader;
use d2r_assets::item_catalog::{ARMOR, ITEMSTATCOST, ITEMTYPES, MISC, WEAPONS};
use std::path::Path;
use std::sync::{Arc, OnceLock};

pub(super) struct WornReceipt {
    pub(super) upload: Arc<Vec<u8>>,
    pub(super) returned: Option<Arc<Vec<u8>>>,
    expected_size: Option<u32>,
    pub(super) retired: bool,
}

impl std::fmt::Debug for WornReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WornReceipt")
            .field("retired", &self.retired)
            .finish_non_exhaustive()
    }
}

impl WornReceipt {
    pub(super) fn new(upload: &[u8]) -> Option<Self> {
        if upload.len() >= UPLOAD_LIMIT as usize {
            return None;
        }
        SaveHeader::parse(upload).ok()?;
        Some(Self {
            upload: Arc::new(upload.to_vec()),
            returned: None,
            expected_size: None,
            retired: false,
        })
    }

    pub(super) fn accepts(&mut self, part: &s2c::SavePart, pending: bool, left: bool) -> bool {
        if part.first_part != u8::from(!pending) || part.data.is_empty() || part.save_size >= UPLOAD_LIMIT {
            return false;
        }
        if !left {
            return true;
        }
        if !pending {
            self.returned = None;
            self.expected_size = Some(part.save_size);
        }
        // A checkpoint that started before leave also has no eligible first part.
        self.expected_size == Some(part.save_size)
    }

    pub(super) fn written(&mut self, save: Vec<u8>) {
        self.expected_size = None;
        self.returned = Some(if save.as_slice() == self.upload.as_slice() {
            Arc::clone(&self.upload)
        } else {
            Arc::new(save)
        });
    }
}

impl SaveSink {
    /// Consume the terminal receipt once. The caller supplies the same bounded
    /// image used to refresh the selected row. No save file is reopened here.
    pub fn confirmed_worn(&self, path: &Path, name: &str, class: u8, bytes: &[u8]) -> Vec<(String, String)> {
        self.take_receipt(path, name, class, bytes)
            .and_then(|(receipt, report)| {
                confirmed_gear::confirm(
                    receipt.upload.as_slice(),
                    receipt.returned.as_ref()?.as_slice(),
                    &report,
                    bytes,
                    installed()?,
                )
            })
            .unwrap_or_default()
    }

    pub(super) fn take_receipt(
        &self,
        path: &Path,
        name: &str,
        class: u8,
        bytes: &[u8],
    ) -> Option<(WornReceipt, SinkReport)> {
        let receipt = {
            let mut s = self.lock();
            if !s.receipt.as_ref()?.retired {
                return None;
            }
            s.receipt.take()?
        };
        let report = self.report();
        if path.as_os_str() != self.path.as_os_str()
            || !report.ended
            || report.after_leave == 0
            || report.after_leave > report.written
            || !report.errors.is_empty()
            || report.join_failed.is_some()
            || bytes != receipt.returned.as_ref()?.as_slice()
        {
            return None;
        }
        // The upload envelope was checked on capture. Validate the matching
        // return before consulting installed assets, including its checksum.
        SaveHeader::parse(bytes).ok()?;
        let selected = |image: &[u8]| {
            let header = Header::read(&mut Reader::new(image), &Params::default()).ok()?;
            let n = name.len();
            (class < 7
                && class == header.class
                && (1..=15).contains(&n)
                && header.name.starts_with(name.as_bytes())
                && header.name[n..].iter().all(|&b| b == 0))
            .then_some(header)
        };
        let start = selected(&receipt.upload)?;
        let end = selected(bytes)?;
        // A trophy may appear only at index 10. The decoder owns body locations.
        if end.component[..11] == [0xff; 11]
            || end.weapon_switch != 0
            || start.create_time != end.create_time
            || (start.status ^ end.status) & (0x04 | 0x20 | 0x40) != 0
        {
            return None;
        }
        Some((receipt, report))
    }
}

// GameFiles has one immutable active catalogue. Use its warmed reader and
// content keys for the raw marker and Excel files, even for a mirror hit.
// Cache both outcomes so bad data never causes repeated work per character.
pub(super) fn installed() -> Option<&'static ClassicTables> {
    static TABLES: OnceLock<Option<ClassicTables>> = OnceLock::new();
    let files = d2r_assets::gamefiles::active()?;
    TABLES
        .get_or_init(|| project(|path| files.content_key_bytes(path), |path| files.read(path).ok()))
        .as_ref()
}

const MARKER: &str = "data/global/dataversionbuild.txt";

pub(super) fn project(
    key: impl Fn(&str) -> Option<[u8; 16]>,
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<ClassicTables> {
    let checked = |path: &str| {
        let key = key(path).filter(|k| *k != [0; 16])?;
        let bytes = read(path)?;
        (d2r_assets::pool::md5(&bytes) == key).then_some(bytes)
    };
    let marker = checked(MARKER)?;
    let digits = marker.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&marker).trim_ascii();
    if digits.len() != 5 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let build = std::str::from_utf8(digits).ok()?.parse().ok()?;
    if !d2_compat::LATER_BUILD.builds.contains(&build) {
        return None;
    }
    let raw = [
        checked(ITEMSTATCOST)?,
        checked(ITEMTYPES)?,
        checked(WEAPONS)?,
        checked(ARMOR)?,
        checked(MISC)?,
    ];
    ClassicTables::project(build, raw.each_ref().map(Vec::as_slice))
}
