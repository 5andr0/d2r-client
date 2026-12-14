//! Synthetic version 105 file. Neither byte expectation uses a stash encoder.
use super::{ChronicleEntry, ChronicleKind, Key, Kind, project};
use d2_save::stash::Stash;
use d2_tables::TxtSaveTables;

fn header(kind: u8, length: u16, marker: u8) -> [u8; 64] {
    let mut h = [0; 64];
    h[..12].copy_from_slice(&[0x55, 0xaa, 0x55, 0xaa, 2, 0, 0, 0, 105, 0, 0, 0]);
    h[16..18].copy_from_slice(&length.to_le_bytes());
    h[20] = kind;
    h[21..24].copy_from_slice(&[0x81, marker, 0xfe]);
    h[28] = marker;
    h[63] = 0xc3;
    h
}

fn fixture(padded: bool, added: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    // Five regular pages and one materials tab, with the Chronicle in the middle.
    for marker in 1..=6 {
        if marker == 3 {
            let length = match (padded, added) {
                (false, false) => 134,
                (false, true) => 144,
                (true, false) => 198,
                (true, true) => 208,
            };
            bytes.extend(header(2, length, 0x77));
            bytes.extend([0xc0, 0xed, 0xea, 0xc0, 1, 0]);
            bytes.extend([2, 0, if added { 2 } else { 1 }, 0, 2, 0]);
            bytes.extend([0xff, 0, 0x91, 4, 0, 0x73, 0x52, 0x80]);
            // Set, Unique, Runeword. Each row is ID, source, Unix minutes.
            bytes.extend([42, 0, 0, 0, 0x34, 0x92, 0x78, 0x56, 0x34, 1]);
            bytes.extend([17, 0, 0, 0, 0xef, 0xbe, 0, 0, 0, 0]);
            bytes.extend([42, 0, 0, 0, 0x45, 0x23, 0xff, 0, 0, 1]);
            if added {
                bytes.extend([17, 0, 0, 0, 0x21, 0xab, 0x67, 0x45, 0x23, 1]);
            }
            bytes.extend([42, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
            bytes.extend([0x45, 0x23, 1, 0, 0, 0, 0x80, 0xff, 0x7f, 1]);
            if padded {
                bytes.extend(0x80u8..=0xbf);
            }
        }
        let mut tab = header(u8::from(marker == 6), 68, marker);
        if marker == 4 {
            tab[12..16].copy_from_slice(&123_456u32.to_le_bytes());
        }
        bytes.extend(tab);
        bytes.extend(*b"JM\0\0");
    }
    bytes
}

fn check_projection(stash: &Stash, added: bool) {
    let rows = stash.chronicle_entries().unwrap();
    let expected = [
        (Kind::Set, 42, 0x9234, 0x0134_5678, "First drop"),
        (Kind::Set, 17, 0xbeef, 0, ""),
        (Kind::Unique, 42, 0x2345, 0x0100_00ff, "Second drop"),
        (Kind::Runeword, 42, 0, 1, ""),
        (Kind::Runeword, 0x12345, 0, 0x017f_ff80, ""),
    ];
    let progress = project(rows.clone(), |id| match id {
        0x9234 => Some("First drop".into()),
        0x2345 => Some("Second drop".into()),
        0xab21 => Some("New drop".into()),
        _ => None,
    });
    let new = (Kind::Unique, 17, 0xab21, 0x0123_4567, "New drop");
    let mut want = expected.to_vec();
    if added {
        want.insert(3, new);
    }
    assert_eq!(rows.len(), want.len());
    assert_eq!(progress.found.len(), want.len());
    for (row, (kind, id, source, minutes, label)) in rows.iter().zip(want) {
        let native_kind = match kind {
            Kind::Set => ChronicleKind::Set,
            Kind::Unique => ChronicleKind::Unique,
            Kind::Runeword => ChronicleKind::Runeword,
        };
        assert_eq!(row.kind, native_kind);
        assert_eq!((row.id, row.source, row.minutes), (id, source, minutes));
        let found = &progress.found[&Key { kind, id }];
        assert_eq!(found.minutes, minutes);
        assert_eq!(found.source, label);
    }
}

#[test]
fn native_bytes_preserve_first_discovery_and_opaque_fields() {
    let tables = TxtSaveTables::default();
    let discovery = ChronicleEntry {
        kind: ChronicleKind::Unique,
        id: 17,
        source: 0xab21,
        minutes: 0x0123_4567,
    };
    for padded in [false, true] {
        let before = fixture(padded, false);
        let after = fixture(padded, true);
        let mut stash = Stash::parse_native(&before, &tables).unwrap();
        check_projection(&stash, false);
        assert_eq!(stash.encode_native(&tables).unwrap(), before);

        assert!(stash.record_discovery(discovery).unwrap());
        check_projection(&stash, true);
        let saved = stash.encode_native(&tables).unwrap();
        assert_eq!(saved, after);

        let mut loaded = Stash::parse_native(&saved, &tables).unwrap();
        let duplicate = ChronicleEntry {
            source: 0x2345,
            minutes: 0x0199_8877,
            ..discovery
        };
        assert!(!loaded.record_discovery(duplicate).unwrap());
        check_projection(&loaded, true);
        assert_eq!(loaded.encode_native(&tables).unwrap(), after);
    }
}

#[test]
fn runeword_discoveries_keep_distinct_string_ids_for_shared_runes() {
    // Hysteria (tors) and Mania (weap) both use r13 r18 r02. The Chronicle
    // stores their localized string IDs, not the recipe row or rune sequence.
    let tables = TxtSaveTables::default();
    let hysteria = ChronicleEntry {
        kind: ChronicleKind::Runeword,
        id: 27360,
        source: 0,
        minutes: 0x0123_4567,
    };
    let mania = ChronicleEntry { id: 27361, minutes: 0x0123_4568, ..hysteria };
    for padded in [false, true] {
        let before = fixture(padded, false);
        let mut stash = Stash::parse_native(&before, &tables).unwrap();
        check_projection(&stash, false);

        // Two empty pages precede the Chronicle. Only its length, third
        // count and rows change. Preserve opaque padding and following pages.
        const START: usize = 2 * 68;
        const END_OF_ROWS: usize = START + 64 + 20 + 5 * 10;
        let mut expected = before.clone();
        let length: u16 = if padded { 218 } else { 154 };
        expected[START + 16..START + 18].copy_from_slice(&length.to_le_bytes());
        expected[START + 74..START + 76].copy_from_slice(&[4, 0]);
        expected.splice(END_OF_ROWS..END_OF_ROWS, [
            0xe0, 0x6a, 0, 0, 0, 0, 0x67, 0x45, 0x23, 1,
            0xe1, 0x6a, 0, 0, 0, 0, 0x68, 0x45, 0x23, 1,
        ]);

        assert!(stash.record_discovery(hysteria).unwrap());
        assert!(stash.record_discovery(mania).unwrap());
        let saved = stash.encode_native(&tables).unwrap();
        assert_eq!(saved, expected);
        let mut loaded = Stash::parse_native(&saved, &tables).unwrap();
        assert!(!loaded.record_discovery(ChronicleEntry { minutes: 0x0123_4569, ..hysteria }).unwrap());
        assert_eq!(loaded.encode_native(&tables).unwrap(), expected);
        let progress = project(loaded.chronicle_entries().unwrap(), |_| None);
        assert_eq!(progress.found.len(), 7);
        for entry in [hysteria, mania] {
            let key = Key { kind: Kind::Runeword, id: entry.id };
            assert_eq!(progress.found[&key].minutes, entry.minutes);
            assert!(progress.found[&key].source.is_empty());
        }
    }
}
