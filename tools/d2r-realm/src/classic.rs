//! `d2r-realm classic`: the classic logon paths against a realm that checks them (PvPGN).
//!
//! ```text
//! d2r-realm classic [--server HOST:PORT] [--file PATH ...] [--key KEY ...] [--war3-key KEY]
//!                   [--lockdown-dir DIR --memdump PATH] [--exe-info TEXT] [--exe-version N]
//!                   [--report FILE]
//! ```
//!
//! One launch runs three BNCS connections with fresh disposable accounts:
//! 1. Lord of Destruction (D2XP) with the A/B/C or lockdown check on the given game files,
//!    both CD keys, the OLS account creation and logon, the realm, MCP character creation,
//!    list, logon, ladder and game list, then chat and the friends list;
//! 2. Diablo II (D2DV) with the classic key only;
//! 3. Warcraft III (WAR3), for which PvPGN asks for the NLS (SRP) logon: account creation
//!    with the verifier, a wrong password, and the logon with the server proof checked.
//!
//! The default CD keys are the synthetic bncs.py-encoded keys of tests/bnet_auth.rs; the
//! default game file is the local 1.14d `Game.exe`, which is read and never copied.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use d2_bnet::bncs_client as bc;
use d2_bnet::mcp_client as mc;
use d2_bnet::session::{BncsSession, ClassicAuth, Config, Direction, McpSession, NewGame, RealmError};

use super::{describe_chars, err, finish, random_letters, trace_ids, Args, Probe, LIST_CAPACITY};

const DEFAULT_SERVER: &str = "127.0.0.1:16112";
const DEFAULT_GAME: &str = "C:/Program Files (x86)/Diablo II/Game.exe";
/// Synthetic keys (tests/bnet_auth.rs): Diablo II, Lord of Destruction, Warcraft III.
const KEY_D2DV: &str = "27FPK9KKFCNDC7T9";
const KEY_D2XP: &str = "C7DJEGPDKMK6GG6B";
const KEY_WAR3: &str = "69244YGNVZZT264H8XYTBENRKG";
const PRODUCT_WAR3: u32 = u32::from_le_bytes(*b"3RAW");
/// Warcraft III 1.26 (PvPGN accepts unknown versions with allow_unknown_version).
const VERSION_BYTE_WAR3: u32 = 0x1a;

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut server = DEFAULT_SERVER.to_string();
    let mut report: Option<PathBuf> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut war3_key = KEY_WAR3.to_string();
    let mut base = ClassicAuth::default();
    let mut a = Args { rest: args.iter() };
    while let Some(option) = a.rest.next() {
        match option.as_str() {
            "--server" => server = a.value(option)?.into(),
            "--report" => report = Some(a.value(option)?.into()),
            "--file" => files.push(a.value(option)?.into()),
            "--key" => keys.push(a.value(option)?.into()),
            "--war3-key" => war3_key = a.value(option)?.into(),
            "--lockdown-dir" => base.lockdown_dir = Some(a.value(option)?.into()),
            "--memdump" => base.memdump = Some(a.value(option)?.into()),
            "--exe-info" => base.exe_info = Some(a.value(option)?.into()),
            "--exe-version" => {
                let v = a.value(option)?;
                let parsed = v.strip_prefix("0x").map_or_else(|| v.parse(), |h| u32::from_str_radix(h, 16));
                base.exe_version = Some(parsed.map_err(|_| format!("--exe-version {v} is not a number"))?);
            }
            other => return Err(format!("unknown classic option {other}")),
        }
    }
    if files.is_empty() {
        files.push(DEFAULT_GAME.into());
    }
    if keys.is_empty() {
        keys = vec![KEY_D2DV.into(), KEY_D2XP.into()];
    }
    base.files = files;
    let mut config = Config::resolve(&server).map_err(err)?;
    config.timeout = Duration::from_secs(8);
    let mut p = Probe { lines: Vec::new(), failed: 0 };
    let mut seen = BTreeSet::new();
    p.note(format!("server {} files {:?} (passwords are random and not printed)", config.server, base.files));

    let mut lod = config.clone();
    lod.classic = with_keys(&base, keys.clone());
    lod_flow(&mut p, &mut seen, lod);

    let mut d2dv = config.clone();
    d2dv.auth_info.product = bc::PRODUCT_D2DV;
    d2dv.classic = with_keys(&base, keys.into_iter().take(1).collect());
    d2dv_flow(&mut p, &mut seen, d2dv);

    let mut war3 = config;
    war3.auth_info.product = PRODUCT_WAR3;
    war3.auth_info.version_byte = VERSION_BYTE_WAR3;
    war3.classic = with_keys(&base, vec![war3_key]);
    war3_flow(&mut p, &mut seen, war3);

    finish(&mut p, &seen, report)
}

