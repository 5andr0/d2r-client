//! d2r-stage-scene: what the offline effect stage's two programs share, with no protocol crate in it.
//!
//! - [`scene`]: the scene file (`"stage": 1`, `tools/stage/README.md`), its checks and its frame timeline;
//! - [`tables`]: the installed table names a scene may use, and the names file the client hands the server;
//! - [`control`]: the control channel between `d2r-client stage` and `d2r-stage-server`.
//!
//! The client (`d2r-client`, release build) and the stand-in server (`d2r-stage-server`, a dev tool that encodes
//! 1.14d server messages) both depend on this crate. It depends on serde_json only, so it never brings d2-gs's
//! `server` direction into the client.

pub mod control;
pub mod scene;
pub mod tables;
