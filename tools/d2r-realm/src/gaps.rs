//! `d2r-realm gaps`: the BNCS and MCP cases that `probe` and `classic` leave out, in
//! one launch against the realm server (realmd) and the local PvPGN.
//!
//! ```text
//! d2r-realm gaps [--realmd HOST] [--pvpgn HOST:PORT] [--file PATH ...] [--key KEY ...]
//!                [--no-realmd] [--no-pvpgn] [--report FILE]
//! ```
//!
//! - news variants: newest known 0, the server's newest timestamp and 0xFFFFFFFF; entries with
//!   timestamp 0 are the message of the day (BNETDocs, public documentation);
//! - the historic logon (SID_CLIENTID2 / SID_CLIENTID, SID_LOCALEINFO, SID_STARTVERSIONING,
//!   SID_REPORTVERSION, SID_CDKEY3, SID_CREATEACCOUNT, SID_LOGONRESPONSE) on PvPGN, and the same
//!   ids sent to realmd, which accepts them silently;
//! - the NLS password change (SID_AUTH_ACCOUNTCHANGE / PROOF) on a Warcraft III session of
//!   PvPGN; SID_AUTH_ACCOUNTUPGRADE and SID_REPORTCRASH on both servers;
//! - the MCP message of the day, every PvPGN ladder type (four overall types and
//!   overall + class + 1), and conversion of a classic, a classic hardcore, an expansion
//!   and a missing character;
//! - MCP 0x08..=0x10 (no public name), each on its own MCP connection when the server drops it.
//!
//! Every account is disposable with a random password that is never printed. The characters
//! created on realmd are deleted again.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use d2_bnet::bncs_client as bc;
use d2_bnet::bncs_server as bs;
use d2_bnet::mcp_client as mc;
use d2_bnet::session::{BncsSession, ClassicAuth, Config, HistoricId, McpSession, RealmError, RealmResult};

use super::{describe_chars, err, finish, random_letters, trace_ids, Args, Probe, LIST_CAPACITY};

type Seen = BTreeSet<(String, String, u8)>;

const DEFAULT_REALMD: &str = super::DEFAULT_SERVER;
const DEFAULT_PVPGN: &str = "127.0.0.1:16112";
const DEFAULT_GAME: &str = "C:/Program Files (x86)/Diablo II/Game.exe";
/// Synthetic keys (tests/bnet_auth.rs): Diablo II, Lord of Destruction, Warcraft III.
const KEY_D2DV: &str = "27FPK9KKFCNDC7T9";
const KEY_D2XP: &str = "C7DJEGPDKMK6GG6B";
const KEY_WAR3: &str = "69244YGNVZZT264H8XYTBENRKG";
const PRODUCT_WAR3: u32 = u32::from_le_bytes(*b"3RAW");
const VERSION_BYTE_WAR3: u32 = 0x1a;
/// How long a case without a documented reply waits for one.
const SHORT: Duration = Duration::from_millis(1500);

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut realmd = Some(DEFAULT_REALMD.to_string());
    let mut pvpgn = Some(DEFAULT_PVPGN.to_string());
    let mut report: Option<PathBuf> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut a = Args { rest: args.iter() };
    while let Some(option) = a.rest.next() {
        match option.as_str() {
            "--realmd" => realmd = Some(a.value(option)?.into()),
            "--pvpgn" => pvpgn = Some(a.value(option)?.into()),
            "--no-realmd" => realmd = None,
            "--no-pvpgn" => pvpgn = None,
            "--report" => report = Some(a.value(option)?.into()),
            "--file" => files.push(a.value(option)?.into()),
            "--key" => keys.push(a.value(option)?.into()),
            other => return Err(format!("unknown gaps option {other}")),
        }
    }
    if files.is_empty() {
        files.push(DEFAULT_GAME.into());
    }
    if keys.is_empty() {
        keys = vec![KEY_D2DV.into(), KEY_D2XP.into()];
    }
    let mut p = Probe { lines: Vec::new(), failed: 0 };
    let mut seen = Seen::new();
    p.note("accounts are disposable; passwords are random and not printed".into());
    if let Some(host) = realmd {
        let mut config = Config::resolve(&host).map_err(err)?;
        config.timeout = Duration::from_secs(8);
        realmd_gaps(&mut p, &mut seen, config);
    }
    if let Some(host) = pvpgn {
        let mut config = Config::resolve(&host).map_err(err)?;
        config.timeout = Duration::from_secs(8);
        config.classic = ClassicAuth { files, keys, ..Default::default() };
        pvpgn_gaps(&mut p, &mut seen, config);
    }
    finish(&mut p, &seen, report)
}

