//! The connected stash title uses the installed row and the root from the frame that drew it.

use std::sync::Arc;

use d2r_ui::draw::Rect;

use super::ObjectKey;
#[cfg(any(feature = "world", test))]
use super::ObjectRow;
use crate::monster_view::ViewPan;
use crate::presentation::WorldPicks;
use crate::world_pointer::PointerSnapshot;

#[derive(Clone, Debug)]
pub struct StashLabel {
    text: Arc<str>,
    name_offset: i32,
}

impl StashLabel {
    #[cfg(feature = "world")]
    pub(crate) fn from_active(row: &ObjectRow) -> Option<Self> {
        let files = d2r_assets::gamefiles::active()?;
        let path = crate::portal_pick::OBJECT_STRINGS;
        match files
            .read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Self::parse(&bytes, row, crate::wire::strings::LANGUAGE))
        {
            Ok(label) => label,
            Err(error) => {
                eprintln!("stash hover: {path} unavailable ({error})");
                None
            }
        }
    }

    #[cfg(any(feature = "world", test))]
    fn parse(bytes: &[u8], row: &ObjectRow, language: &str) -> Result<Option<Self>, String> {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let table: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let rows = table
            .as_array()
            .ok_or("object strings table must be an array")?;
        let mut matches = rows.iter().filter(|entry| {
            !row.name.trim().is_empty() && entry["Key"].as_str() == Some(row.name.as_str())
        });
        let entry = matches.next();
        if matches.next().is_some() {
            return Ok(None);
        }
        Ok(entry
            .and_then(|entry| {
                entry[language]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
            })
            .map(|text| Self {
                text: Arc::from(text),
                name_offset: row.name_offset,
            }))
    }
}

/// Resolves only the live cursor winner when the raw draw and pick rectangle are from the same
/// supplier. The caller gives the already occlusion-checked result of the ordinary hover.
pub fn rendered_label(
    key: ObjectKey,
    current: &(ObjectKey, StashLabel),
    pointer: &PointerSnapshot,
    picks: &WorldPicks,
    bounds: &[(u64, [f32; 4])],
    root: Option<(u64, [f32; 2])>,
    extent: [f32; 2],
) -> Option<(String, [f32; 2])> {
    if key != current.0
        || pointer
            .objects
            .iter()
            .filter(|object| object.key == key)
            .count()
            != 1
    {
        return None;
    }
    let supplier = key.supplier_key()?;
    let (root_key, [x, y]) = root?;
    if root_key != supplier {
        return None;
    }
    let mut boxes = bounds
        .iter()
        .filter(|(candidate, _)| *candidate == supplier);
    let (_, [left, top, width, height]) = *boxes.next()?;
    if boxes.next().is_some()
        || ![left, top, width, height].into_iter().all(f32::is_finite)
        || width <= 0.
        || height <= 0.
    {
        return None;
    }
    let mut candidates = picks
        .objects
        .iter()
        .filter(|candidate| candidate.key == key);
    let picked = candidates.next()?;
    if candidates.next().is_some()
        || !picked.selectable
        || picked.rect != Rect::new(left, top, width, height)
    {
        return None;
    }
    let scale = pointer.view(extent, ViewPan::Closed)?.scale();
    let bottom = y + current.1.name_offset as f32 * scale;
    (x.is_finite() && bottom.is_finite()).then(|| (current.1.text.to_string(), [x, bottom]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stash_hover_uses_only_a_unique_exact_key_in_the_chosen_language() {
        let mut row = ObjectRow {
            record: 267,
            class: "Fixture".into(),
            name: "fixture_bank".into(),
            token: "x".into(),
            selectable: [true; 8],
            size: [1, 1],
            name_offset: -40,
            operate_fn: 0,
            operate_ms: None,
        };
        let bytes = br#"[{"Key":"fixture_bank","test":"Stash fixture","enUS":"Other text"},
                         {"Key":"duplicated","test":"First"},
                         {"Key":"duplicated"},
                         {"Key":"blank","test":"   "}]"#;
        let label = StashLabel::parse(bytes, &row, "test").unwrap().unwrap();
        assert_eq!((&*label.text, label.name_offset), ("Stash fixture", -40));
        assert!(StashLabel::parse(bytes, &row, "missing").unwrap().is_none());
        for name in ["Fixture_bank", "duplicated", "blank", ""] {
            row.name = name.into();
            assert!(StashLabel::parse(bytes, &row, "test").unwrap().is_none());
        }
    }
}
