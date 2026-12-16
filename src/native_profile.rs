//! Native TCP/IP profile for the active GameFiles data store.
//!
//! Call after opening assets and before starting native host or join workers. A profile
//! identifies local data. Only the subsequent handshake can establish session capabilities.

use crate::server_stats::ServerColumns;
use d2_gs::d2r::{ALL_CAPABILITIES, Profile};
use d2r_assets::{gamefiles, item_catalog::CatalogFiles, mod_hooks, pool::md5};

const BUILD_MARKER: &str = "data/global/dataversionbuild.txt";

/// Select the offer from the same store as the game's tables. A configured server
/// directory can be different and is checked separately by the protocol handshake.
pub fn installed_profile() -> Result<Profile, String> {
    let files = gamefiles::active().ok_or("The 3.4 profile requires active game files")?;
    let profile = from_catalog(files.content_key_bytes(BUILD_MARKER), || {
        files.read_io_unhooked(BUILD_MARKER).map_err(|e| e.to_string())
    })?;
    let raw = RawGameFiles(files);
    check_tables_with_hooks(
        profile,
        &raw,
        &|path| files.content_key_bytes(path),
        &|path, bytes| mod_hooks::apply_global_asset_hooks(path, bytes).0,
    )?;
    Ok(profile)
}

/// Direct unhooked view of [`gamefiles::GameFiles`] so integrity checks verify the
/// installed CASC bytes before active mod hooks patch the returned tables.
struct RawGameFiles<'a>(&'a gamefiles::GameFiles);

impl CatalogFiles for RawGameFiles<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read_io_unhooked(path).map_err(|e| e.to_string())
    }

    fn contains(&self, path: &str) -> bool {
        self.0.contains(path)
    }
}

// Roster discovery treats a failed per-character validation as a hidden row.
// Reject a bad store once at startup, before that filter can hide every character.
// Use the direct reader: from_env() depends on the profile currently being bound.
fn check_tables_with_hooks(
    profile: Profile,
    base: &dyn CatalogFiles,
    key: &dyn Fn(&str) -> Option<[u8; 16]>,
    apply_hooks: &dyn Fn(&str, Vec<u8>) -> Vec<u8>,
) -> Result<(), String> {
    let source = CheckedTables {
        base,
        key,
        apply_hooks,
    };
    ServerColumns::read_d2r(&source)
        .map(|_| ())
        .map_err(|why| format!("D2R build {} v{}: {why}", profile.build, profile.save_version))
}

#[cfg(test)]
fn check_tables(profile: Profile, files: &dyn CatalogFiles, key: &dyn Fn(&str) -> Option<[u8; 16]>) -> Result<(), String> {
    check_tables_with_hooks(profile, files, key, &|_, bytes| bytes)
}

struct CheckedTables<'a> {
    base: &'a dyn CatalogFiles,
    key: &'a dyn Fn(&str) -> Option<[u8; 16]>,
    apply_hooks: &'a dyn Fn(&str, Vec<u8>) -> Vec<u8>,
}

impl CatalogFiles for CheckedTables<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        // Offline manifests provide content keys but no sizes. Verify the unmodified base
        // bytes against the CASC content key before stripping a BOM, applying active mod
        // hooks, or interpreting any table fields.
        let key = (self.key)(path).filter(|k| *k != [0; 16]).ok_or("missing D2R content key")?;
        let base_bytes = self.base.read(path)?;
        if md5(&base_bytes) != key {
            return Err("D2R data integrity check failed: content key mismatch".into());
        }
        Ok((self.apply_hooks)(path, base_bytes))
    }

    fn contains(&self, path: &str) -> bool {
        self.base.contains(path)
    }
}

/// For a caller with a fixed local offer, reject mismatched data before opening a connection.
pub fn validate(expected: Profile) -> Result<(), String> {
    check_offer(expected, installed_profile()?)
}