// ---------------------------------------------------------------------------------------
// shared cases

fn describe_news(n: &bs::NewsInfo) -> String {
    let motd = n.entries.iter().filter(|e| e.timestamp == 0).count();
    let first = n.entries.first().map(|e| e.text.chars().take(50).collect::<String>());
    format!(
        "{} entries ({motd} with timestamp 0 = MOTD), last logon {:#x}, oldest {:#x}, newest {:#x}, first {first:?}",
        n.entries.len(),
        n.last_logon,
        n.oldest,
        n.newest
    )
}

/// SID_NEWS_INFO with newest known 0, the server's newest timestamp and 0xFFFFFFFF.
fn news_variants(p: &mut Probe, bncs: &mut BncsSession, label: &str) {
    let first = p.case(&format!("{label} news, newest known 0 (0x46)"), || bncs.news(0), describe_news);
    if let Some(newest) = first.map(|n| n.newest).filter(|t| *t != 0) {
        p.case(&format!("{label} news, newest known = the server's newest {newest:#x} (0x46)"), || bncs.news(newest), describe_news);
    }
    p.case(&format!("{label} news, newest known 0xffffffff (0x46)"), || bncs.news(u32::MAX), describe_news);
}

/// Sends `message` and waits `SHORT` for an answer with the same id, then checks with a news
/// request that the connection is still served.
fn fire(p: &mut Probe, bncs: &mut BncsSession, name: &str, message: bc::BncsClient) -> bool {
    let id = message.id();
    if let Err(e) = bncs.send(message) {
        p.failed += 1;
        p.record(format!("FAIL {name} ({id:#04x}): send {e}"));
        return false;
    }
    let reply = match bncs.wait_for("gap", id, SHORT) {
        Ok(m) => format!("answered {m:?}"),
        Err(RealmError::Timeout { .. }) => "no reply".into(),
        Err(e) => format!("reply wait ended: {e}"),
    };
    match bncs.news(0) {
        Ok(_) => {
            p.record(format!("ok   {name} ({id:#04x}): {reply}, the connection is kept (news answered after it)"));
            true
        }
        Err(e) => {
            p.note(format!("{name} ({id:#04x}): {reply}; the connection is no longer served ({e})"));
            false
        }
    }
}

/// The historic ids and the NLS change/upgrade ids a session can send without the matching
/// server state (realmd: all accepted silently or logged as unhandled).
fn historic_messages(client_token: u32, server_token: u32, owner: &str) -> Vec<(&'static str, bc::BncsClient)> {
    let product = bc::PRODUCT_D2XP;
    vec![
        ("SID_CLIENTID", bc::ClientId { computer_name: Some("d2r-client".into()), user_name: Some("d2r-client".into()), ..Default::default() }.into()),
        ("SID_LOCALEINFO", bc::LocaleInfo { user_locale_id: 0x409, country_abbreviation: "USA".into(), country: "United States".into(), ..Default::default() }.into()),
        ("SID_STARTVERSIONING", bc::StartVersioning { platform: bc::PLATFORM_IX86, product, version_byte: bc::VERSION_BYTE_114, unknown: 0 }.into()),
        (
            "SID_REPORTVERSION",
            bc::ReportVersion { platform: bc::PLATFORM_IX86, product, version_byte: bc::VERSION_BYTE_114, ..Default::default() }.into(),
        ),
        ("SID_CDKEY3", bc::CdKey3 { client_token, unknown: 0, keys: Vec::new(), key_owner: owner.into() }.into()),
        ("SID_CREATEACCOUNT", bc::CreateAccount { password_hash: [0; 20], account: format!("gx{}", random_letters(10, false)) }.into()),
        (
            "SID_LOGONRESPONSE",
            bc::LogonResponse { client_token, server_token, password_proof: [0; 20], account: format!("gx{}", random_letters(10, false)) }.into(),
        ),
        ("SID_AUTH_ACCOUNTCHANGE", bc::AuthAccountChange { client_key: [1; 32], username: format!("gx{}", random_letters(10, false)) }.into()),
        ("SID_AUTH_ACCOUNTCHANGEPROOF", bc::AuthAccountChangeProof::default().into()),
        ("SID_AUTH_ACCOUNTUPGRADE", bc::AuthAccountUpgrade {}.into()),
        ("SID_AUTH_ACCOUNTUPGRADEPROOF", bc::AuthAccountUpgradeProof { client_token, ..Default::default() }.into()),
        ("SID_REPORTCRASH", bc::ReportCrash { dump: d2_bnet::wire::Rest(b"realm1300 gaps probe".to_vec()) }.into()),
    ]
}

