# Gameplay client changelog

## Unreleased

- The client CLI reports its workspace version with `--version` before starting the UI or connecting to a server.
- The client inherits its workspace version. [Cargo.toml](Cargo.toml) pins the protocol crates to a d2-proto revision.
- The Cargo feature for the live scene renderer is now `world`.

## 0.1.0 baseline

- Provides a 1.14d test-realm console, a gameplay window and an offline UI preview.
- The optional renderer presents the live scene and uses its drawn bounds for pointer targets.

[Windows x64 release process](docs/releases.md)