fn check_offer(expected: Profile, installed: Profile) -> Result<(), String> {
    expected.validate().map_err(|e| format!("Invalid 3.4 profile offer: {e}"))?;
    if expected.build != installed.build {
        return Err(format!(
            "Installed D2R data is build {} but this client requested build {}. Select matching game data.",
            installed.build, expected.build
        ));
    }
    Ok(())
}

fn from_catalog(key: Option<[u8; 16]>, read: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Profile, String> {
    let key = key
        .filter(|k| *k != [0; 16])
        .ok_or_else(|| format!("Missing D2R content key for {BUILD_MARKER}"))?;
    let bytes = read().map_err(|e| format!("Cannot read {BUILD_MARKER}: {e}"))?;
    // A mirror hit can supply stale bytes. Hash the original file, including its BOM and
    // line ending. Offline catalogues have content keys but no file sizes.
    if md5(&bytes) != key {
        return Err(format!("D2R data integrity check failed for {BUILD_MARKER}: content key mismatch"));
    }
    let digits = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes).trim_ascii();
    if digits.len() != 5 || !digits.iter().all(u8::is_ascii_digit) {
        return Err(format!("Invalid D2R build number in {BUILD_MARKER}"));
    }
    let build = digits.iter().fold(0u32, |n, &digit| n * 10 + u32::from(digit - b'0'));
    let profile = Profile::new(build, ALL_CAPABILITIES);
    profile
        .validate()
        .map_err(|e| format!("D2R build {build} in {BUILD_MARKER}: {e}"))?;
    Ok(profile)
}