/// PvPGN's ladder types: the four overall types and overall + class + 1 (five classic, seven
/// expansion classes).
fn ladder_types() -> Vec<(u8, String)> {
    let classic = ["Amazon", "Sorceress", "Necromancer", "Paladin", "Barbarian"];
    let expansion = ["Amazon", "Sorceress", "Necromancer", "Paladin", "Barbarian", "Druid", "Assassin"];
    let mut out = Vec::new();
    for (base, label, classes) in [
        (0x00u8, "hardcore", &classic[..]),
        (0x09, "standard", &classic[..]),
        (0x13, "expansion hardcore", &expansion[..]),
        (0x1b, "expansion standard", &expansion[..]),
    ] {
        out.push((base, format!("{label} overall")));
        for (i, c) in classes.iter().enumerate() {
            out.push((base + i as u8 + 1, format!("{label} {c}")));
        }
    }
    out
}

fn ladders(p: &mut Probe, mcp: &mut McpSession, label: &str) {
    let mut answered = Vec::new();
    let mut silent = Vec::new();
    for (kind, name) in ladder_types() {
        match mcp.ladder(kind, 0) {
            Ok((t, lists)) => {
                let entries: usize = lists.iter().map(|l| l.entries.len()).sum();
                // PvPGN loads every slot, including blanks. Keep the original ranks of the named rows.
                let named: Vec<String> = lists
                    .iter()
                    .flat_map(|l| l.entries.iter().enumerate().map(move |(i, e)| (l.rank_base as usize + i, e)))
                    .filter(|(_, e)| !e.name().is_empty())
                    .map(|(rank, e)| {
                        format!(
                            "#{rank} {} level {} class {} exp {}{}{}{} title {}",
                            e.name(),
                            e.level(),
                            e.class(),
                            e.experience,
                            if e.expansion() { " expansion" } else { "" },
                            if e.hardcore() { " hardcore" } else { "" },
                            if e.died() { " died" } else { "" },
                            e.title_progress()
                        )
                    })
                    .collect();
                let rows = if named.is_empty() { String::from("all rows blank") } else { format!("{} named [{}]", named.len(), named.join("; ")) };
                p.record(format!("ok   {label} ladder {kind:#04x} {name} (0x11): type {t:#04x}, {} list(s), {entries} entries, {rows}", lists.len()));
                answered.push(kind);
            }
            Err(RealmError::Timeout { .. }) => silent.push(format!("{kind:#04x}")),
            Err(e) => {
                p.failed += 1;
                p.record(format!("FAIL {label} ladder {kind:#04x} {name} (0x11): {e}"));
                return;
            }
        }
    }
    p.note(format!("{label} ladder: {} types answered, no reply for [{}] (an empty ladder is not answered)", answered.len(), silent.join(" ")));
}

