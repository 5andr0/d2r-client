//! Client-side D2R 3.4 mod negotiation (`0xE9`–`0xEB`) and `ModMessage` (`0xEC`) framing.
//!
//! Translates enabled [`d2_mod::ModManager`] entries into wire [`ClientModEntry`] lists,
//! builds session-scoped [`ModChannelMap`] bindings from the server's `0xE9` [`ModManifest`],
//! formats structured user-facing refusal notices from `0xEB` [`ModReject`], and decodes/routes
//! inbound `0xEC` [`Event::ModMessage`] frames.

use std::collections::HashSet;
use std::io::{self, Error, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use d2_gs::d2r::{
    self, ClientModEntry, Event, MAX_MOD_MESSAGE_PAYLOAD, MAX_MOD_STRING_LEN, MOD_MESSAGE,
    ModHandshake, ModManifest, ModNegotiationError, ModReject, ModRejectReason, Profile,
    encode_mod_message, exchange_client_mods, negotiate_client_with_mods,
};
use d2_mod::{ModChannelMap, ModError, ModManager, ModResult};

/// Leading marker for formatted mod-handshake rejection notices so Realm and TCP/IP
/// error paths can distinguish a clean pre-logon mod refusal from a socket error.
pub const MOD_REJECT_PREFIX: &str = "Server rejected connection due to incompatible mods:";

/// Collects currently enabled client mods into wire [`ClientModEntry`] values in
/// deterministic load order, deduplicating by `mod_id` and skipping any entries whose
/// ID or version cannot fit in the wire string bounds.
pub fn installed_client_mods(manager: &ModManager) -> Vec<ClientModEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for meta in manager.enabled_metadata() {
        let mod_id = meta.id.as_str();
        let version = meta.version.as_str();
        if mod_id.is_empty()
            || mod_id.len() > MAX_MOD_STRING_LEN
            || version.is_empty()
            || version.len() > MAX_MOD_STRING_LEN
        {
            continue;
        }
        if seen.insert(mod_id.to_owned()) {
            out.push(ClientModEntry {
                mod_id: mod_id.to_owned(),
                version: version.to_owned(),
            });
        }
    }
    out
}

/// Populates a session-scoped [`ModChannelMap`] from a server's `0xE9` [`ModManifest`].
/// Every entry's server-assigned non-zero `u16` channel ID is bound to its `mod_id`.
pub fn build_channel_map(manifest: &ModManifest) -> ModResult<ModChannelMap> {
    manifest
        .validate()
        .map_err(|err| ModError::Plugin(format!("invalid server ModManifest: {err}")))?;
    let mut channels = ModChannelMap::new();
    for entry in &manifest.mods {
        channels.insert_exact(entry.channel_id, entry.mod_id.clone())?;
    }
    Ok(channels)
}

/// Formats a structured `0xEB` [`ModReject`] into a clear, user-readable notice listing
/// every missing, outdated, invalid-version, or client-refused mod.
pub fn format_mod_reject(reject: &ModReject) -> String {
    let mut lines = Vec::with_capacity(reject.issues.len() + 2);
    lines.push(MOD_REJECT_PREFIX.to_owned());

    if reject.issues.is_empty() {
        let detail = reject.message.trim();
        if detail.is_empty() {
            lines.push("- The server requires mods that do not match your installation.".to_owned());
        } else {
            lines.push(format!("- {detail}"));
        }
        return lines.join("\n");
    }

    for issue in &reject.issues {
        let line = match issue.reason {
            ModRejectReason::Missing => format!(
                "- {}: requires >= {} (not installed)",
                issue.mod_id, issue.min_version
            ),
            ModRejectReason::Outdated => {
                let installed = if issue.client_version.is_empty() {
                    "not installed"
                } else {
                    issue.client_version.as_str()
                };
                format!(
                    "- {}: requires >= {} (installed: {})",
                    issue.mod_id, issue.min_version, installed
                )
            }
            ModRejectReason::InvalidVersion => {
                let installed = if issue.client_version.is_empty() {
                    "empty"
                } else {
                    issue.client_version.as_str()
                };
                format!(
                    "- {}: requires >= {} (invalid installed version: '{}')",
                    issue.mod_id, issue.min_version, installed
                )
            }
            ModRejectReason::ClientRefused => {
                let detail = reject.message.trim();
                if detail.is_empty() {
                    "- Client refused mod handshake.".to_owned()
                } else if detail.starts_with("Client refused mod handshake:") {
                    format!("- {detail}")
                } else {
                    format!("- Client refused mod handshake: {detail}")
                }
            }
        };
        lines.push(line);
    }

    lines.join("\n")
}