#[cfg(test)]
mod data_conditions;

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(bytes: &[u8]) -> Result<Profile, String> {
        from_catalog(Some(md5(bytes)), || Ok(bytes.to_vec()))
    }

    #[test]
    fn both_builds_keep_their_own_profile_and_reject_cross_build_hellos() {
        let older = marker(b"93847").unwrap();
        let newer = marker(b"\xef\xbb\xbf95032\r\n").unwrap();
        for (profile, build, other) in [(older, 93847, newer), (newer, 95032, older)] {
            assert_eq!(profile, Profile::new(build, ALL_CAPABILITIES));
            assert_eq!((profile.save_version, profile.layout), (105, 2));
            check_offer(profile, profile).unwrap();
            let error = check_offer(other, profile).unwrap_err();
            assert!(error.contains("93847") && error.contains("95032"), "{error}");
            assert!(profile.select(&other.hello().unwrap()).is_err());
            let selection = profile.select(&profile.hello().unwrap()).unwrap();
            let (response, accepted) = profile.answer(&selection).unwrap();
            assert!(accepted);
            profile.accepted(&response).unwrap();
        }
    }

    #[test]
    fn invalid_offers_fail_even_when_the_build_matches() {
        let installed = marker(b"95032\n").unwrap();
        for offer in [
            Profile {
                save_version: 96,
                ..installed
            },
            Profile { layout: 0, ..installed },
            Profile { layout: 1, ..installed },
            Profile {
                capabilities: 0,
                ..installed
            },
            Profile {
                capabilities: u32::MAX,
                ..installed
            },
        ] {
            assert!(check_offer(offer, installed).is_err());
        }
    }

    #[test]
    fn missing_or_inconsistent_marker_never_selects_a_default() {
        for key in [None, Some([0; 16])] {
            assert!(from_catalog(key, || panic!("no valid content key")).is_err());
        }
        let key = Some(md5(b"95032"));
        assert!(from_catalog(key, || Err("unavailable".into())).unwrap_err().contains("unavailable"));
        for stale in [b"93847".as_slice(), b"95032\n", b"\xef\xbb\xbf95032"] {
            assert!(
                from_catalog(key, || Ok(stale.to_vec()))
                    .unwrap_err()
                    .contains("content key mismatch")
            );
        }
    }

    #[test]
    fn malformed_and_unsupported_builds_are_refused() {
        for bad in [
            b"".as_slice(),
            b" ",
            b"95032\0",
            b"95032 93847",
            b"3.4.95032",
            b"095032",
            b"+95032",
            b"95 32",
            b"9503\xff",
            b"42949672960",
            b"\xef\xbb\xbf\xef\xbb\xbf95032",
        ] {
            assert!(marker(bad).is_err(), "{bad:?}");
        }
        assert!(marker(b"99999").unwrap_err().contains("99999"));
    }

    #[test]
    fn supported_marker_cannot_hide_a_stale_or_missing_table() {
        use d2r_assets::item_catalog::{ARMOR, ITEMSTATCOST, ITEMTYPES, MISC, WEAPONS};

        let files = crate::server_stats::tests::native_files();
        let correct = |path: &str| files.read(path).ok().map(|bytes| md5(&bytes));
        for profile in [marker(b"93847").unwrap(), marker(b"95032").unwrap()] {
            check_tables(profile, &files, &correct).unwrap();
            for path in [ITEMSTATCOST, ITEMTYPES, WEAPONS, ARMOR, MISC] {
                for bad in [None, Some([0; 16]), Some(md5(b"other version"))] {
                    let key = |p: &str| if p == path { bad } else { correct(p) };
                    let err = check_tables(profile, &files, &key).unwrap_err();
                    assert!(
                        err.contains(path) && err.contains(&format!("build {} v105", profile.build)),
                        "{err}"
                    );
                    assert!(err.contains("content key"), "{err}");
                }
            }
        }
    }

    #[test]
    fn valid_keys_preserve_the_original_structural_error() {
        use d2r_assets::item_catalog::ITEMSTATCOST;
        struct Broken;
        impl CatalogFiles for Broken {
            fn read(&self, path: &str) -> Result<Vec<u8>, String> {
                if path == ITEMSTATCOST {
                    return Ok(b"Stat\tID\nstrength\t0\n".to_vec());
                }
                crate::server_stats::tests::native_files().read(path)
            }
            fn contains(&self, _: &str) -> bool {
                true
            }
        }
        let profile = marker(b"93847").unwrap();
        let why = ServerColumns::read_d2r(&Broken).unwrap_err();
        let err = check_tables(profile, &Broken, &|path| Broken.read(path).ok().map(|bytes| md5(&bytes))).unwrap_err();
        assert_eq!(err, format!("D2R build 93847 v105: {why}"));
        assert!(err.contains(ITEMSTATCOST) && err.contains("implicit D2R stat ids"));
    }

    #[test]
    fn active_table_patch_mod_verifies_base_casc_bytes_then_returns_patched_table() {
        use d2r_assets::item_catalog::WEAPONS;

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!(
            "d2r_native_profile_mod_test_{}_{nonce}",
            std::process::id()
        ));
        let mod_dir = tmp.join("weapons-stack-patch");
        std::fs::create_dir_all(&mod_dir).unwrap();
        let manifest = r#"
id = "weapons-stack-patch"
name = "Weapons Stack Patch"
version = "1.0.0"
load_order = 10