/// Character conversion (MCP_CHARUPGRADE 0x18) of a classic, a classic hardcore, an expansion
/// and a missing character; the list afterwards shows the expansion flag. Returns the created
/// names.
fn conversions(p: &mut Probe, mcp: &mut McpSession, label: &str) -> Vec<String> {
    let classic = random_letters(12, false);
    let hardcore = random_letters(12, false);
    let expansion = random_letters(12, false);
    let mut created = Vec::new();
    for (name, class, flags, what) in [
        (&classic, mc::class::NECROMANCER, mc::char_flags::CLASSIC, "classic"),
        (&hardcore, mc::class::BARBARIAN, mc::char_flags::CLASSIC | mc::char_flags::HARDCORE, "classic hardcore"),
        (&expansion, mc::class::SORCERESS, mc::char_flags::EXPANSION, "expansion"),
    ] {
        if p.case(&format!("{label} {what} character creation (0x02)"), || mcp.char_create(class, flags, name), |_| name.clone()).is_some() {
            created.push(name.clone());
        }
    }
    for (name, what) in [(&classic, "classic"), (&hardcore, "classic hardcore"), (&expansion, "already expansion")] {
        if !created.contains(name) {
            continue;
        }
        match mcp.char_upgrade(name) {
            Ok(()) => p.record(format!("ok   {label} conversion of the {what} character (0x18): result 0")),
            Err(RealmError::Refused { code, .. }) => p.note(format!("{label} conversion of the {what} character (0x18): result {code:#x}")),
            Err(e) => {
                p.failed += 1;
                p.record(format!("FAIL {label} conversion of the {what} character (0x18): {e}"));
            }
        }
    }
    let missing = random_letters(12, false);
    match mcp.char_upgrade(&missing) {
        Ok(()) => p.note(format!("{label} conversion of a missing character (0x18): result 0")),
        Err(RealmError::Refused { code, .. }) => p.record(format!("ok   {label} conversion of a missing character (0x18): refused with {code:#x}")),
        Err(e) => {
            p.failed += 1;
            p.record(format!("FAIL {label} conversion of a missing character (0x18): {e}"));
        }
    }
    if let Some(list) = p.case(&format!("{label} character list after the conversions (0x19)"), || mcp.char_list2(LIST_CAPACITY), |l| describe_chars(l)) {
        for name in [&classic, &hardcore] {
            if let Some(s) = list.iter().find(|c| &c.name == name).and_then(|c| c.summary.as_ref()) {
                p.note(format!("{label} {name}: expansion flag after the conversion = {}", s.expansion()));
            }
        }
    }
    created
}

/// MCP 0x08..=0x10 (no public name), each answered or not within `SHORT`; a fresh realm logon
/// and MCP connection replaces one the server closed.
fn mcp_unnamed(p: &mut Probe, seen: &mut Seen, bncs: &mut BncsSession, config: &Config, realm: &str, label: &str) {
    let messages: Vec<(u8, mc::McpClient)> = vec![
        (0x08, mc::Unnamed08 { request_id: 1, text: "realm".into() }.into()),
        (0x09, mc::Unnamed09 { request_id: 2, text: "realm".into() }.into()),
        (0x0b, mc::Unnamed0B { text1: "realm".into(), text2: "gaps".into() }.into()),
        (0x0c, mc::Unnamed0C { text: "realm".into() }.into()),
        (0x0d, mc::Unnamed0D {}.into()),
        (0x0f, mc::Unnamed0F {}.into()),
        (0x10, mc::Unnamed10 {}.into()),
    ];
    let mut mcp: Option<McpSession> = None;
    for (id, message) in messages {
        if mcp.is_none() {
            let opened: RealmResult<McpSession> = bncs.logon_realm(realm).and_then(|t| McpSession::connect(&t, config));
            match opened {
                Ok(m) => mcp = Some(m),
                Err(e) => {
                    p.failed += 1;
                    p.record(format!("FAIL {label} MCP connection for {id:#04x}: {e}"));
                    return;
                }
            }
        }
        let m = mcp.as_mut().expect("opened above");
        let reply = match m.probe(message, SHORT) {
            Ok(Some(r)) => format!("answered {r:?}"),
            Ok(None) => "no reply".into(),
            Err(e) => format!("ended: {e}"),
        };
        m.set_timeout(Duration::from_secs(3));
        let kept = m.char_list2(LIST_CAPACITY).is_ok();
        p.record(format!(
            "ok   {label} MCP {id:#04x} (no public name): {reply}; connection {}",
            if kept { "kept (character list answered after it)" } else { "closed" }
        ));
        if !kept {
            trace_ids(m.trace(), seen);
            mcp = None;
        }
    }
    if let Some(m) = mcp {
        trace_ids(m.trace(), seen);
    }
}

fn account_upgrade(p: &mut Probe, bncs: &mut BncsSession, label: &str) {
    match bncs.account_upgrade(SHORT) {
        Ok(Some(r)) => p.record(format!("ok   {label} SID_AUTH_ACCOUNTUPGRADE (0x57): answered status {:#x}", r.status)),
        Ok(None) => p.record(format!("ok   {label} SID_AUTH_ACCOUNTUPGRADE (0x57): no reply")),
        Err(e) => p.note(format!("{label} SID_AUTH_ACCOUNTUPGRADE (0x57): {e}")),
    }
    let kept = bncs.report_crash(b"realm1300 gaps probe").and_then(|_| bncs.news(0));
    match kept {
        Ok(_) => p.record(format!("ok   {label} SID_REPORTCRASH (0x5d): no reply, the connection is kept")),
        Err(e) => p.note(format!("{label} SID_REPORTCRASH (0x5d): {e}")),
    }
}