/// Formats any [`ModNegotiationError`] for user-facing display.
pub fn format_mod_negotiation_error(error: &ModNegotiationError) -> String {
    match error {
        ModNegotiationError::Rejected(reject) => format_mod_reject(reject),
        ModNegotiationError::Io(io_err) => io_err.to_string(),
    }
}

/// Converts a [`ModNegotiationError`] into an [`io::Error`], preserving structured mod
/// rejection details on `ConnectionRefused`.
pub fn mod_negotiation_error_to_io(error: ModNegotiationError) -> io::Error {
    match error {
        ModNegotiationError::Rejected(reject) => {
            Error::new(ErrorKind::ConnectionRefused, format_mod_reject(&reject))
        }
        ModNegotiationError::Io(io_err) => io_err,
    }
}

/// Returns `true` when `error` represents a structured server mod-handshake rejection
/// rather than a generic transport failure.
pub fn is_mod_reject_error(error: &io::Error) -> bool {
    if error.kind() != ErrorKind::ConnectionRefused {
        return false;
    }
    let msg = error.to_string();
    msg.starts_with(MOD_REJECT_PREFIX)
        || msg.starts_with("Required server mods missing or outdated:")
        || msg.starts_with("Client refused mod handshake:")
        || msg.starts_with("server rejected client mods")
}

/// Runs native D2R profile negotiation and `0xE9`–`0xEB` mod negotiation over `stream`,
/// returning both the server's [`ModManifest`] and the populated [`ModChannelMap`].
pub fn negotiate_stream_with_mods<S: Read + Write>(
    stream: &mut S,
    profile: Profile,
    installed_mods: &[ClientModEntry],
) -> Result<(ModManifest, ModChannelMap), ModNegotiationError> {
    let manifest = negotiate_client_with_mods(stream, profile, installed_mods)?;
    let channels = build_channel_map(&manifest)
        .map_err(|err| ModNegotiationError::Io(Error::new(ErrorKind::InvalidData, err.to_string())))?;
    Ok((manifest, channels))
}

/// Like [`negotiate_stream_with_mods`], allowing custom inspection of the server's
/// `0xE9` [`ModManifest`] before building the `0xEA` [`ModHandshake`] response.
pub fn exchange_stream_with_mods<S: Read + Write>(
    stream: &mut S,
    profile: Profile,
    build_handshake: impl FnOnce(&ModManifest) -> ModHandshake,
) -> Result<(ModManifest, ModChannelMap), ModNegotiationError> {
    let manifest = exchange_client_mods(stream, profile, build_handshake)?;
    let channels = build_channel_map(&manifest)
        .map_err(|err| ModNegotiationError::Io(Error::new(ErrorKind::InvalidData, err.to_string())))?;
    Ok((manifest, channels))
}

/// Probes a native 3.4 TCP/IP host using `negotiate_client_with_mods` with the client's
/// installed/enabled mods, then checks for the `0xAF` greeting without sending a logon.
///
/// Preserves structured [`ModNegotiationError::Rejected`] issues so the TCP/IP join UI can
/// show the exact missing or outdated mods instead of a generic socket error.
pub fn probe_open_d2r_with_mods(
    address: SocketAddr,
    timeout: Duration,
    profile: Profile,
    installed_mods: &[ClientModEntry],
) -> Result<(ModManifest, ModChannelMap), ModNegotiationError> {
    profile.validate()?;
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.set_nodelay(true)?;
    let (manifest, channels) = negotiate_stream_with_mods(&mut stream, profile, installed_mods)?;
    verify_greeting(&mut stream)?;
    Ok((manifest, channels))
}

fn verify_greeting(stream: &mut impl Read) -> io::Result<()> {
    let mut first = [0u8; 1];
    stream.read_exact(&mut first)?;
    match first[0] {
        // 0xAF compression greeting: consume the mode byte so closing leaves no unread data.
        0xAF => stream.read_exact(&mut first).map(|_| ()),
        0xB0 => Err(Error::new(
            ErrorKind::ConnectionRefused,
            "D2GS probe: the server ended the connection",
        )),
        op => Err(Error::new(
            ErrorKind::InvalidData,
            format!("D2GS probe: first message 0x{op:02x}, not the greeting"),
        )),
    }
}