[[data_patches.tables]]
table = "weapons"
key_column = "code"
row_key = "hax"
column = "stackable"
op = "set"
value = "1"
"#;
        std::fs::write(mod_dir.join("mod.toml"), manifest).unwrap();
        let manager = crate::mods::load_isolated(&tmp).expect("load isolated table-patch mod");
        let _ = std::fs::remove_dir_all(&tmp);
        let apply_hooks =
            |path: &str, bytes: Vec<u8>| mod_hooks::apply_asset_hooks_with(manager.hooks(), path, bytes).0;

        let base = crate::server_stats::tests::native_files();
        let base_keys = |path: &str| base.read(path).ok().map(|bytes| md5(&bytes));
        let profile = marker(b"95032").unwrap();

        // Valid base CASC file patched by an active [[data_patches.tables]] mod passes
        // integrity verification and returns the patched table bytes.
        let checked = CheckedTables {
            base: &base,
            key: &base_keys,
            apply_hooks: &apply_hooks,
        };
        let raw_weapons = base.read(WEAPONS).unwrap();
        let patched_weapons = checked.read(WEAPONS).unwrap();
        assert_ne!(md5(&patched_weapons), md5(&raw_weapons));
        let patched_text = String::from_utf8(patched_weapons).unwrap();
        assert!(
            patched_text.contains("hax\tweap\t\t1\t0\t0\t0"),
            "expected patched stackable value in weapons.txt, got:\n{patched_text}"
        );
        check_tables_with_hooks(profile, &base, &base_keys, &apply_hooks).unwrap();

        // A tampered base CASC file must still fail integrity verification even when the mod is active.
        struct TamperedWeapons<'a>(&'a dyn CatalogFiles);
        impl CatalogFiles for TamperedWeapons<'_> {
            fn read(&self, path: &str) -> Result<Vec<u8>, String> {
                let mut bytes = self.0.read(path)?;
                if path == WEAPONS {
                    bytes.extend_from_slice(b"\n");
                }
                Ok(bytes)
            }
            fn contains(&self, path: &str) -> bool {
                self.0.contains(path)
            }
        }
        let tampered = TamperedWeapons(&base);
        let tampered_checked = CheckedTables {
            base: &tampered,
            key: &base_keys,
            apply_hooks: &apply_hooks,
        };
        let err = tampered_checked.read(WEAPONS).unwrap_err();
        assert!(err.contains("content key mismatch"), "{err}");
        let table_err = check_tables_with_hooks(profile, &tampered, &base_keys, &apply_hooks).unwrap_err();
        assert!(
            table_err.contains(WEAPONS) && table_err.contains("content key mismatch"),
            "{table_err}"
        );
    }

    #[test]
    #[ignore = "requires installed D2R data through D2R_GAME_FILES"]
    fn installed_native_save_columns_and_passive_state_widths_are_distinct() {
        use d2_gs::unit_states::SendWidth;
        use d2r_assets::item_catalog::ITEMSTATCOST;

        let files = gamefiles::require();
        let profile = installed_profile().unwrap();
        let raw = files.read(ITEMSTATCOST).unwrap();
        let text = std::str::from_utf8(&raw).unwrap().trim_start_matches('\u{feff}');
        let expected = d2_items::item_stats::parse_itemstatcost(text).unwrap();
        let ServerColumns::D2r { items, state_widths, .. } = ServerColumns::read_d2r(files).unwrap() else {
            panic!("expected native columns for build {}", profile.build);
        };
        assert_eq!(items.as_ref(), &expected, "build {}", profile.build);
        for (id, name, save_bits, bits, param_bits, signed) in [
            (212, "passive_mastery_gethit_rate", 8, 11, 16, true),
            (213, "passive_mastery_attack_speed", 8, 11, 16, true),
            (342, "passive_mastery_melee_th", 8, 11, 16, true),
            (344, "passive_mastery_melee_crit", 8, 9, 16, true),
            (350, "modifierlist_skill", 0, 9, 0, false),
            (351, "modifierlist_level", 0, 8, 0, false),
        ] {
            let row = items.get(id).unwrap();
            assert_eq!(row.name, name);
            assert_eq!(
                (row.save_bits, row.param_bits, row.save_add, row.val_shift),
                (save_bits, 0, 0, 0),
                "{name}"
            );
            assert_eq!(state_widths[&id], SendWidth { bits, param_bits, signed }, "{name}");
        }
    }

    #[test]
    #[ignore = "requires installed D2R data through D2R_GAME_FILES"]
    fn installed_marker_selects_the_active_gamefiles_build() {
        let files = gamefiles::require();
        let profile = installed_profile().unwrap();
        let bytes = files.read(BUILD_MARKER).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap().trim_start_matches('\u{feff}').trim();
        assert_eq!(profile.build.to_string(), text);
        validate(profile).unwrap();
        let other = if profile.build == 95032 { 93847 } else { 95032 };
        assert!(validate(Profile::new(other, ALL_CAPABILITIES)).is_err());
    }
}