// ---------------------------------------------------------------------------------------
// realmd

fn realmd_gaps(p: &mut Probe, seen: &mut Seen, config: Config) {
    let account = format!("rg{}", random_letters(10, false));
    let password = random_letters(16, true);
    p.note(format!("realmd {} account {account}", config.server));
    let Some(mut bncs) = p.case("realmd connect (0x50, 0x51)", || BncsSession::connect(config.clone()), |s| format!("logon type {}", s.logon_type())) else {
        return;
    };
    // realmd answers none of the historic ids (bncs.zig: accepted silently, or logged as unhandled).
    let (ct, st) = (bncs.client_token(), bncs.server_info().server_token);
    for (name, message) in historic_messages(ct, st, &config.key_owner) {
        if !fire(p, &mut bncs, &format!("realmd before the logon {name}"), message) {
            trace_ids(bncs.trace(), seen);
            match BncsSession::connect(config.clone()) {
                Ok(s) => bncs = s,
                Err(e) => {
                    p.failed += 1;
                    p.record(format!("FAIL realmd reconnect: {e}"));
                    return;
                }
            }
        }
    }
    if p.case("realmd account creation (0x3d)", || bncs.create_account(&account, &password), |_| "created".into()).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    if p.case("realmd account logon (0x3a)", || bncs.logon(&account, &password), |_| "logged on".into()).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    news_variants(p, &mut bncs, "realmd");
    account_upgrade(p, &mut bncs, "realmd");
    let realm = bncs.query_realms().ok().and_then(|r| r.first().map(|r| r.title.clone())).unwrap_or_else(|| "Local D2".into());
    let Some(ticket) = p.case("realmd realm logon (0x3e)", || bncs.logon_realm(&realm), |t| format!("MCP {}", t.address)) else {
        trace_ids(bncs.trace(), seen);
        return;
    };
    let Some(mut mcp) = p.case("realmd MCP startup (0x01)", || McpSession::connect(&ticket, &config), |_| "accepted".into()) else {
        trace_ids(bncs.trace(), seen);
        return;
    };
    let created = conversions(p, &mut mcp, "realmd");
    if let Some(hero) = created.last() {
        p.case("realmd character logon (0x07)", || mcp.char_logon(hero), |_| format!("{hero} chosen"));
    }
    p.case("realmd MCP message of the day (0x12)", || mcp.motd(), |m| format!("{:?}", m.chars().take(60).collect::<String>()));
    mcp.set_timeout(SHORT);
    ladders(p, &mut mcp, "realmd");
    mcp.set_timeout(config.timeout);
    for name in &created {
        p.case(&format!("realmd delete the probe character {name} (0x0a)"), || mcp.char_delete(name), |_| "deleted".into());
    }
    trace_ids(mcp.trace(), seen);
    drop(mcp);
    mcp_unnamed(p, seen, &mut bncs, &config, &realm, "realmd");
    trace_ids(bncs.trace(), seen);
}

// ---------------------------------------------------------------------------------------
// PvPGN

