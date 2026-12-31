# Gameplay client changelog

## Unreleased

- The connected render host (`world`) builds on macOS (Metal) as well as Windows (DX12) and Linux (Vulkan). Unix loot and Chronicle stores resolve macOS `/var` `/tmp` `/etc` prefixes, read open-file paths with `F_GETPATH`, and rename with `renameatx_np(RENAME_EXCL)`.
- Legacy 2D: attacks, throws, kicks, bow shots and skills play their own animation, at the right speed and for its full length, for your hero and for other players. Before, every action showed the spell cast animation for 0.36 seconds.
- The Legacy view releases the file caches that the HD world loaded with once they are idle.
- The client CLI reports its workspace version with `--version` before starting the UI or connecting to a server.
- The client inherits its workspace version. [Cargo.toml](Cargo.toml) pins the protocol crates to a d2-proto revision.
- The Cargo feature for the live scene renderer is now `world`.
- The connected render host (`world`) builds and links on Linux (Vulkan) as well as Windows (DX12): `build.rs` sets `cfg(d2r_world_host)` for these systems. Linux also uses the custom allocator. Win32 diagnostics and window placement stay Windows-only. On Unix the loot, Chronicle and open-game stores use advisory file locks and no-follow opens (`unix_fs_compat`) in place of Windows share modes and mutexes, and without `D2R_GAME` or `--server-data-dir` the local TCP/IP server names the missing game folder instead of assuming the Windows install path.

## 0.1.0 baseline

- Provides a 1.14d test-realm console, a gameplay window and an offline UI preview.
- The optional renderer presents the live scene and uses its drawn bounds for pointer targets.

[Windows x64 release process](docs/releases.md)