/// MCP_REQUESTLADDERDATA replies received so far.
fn ladder_pieces(mcp: &McpSession) -> usize {
    mcp.trace().iter().filter(|t| t.id == 0x11 && matches!(t.direction, Direction::Received)).count()
}

fn with_keys(base: &ClassicAuth, keys: Vec<String>) -> ClassicAuth {
    ClassicAuth { keys, ..base.clone() }
}

fn connect(p: &mut Probe, name: &str, config: &Config) -> Option<BncsSession> {
    p.case(name, || BncsSession::connect(config.clone()), |s| {
        let info = s.server_info();
        format!("logon type {}, challenge file {}", info.logon_type, info.mpq_filename)
    })
}

/// Lord of Destruction: OLS account, realm, MCP and chat.
fn lod_flow(p: &mut Probe, seen: &mut BTreeSet<(String, String, u8)>, config: Config) {
    let account = format!("cl{}", random_letters(10, false));
    let password = random_letters(16, true);
    let wrong = random_letters(16, true);
    p.note(format!("D2XP account {account}"));
    let Some(mut bncs) = connect(p, "D2XP connect, A/B/C or lockdown check and two CD keys (0x50, 0x51)", &config) else { return };
    // PvPGN handles SID_CLIENTID2 only before logon.
    p.case("client id before the logon (0x1e -> 0x05)", || bncs.client_id(), |c| format!("{c:?}"));
    p.refused("D2XP logon with an unknown account (0x3a)", None, || bncs.logon(&account, &password));
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = connect(p, "D2XP reconnect", &config) else { return };
    if p.case("D2XP account creation (0x3d)", || bncs.create_account(&account, &password), |s| format!("suggestion {s:?}")).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    p.refused("D2XP duplicate account creation (0x3d)", None, || bncs.create_account(&account, &password));
    p.refused("D2XP logon with a wrong password (0x3a)", None, || bncs.logon(&account, &wrong));
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = connect(p, "D2XP reconnect", &config) else { return };
    if p.case("D2XP account logon (0x3a)", || bncs.logon(&account, &password), |_| "logged on".into()).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    let realms = p.case("realm list (0x40)", || bncs.query_realms(), |r| {
        r.iter().map(|r| format!("{:?} ({:?})", r.title, r.description)).collect::<Vec<_>>().join(", ")
    });
    let realm = realms.and_then(|r| r.first().map(|r| r.title.clone())).unwrap_or_else(|| "D2CS".into());
    // The 1.14d client echoes the server's SID_PING. PvPGN treats a client 0x25 as
    // that echo and sends nothing back.
    match bncs.ping() {
        Ok(rtt) => p.note(format!("client ping (0x25) echoed after {} ms", rtt.as_millis())),
        Err(e) => p.note(format!("client ping (0x25) not echoed ({e}); the server treats it as the reply to its own ping")),
    }
    p.case("news (0x46)", || bncs.news(0), |n| format!("{} entries", n.entries.len()));
    p.case("friends list (0x65)", || bncs.friends(), |f| format!("{} friends", f.len()));
    p.case("ad check (0x15)", || bncs.check_ad(0, 0, Duration::from_secs(2)), |a| match a {
        Some(ad) => format!("ad {} {:?}", ad.ad_id, ad.filename),
        None => "no reply in 2 s".into(),
    });
    p.case(
        "keep-alive (0x00) and e-mail (0x59) without a reply keep the connection",
        || {
            bncs.send(bc::KeepAlive {}.into())?;
            bncs.set_email("probe@example.invalid")?;
            bncs.news(0)
        },
        |_| "news answered after them".into(),
    );
    let Some(ticket) = p.case("realm logon (0x3e)", || bncs.logon_realm(&realm), |t| format!("MCP {} unique name {}", t.address, t.unique_name)) else {
        trace_ids(bncs.trace(), seen);
        return;
    };
    let Some(mut mcp) = p.case("MCP startup (0x01)", || McpSession::connect(&ticket, &config), |_| "accepted".into()) else {
        trace_ids(bncs.trace(), seen);
        return;
    };
    p.case("character list on a new account (0x19)", || mcp.char_list2(LIST_CAPACITY), |l| describe_chars(l));
    let hero = random_letters(12, false);
    let classic = random_letters(12, false);
    let created = p
        .case("character creation (0x02)", || mcp.char_create(mc::class::SORCERESS, mc::char_flags::EXPANSION, &hero), |_| format!("Sorceress {hero} expansion"))
        .is_some();
    p.refused("duplicate character name (0x02)", None, || mcp.char_create(mc::class::SORCERESS, mc::char_flags::EXPANSION, &hero));
    p.case("classic hardcore character creation (0x02)", || mcp.char_create(mc::class::AMAZON, mc::char_flags::CLASSIC | mc::char_flags::HARDCORE, &classic), |_| {
        format!("Amazon {classic} classic hardcore")
    });
    p.case("character list (0x19)", || mcp.char_list2(LIST_CAPACITY), |l| describe_chars(l));
    match mcp.request("character list (0x17)", mc::CharList { requested: 8 }.into(), 0x17) {
        Ok(m) => p.note(format!("MCP_CHARLIST 0x17 answered {m:?}")),
        Err(e) => p.note(format!("MCP_CHARLIST 0x17: {e}")),
    }
    match mcp.char_upgrade(&classic) {
        Ok(()) => p.record("ok   character upgrade to expansion (0x18): upgraded".into()),
        // PvPGN refuses conversions unless d2cs.conf sets allow_convert (default 0).
        Err(RealmError::Refused { code, .. }) => p.note(format!("character upgrade (0x18) refused with {code:#x} (PvPGN allow_convert = 0)")),
        Err(e) => {
            p.failed += 1;
            p.record(format!("FAIL character upgrade (0x18): {e}"));
        }
    }
    p.case("character deletion (0x0a)", || mcp.char_delete(&classic), |_| format!("{classic} deleted"));
    p.case("character list after the deletion (0x19)", || mcp.char_list2(LIST_CAPACITY), |l| describe_chars(l));
    let chosen = created && p.case("character logon (0x07)", || mcp.char_logon(&hero), |_| format!("{hero} chosen")).is_some();
    // d2cs answers the MOTD, ladder, game and rank requests only after character logon.
    // The classic client asks in that order.
    p.case("realm message of the day (0x12)", || mcp.motd(), |m| format!("{:?}", m.chars().take(60).collect::<String>()));
    for (kind, label) in [(0u8, "hardcore overall"), (9u8, "standard overall"), (0x13, "expansion standard overall")] {
        let name = format!("ladder type {kind:#x} {label} (0x11)");
        let pieces_before = ladder_pieces(&mcp);
        match mcp.ladder(kind, 0) {
            Ok((t, lists)) => p.record(format!(
                "ok   {name}: type {t:#x}, {} piece(s), {} list(s), {} entries",
                ladder_pieces(&mcp) - pieces_before,
                lists.len(),
                lists.iter().map(|l| l.entries.len()).sum::<usize>()
            )),
            Err(RealmError::Timeout { .. }) => p.note(format!("{name}: no reply (PvPGN sends nothing for an empty ladder)")),
            Err(e) => {
                p.failed += 1;
                p.record(format!("FAIL {name}: {e}"));
            }
        }
    }
    p.case("character rank (0x16, no reply)", || mcp.char_rank(&hero, false, true), |_| "sent".into());
    match mcp.game_info("noSuchGame") {
        Ok(g) => p.note(format!("game info of a missing game (0x06) answered status {:#x}", g.status)),
        // PvPGN d2cs does not answer for a game it does not know.
        Err(RealmError::Timeout { .. }) => p.note("game info of a missing game (0x06): no reply".into()),
        Err(e) => {
            p.failed += 1;
            p.record(format!("FAIL game info (0x06): {e}"));
        }
    }
    if chosen {
        p.case("game list (0x05)", || mcp.game_list(""), |g| format!("{} games", g.len()));
        let name = format!("g{}", random_letters(8, false));
        match mcp.create_game(&NewGame::normal(&name, "")) {
            Ok(g) => p.note(format!("game creation (0x03) answered result {:#x}", g.result)),
            Err(e) => p.note(format!("game creation (0x03) without a game server: {e}")),
        }
        p.case("cancel game creation (0x13, no reply)", || mcp.cancel_create(), |_| "sent".into());
    }
    trace_ids(mcp.trace(), seen);
    drop(mcp);
    let statstring = format!("{realm},{hero}");
    if p.case("enter chat (0x0a)", || bncs.enter_chat(&hero, statstring.as_bytes()), |e| format!("unique name {:?}", e.unique_name)).is_some() {
        p.case("join channel (0x0c)", || bncs.join_channel(0, "realm"), |events| format!("{} events", events.len()));
        p.case("friends list in chat (0x65)", || bncs.friends(), |f| format!("{} friends", f.len()));
        p.case("leave chat (0x10, no reply)", || bncs.leave_chat(), |_| "sent".into());
    }
    let unsolicited: Vec<String> = bncs.take_unsolicited().iter().map(|m| format!("{:#04x}", m.id())).collect();
    if !unsolicited.is_empty() {
        p.note(format!("unasked BNCS messages: {}", unsolicited.join(" ")));
    }
    trace_ids(bncs.trace(), seen);
}