/// Decodes one complete S2C `0xEC` [`Event::ModMessage`] frame into `(channel_id, payload)`.
pub fn decode_inbound_mod_message(raw: &[u8]) -> io::Result<(u16, Vec<u8>)> {
    if raw.first() != Some(&MOD_MESSAGE) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "expected ModMessage opcode 0xEC",
        ));
    }
    match Event::decode(raw)? {
        Event::ModMessage { channel_id, payload } => Ok((channel_id, payload)),
        other => Err(Error::new(
            ErrorKind::InvalidData,
            format!("unexpected D2R event variant for 0xEC frame: {other:?}"),
        )),
    }
}

/// Encodes one outbound C2S `0xEC` `ModMessage` frame after validating channel and payload limits.
pub fn encode_outbound_mod_message(channel_id: u16, payload: &[u8]) -> io::Result<Vec<u8>> {
    if channel_id == 0 {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "mod message channel_id must be non-zero",
        ));
    }
    if payload.len() > MAX_MOD_MESSAGE_PAYLOAD {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!(
                "mod message payload ({} bytes) exceeds maximum ({MAX_MOD_MESSAGE_PAYLOAD})",
                payload.len()
            ),
        ));
    }
    encode_mod_message(channel_id, payload)
}

/// Routes a decoded S2C `0xEC` `(channel_id, payload)` through `channels` into `manager`.
///
/// Uses `sender_id = 0` (server origin), invoking both Tier 2 Wasm `d2r_mod_on_net_message`
/// and Tier 3 Rust [`d2_mod::ModPlugin::on_net_message`]. Returns `Ok(Some(mod_id))` when
/// delivered to an active mod, or `Ok(None)` if the channel is unmapped or the mod is inactive.
pub fn dispatch_inbound_mod_message(
    manager: &mut ModManager,
    channels: &ModChannelMap,
    channel_id: u16,
    payload: &[u8],
) -> Result<Option<String>, String> {
    let Some(mod_id) = channels.mod_for_channel(channel_id) else {
        return Ok(None);
    };
    let handled = manager
        .dispatch_net_message(mod_id, 0, channel_id, payload)
        .map_err(|err| format!("mod '{mod_id}' failed handling channel {channel_id}: {err}"))?;
    Ok(handled.then(|| mod_id.to_owned()))
}