fn pvpgn_gaps(p: &mut Probe, seen: &mut Seen, config: Config) {
    p.note(format!("PvPGN {} files {:?}", config.server, config.classic.files));
    let account = format!("hg{}", random_letters(10, false));
    let password = random_letters(16, true);
    let wrong = random_letters(16, true);
    p.note(format!("PvPGN historic D2XP account {account}"));
    let historic = |p: &mut Probe, name: &str, id: HistoricId| {
        p.case(name, || BncsSession::connect_historic(config.clone(), id), |(_, i)| {
            format!(
                "udp token {:?}, {} {:?}, version result {}, patch path {:?}, CD key {:?}",
                i.udp_token, i.mpq_filename, i.formula, i.version_result, i.patch_path, i.cdkey
            )
        })
        .map(|(s, _)| s)
    };
    let label = "PvPGN historic";
    let Some(mut bncs) = historic(p, "PvPGN historic connect via SID_CLIENTID2 (0x1e -> 0x05 0x1d, 0x12, 0x06, 0x07, 0x42)", HistoricId::ClientId2) else {
        return;
    };
    p.refused("PvPGN historic logon with an unknown account (0x29)", Some(0), || bncs.logon_historic(&account, &password));
    p.case("PvPGN historic account creation (0x2a)", || bncs.create_account_historic(&account, &password), |_| "created (result 1)".into());
    p.refused("PvPGN historic duplicate account creation (0x2a)", Some(0), || bncs.create_account_historic(&account, &password));
    p.refused("PvPGN historic logon with a wrong password (0x29)", Some(0), || bncs.logon_historic(&account, &wrong));
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = historic(p, "PvPGN historic connect via SID_CLIENTID (0x05 -> 0x05 0x28, 0x12, 0x06, 0x07, 0x42)", HistoricId::ClientId) else {
        return;
    };
    if p.case("PvPGN historic account logon (0x29)", || bncs.logon_historic(&account, &password), |_| "logged on (result 1)".into()).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    news_variants(p, &mut bncs, label);
    account_upgrade(p, &mut bncs, label);
    let realm = p
        .case("PvPGN realm list after the historic logon (0x40)", || bncs.query_realms(), |r| format!("{} realms", r.len()))
        .and_then(|r| r.first().map(|r| r.title.clone()))
        .unwrap_or_else(|| "D2CS".into());
    let Some(ticket) = p.case("PvPGN realm logon after the historic logon (0x3e)", || bncs.logon_realm(&realm), |t| format!("MCP {}", t.address)) else {
        trace_ids(bncs.trace(), seen);
        return;
    };
    if let Some(mut mcp) = p.case("PvPGN MCP startup (0x01)", || McpSession::connect(&ticket, &config), |_| "accepted".into()) {
        let created = conversions(p, &mut mcp, "PvPGN");
        if let Some(hero) = created.last() {
            p.case("PvPGN character logon (0x07)", || mcp.char_logon(hero), |_| format!("{hero} chosen"));
        }
        p.case("PvPGN MCP message of the day (0x12)", || mcp.motd(), |m| format!("{:?}", m.chars().take(60).collect::<String>()));
        mcp.set_timeout(SHORT);
        ladders(p, &mut mcp, "PvPGN");
        trace_ids(mcp.trace(), seen);
    }
    mcp_unnamed(p, seen, &mut bncs, &config, &realm, "PvPGN");
    trace_ids(bncs.trace(), seen);
    war3_password_change(p, seen, config);
}

/// The NLS password change on Warcraft III, for which PvPGN asks the NLS logon.
fn war3_password_change(p: &mut Probe, seen: &mut Seen, mut config: Config) {
    config.auth_info.product = PRODUCT_WAR3;
    config.auth_info.version_byte = VERSION_BYTE_WAR3;
    config.classic.keys = vec![KEY_WAR3.into()];
    let account = format!("nc{}", random_letters(10, false));
    let old = random_letters(16, true);
    let new = random_letters(16, true);
    let wrong = random_letters(16, true);
    p.note(format!("PvPGN WAR3 account {account}"));
    let connect = |p: &mut Probe, name: &str| p.case(name, || BncsSession::connect(config.clone()), |s| format!("logon type {}", s.logon_type()));
    let Some(mut bncs) = connect(p, "PvPGN WAR3 connect (0x50, 0x51)") else { return };
    if p.case("PvPGN NLS account creation (0x52)", || bncs.create_account(&account, &old), |_| "created".into()).is_none() {
        trace_ids(bncs.trace(), seen);
        return;
    }
    p.refused("PvPGN NLS password change of an unknown account (0x55)", Some(1), || {
        bncs.change_password_nls(&format!("nx{}", random_letters(10, false)), &old, &new)
    });
    p.refused("PvPGN NLS password change with a wrong old password (0x55, 0x56)", Some(2), || bncs.change_password_nls(&account, &wrong, &new));
    p.case("PvPGN NLS password change (0x55, 0x56)", || bncs.change_password_nls(&account, &old, &new), |_| "changed, M2 matches".into());
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = connect(p, "PvPGN WAR3 reconnect") else { return };
    p.refused("PvPGN NLS logon with the old password after the change (0x53, 0x54)", None, || bncs.logon(&account, &old));
    trace_ids(bncs.trace(), seen);
    let Some(mut bncs) = connect(p, "PvPGN WAR3 reconnect") else { return };
    p.case("PvPGN NLS logon with the new password (0x53, 0x54)", || bncs.logon(&account, &new), |_| "logged on, M2 matches".into());
    account_upgrade(p, &mut bncs, "PvPGN WAR3");
    trace_ids(bncs.trace(), seen);
}