/// Diablo II without the expansion: one key, OLS logon, realm list.
fn d2dv_flow(p: &mut Probe, seen: &mut BTreeSet<(String, String, u8)>, config: Config) {
    let account = format!("cv{}", random_letters(10, false));
    let password = random_letters(16, true);
    p.note(format!("D2DV account {account}"));
    let Some(mut bncs) = connect(p, "D2DV connect, version check and one CD key (0x50, 0x51)", &config) else { return };
    p.case("D2DV account creation (0x3d)", || bncs.create_account(&account, &password), |s| format!("suggestion {s:?}"));
    p.case("D2DV account logon (0x3a)", || bncs.logon(&account, &password), |_| "logged on".into());
    p.case("D2DV realm list (0x40)", || bncs.query_realms(), |r| format!("{} realms", r.len()));
    trace_ids(bncs.trace(), seen);
}

/// Warcraft III: PvPGN asks for the NLS logon (SID_AUTH_ACCOUNT*).
fn war3_flow(p: &mut Probe, seen: &mut BTreeSet<(String, String, u8)>, config: Config) {
    let account = format!("cw{}", random_letters(10, false));
    let password = random_letters(16, true);
    let wrong = random_letters(16, true);
    p.note(format!("WAR3 account {account}"));
    let Some(mut bncs) = connect(p, "WAR3 connect, version check and a 26-character key (0x50, 0x51)", &config) else { return };
    if bncs.server_info().logon_type == 0 {
        p.failed += 1;
        p.record("FAIL WAR3 logon type: the server offered OLS, expected NLS".into());
    }
    p.refused("NLS logon with an unknown account (0x53)", None, || bncs.logon(&account, &password));
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = connect(p, "WAR3 reconnect", &config) else { return };
    if p.case("NLS account creation (0x52)", || bncs.create_account(&account, &password), |_| "created".into()).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    p.refused("NLS duplicate account creation (0x52)", None, || bncs.create_account(&account, &password));
    match bncs.logon(&account, &wrong) {
        Err(RealmError::Refused { code, .. }) => p.record(format!("ok   NLS logon with a wrong password (0x53, 0x54): refused with {code:#x}")),
        other => {
            p.failed += 1;
            p.record(format!("FAIL NLS logon with a wrong password: expected a refusal, got {:?}", other.map_err(err)));
        }
    }
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = connect(p, "WAR3 reconnect", &config) else { return };
    p.case("NLS logon with the server proof checked (0x53, 0x54)", || bncs.logon(&account, &password), |_| "logged on, M2 matches".into());
    p.case("WAR3 news after the NLS logon (0x46)", || bncs.news(0), |n| format!("{} entries", n.entries.len()));
    trace_ids(bncs.trace(), seen);
}