/// Convenience helper: checks if `d2_gs::d2r::CAP_MOD_PROTOCOL` is active in `caps`.
#[inline]
pub const fn supports_mod_protocol(caps: u32) -> bool {
    caps & d2r::CAP_MOD_PROTOCOL == d2r::CAP_MOD_PROTOCOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_gs::d2r::{
        ALL_CAPABILITIES, ModManifestEntry, ModRejectIssue, negotiate_server_with_mods,
    };
    use d2_mod::{HookRegistry, ModContext, ModPlugin, PluginMetadata};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    struct DummyPlugin {
        id: String,
        version: String,
        received: Arc<Mutex<Vec<(u32, u16, Vec<u8>)>>>,
    }

    impl ModPlugin for DummyPlugin {
        fn metadata(&self) -> PluginMetadata {
            PluginMetadata::new(self.id.as_str(), self.id.as_str(), self.version.as_str())
        }

        fn on_enable(&mut self, _ctx: &mut ModContext) -> ModResult<()> {
            Ok(())
        }

        fn on_net_message(
            &mut self,
            _ctx: &mut ModContext,
            sender_id: u32,
            channel_id: u16,
            payload: &[u8],
        ) -> ModResult<()> {
            self.received
                .lock()
                .unwrap()
                .push((sender_id, channel_id, payload.to_vec()));
            Ok(())
        }
    }

    #[test]
    fn installed_client_mods_collects_enabled_mods_in_order() {
        let hooks = Arc::new(HookRegistry::new());
        let mut manager = ModManager::new(hooks);
        let rx = Arc::new(Mutex::new(Vec::new()));
        manager
            .register_plugin(Box::new(DummyPlugin {
                id: "custom-loot".into(),
                version: "1.4.2".into(),
                received: Arc::clone(&rx),
            }))
            .unwrap();
        manager
            .register_plugin(Box::new(DummyPlugin {
                id: "disabled-mod".into(),
                version: "0.9.0".into(),
                received: Arc::clone(&rx),
            }))
            .unwrap();
        manager.enable_mod("custom-loot").unwrap();

        let entries = installed_client_mods(&manager);
        assert_eq!(
            entries,
            vec![ClientModEntry {
                mod_id: "custom-loot".into(),
                version: "1.4.2".into(),
            }]
        );
    }

    #[test]
    fn manifest_builds_channel_map_and_rejects_invalid_entries() {
        let manifest = ModManifest {
            mods: vec![
                ModManifestEntry {
                    channel_id: 1,
                    mod_id: "alpha".into(),
                    min_version: "1.0.0".into(),
                    required: true,
                },
                ModManifestEntry {
                    channel_id: 7,
                    mod_id: "beta".into(),
                    min_version: "0.2.0".into(),
                    required: false,
                },
            ],
        };
        let map = build_channel_map(&manifest).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.channel_for("alpha"), Some(1));
        assert_eq!(map.channel_for("beta"), Some(7));
        assert_eq!(map.mod_for_channel(1), Some("alpha"));
        assert_eq!(map.mod_for_channel(7), Some("beta"));
        assert_eq!(map.mod_for_channel(2), None);

        let bad_zero = ModManifest {
            mods: vec![ModManifestEntry {
                channel_id: 0,
                mod_id: "zero".into(),
                min_version: "1.0.0".into(),
                required: true,
            }],
        };
        assert!(build_channel_map(&bad_zero).is_err());

        let bad_dup = ModManifest {
            mods: vec![
                ModManifestEntry {
                    channel_id: 3,
                    mod_id: "one".into(),
                    min_version: "1.0.0".into(),
                    required: true,
                },
                ModManifestEntry {
                    channel_id: 3,
                    mod_id: "two".into(),
                    min_version: "1.0.0".into(),
                    required: false,
                },
            ],
        };
        assert!(build_channel_map(&bad_dup).is_err());
    }

    #[test]
    fn format_mod_reject_covers_missing_outdated_invalid_version_and_client_refused() {
        let reject = ModReject::rejected(
            "Required server mods missing or outdated",
            vec![
                ModRejectIssue {
                    reason: ModRejectReason::Missing,
                    mod_id: "custom-loot".into(),
                    min_version: "1.2.0".into(),
                    client_version: String::new(),
                },
                ModRejectIssue {
                    reason: ModRejectReason::Outdated,
                    mod_id: "boss-ai".into(),
                    min_version: "2.0.0".into(),
                    client_version: "1.9.5".into(),
                },
                ModRejectIssue {
                    reason: ModRejectReason::InvalidVersion,
                    mod_id: "weird-mod".into(),
                    min_version: "1.0.0".into(),
                    client_version: "dev-snapshot".into(),
                },
            ],
        );
        let text = format_mod_reject(&reject);
        assert!(text.starts_with(MOD_REJECT_PREFIX));
        assert!(text.contains("- custom-loot: requires >= 1.2.0 (not installed)"));
        assert!(text.contains("- boss-ai: requires >= 2.0.0 (installed: 1.9.5)"));
        assert!(text.contains("- weird-mod: requires >= 1.0.0 (invalid installed version: 'dev-snapshot')"));

        let io_err = mod_negotiation_error_to_io(ModNegotiationError::Rejected(reject));
        assert_eq!(io_err.kind(), ErrorKind::ConnectionRefused);
        assert!(is_mod_reject_error(&io_err));

        let refused = ModReject::rejected(
            "Client refused mod handshake: user declined server mod pack",
            vec![ModRejectIssue {
                reason: ModRejectReason::ClientRefused,
                mod_id: String::new(),
                min_version: String::new(),
                client_version: String::new(),
            }],
        );
        let refused_text = format_mod_reject(&refused);
        assert!(refused_text.starts_with(MOD_REJECT_PREFIX));
        assert!(refused_text.contains("Client refused mod handshake: user declined server mod pack"));
        assert!(is_mod_reject_error(&mod_negotiation_error_to_io(
            ModNegotiationError::Rejected(refused),
        )));

        // Non-mod transport errors must not be misclassified as mod refusals.
        let generic_refused = Error::new(ErrorKind::ConnectionRefused, "connection refused");
        assert!(!is_mod_reject_error(&generic_refused));
        let timeout = Error::new(ErrorKind::TimedOut, "timed out");
        assert!(!is_mod_reject_error(&timeout));
    }

    #[test]
    fn loopback_handshake_accepts_matching_mods_and_rejects_missing_or_outdated() {
        let profile = Profile::new(95032, ALL_CAPABILITIES);
        let server_manifest = ModManifest {
            mods: vec![
                ModManifestEntry {
                    channel_id: 5,
                    mod_id: "custom-loot".into(),
                    min_version: "1.2.0".into(),
                    required: true,
                },
                ModManifestEntry {
                    channel_id: 9,
                    mod_id: "optional-hud".into(),
                    min_version: "0.5.0".into(),
                    required: false,
                },
            ],
        };

        // 1) Matching required mod succeeds and yields the exact server-assigned channel map.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let manifest_for_server = server_manifest.clone();
        let srv = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let hs = negotiate_server_with_mods(&mut stream, profile, &manifest_for_server).unwrap();
            stream.write_all(&[0xAF, 0x00]).unwrap();
            hs
        });
        let installed = vec![ClientModEntry {
            mod_id: "custom-loot".into(),
            version: "1.3.0".into(),
        }];
        let (got_manifest, channels) =
            probe_open_d2r_with_mods(addr, Duration::from_secs(3), profile, &installed).unwrap();
        let server_hs = srv.join().unwrap();
        assert_eq!(got_manifest, server_manifest);
        assert_eq!(channels.channel_for("custom-loot"), Some(5));
        assert_eq!(channels.channel_for("optional-hud"), Some(9));
        assert_eq!(server_hs.mods, installed);

        // 2) Outdated client mod returns structured ModNegotiationError::Rejected.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let manifest_for_server = server_manifest.clone();
        let srv = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let err = negotiate_server_with_mods(&mut stream, profile, &manifest_for_server)
                .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        });
        let outdated = vec![ClientModEntry {
            mod_id: "custom-loot".into(),
            version: "1.1.0".into(),
        }];
        let err = probe_open_d2r_with_mods(addr, Duration::from_secs(3), profile, &outdated)
            .unwrap_err();
        srv.join().unwrap();
        match err {
            ModNegotiationError::Rejected(reject) => {
                assert!(!reject.accepted);
                assert_eq!(reject.issues.len(), 1);
                assert_eq!(reject.issues[0].reason, ModRejectReason::Outdated);
                assert_eq!(reject.issues[0].mod_id, "custom-loot");
                assert_eq!(reject.issues[0].min_version, "1.2.0");
                assert_eq!(reject.issues[0].client_version, "1.1.0");
                let text = format_mod_reject(&reject);
                assert!(text.contains("custom-loot: requires >= 1.2.0 (installed: 1.1.0)"));
            }
            other => panic!("expected Rejected, got {other:?}"),
        }
    }

    #[test]
    fn inbound_mod_message_decodes_and_dispatches_to_active_plugin() {
        let hooks = Arc::new(HookRegistry::new());
        let mut manager = ModManager::new(hooks);
        let received = Arc::new(Mutex::new(Vec::new()));
        manager
            .register_plugin(Box::new(DummyPlugin {
                id: "custom-loot".into(),
                version: "1.2.0".into(),
                received: Arc::clone(&received),
            }))
            .unwrap();
        manager.enable_mod("custom-loot").unwrap();

        let mut channels = ModChannelMap::new();
        channels.insert_exact(42, "custom-loot").unwrap();

        let frame = encode_outbound_mod_message(42, b"drop-ping").unwrap();
        let (ch, payload) = decode_inbound_mod_message(&frame).unwrap();
        assert_eq!(ch, 42);
        assert_eq!(payload, b"drop-ping");

        let routed = dispatch_inbound_mod_message(&mut manager, &channels, ch, &payload).unwrap();
        assert_eq!(routed.as_deref(), Some("custom-loot"));
        assert_eq!(
            *received.lock().unwrap(),
            vec![(0, 42, b"drop-ping".to_vec())]
        );

        // Unmapped channels are cleanly ignored without error.
        let unmapped = dispatch_inbound_mod_message(&mut manager, &channels, 99, b"noop").unwrap();
        assert_eq!(unmapped, None);
    }
}
