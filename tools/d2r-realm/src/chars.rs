//! `d2r-realm chars [--server HOST] --id ACCOUNT [--out FILE] [--delete NAME]...`: the live MCP character list of one account.
//!
//! Logs on through BNCS (password from `D2R_REALM_PASSWORD` only, never an option), logs on to the first realm, starts
//! MCP and requests the character list (0x19). Writes one JSON row per character: name, class, level, flags,
//! act and the statstring's 11 appearance components and 11 colour transforms (hex). No password is printed,
//! logged or written. The realm front-end stage reads the rows (`frontend-stage --characters FILE`).
//!
//! `--delete NAME` (move, test accounts only): deletes that character (0x0A) before the list, so a test account
//! whose list is full (16 rows) shows a newly imported character again.
//!
//! Test accounts only: `--new-account` creates the account (SID_CREATEACCOUNT2) before the logon; an account that
//! already exists is accepted when the logon then succeeds. `--create CLASS:NAME` creates an expansion character
//! (MCP 0x02) after the deletes and before the list; `--ladder` adds the ladder flag (a ladder character joins
//! only ladder games, so a second test character must match the first one's flag).

use d2_bnet::mcp_client as mc;
use d2_bnet::session::{BncsSession, Config, McpSession};

use super::{env_value, err, Args, CLASSES, DEFAULT_SERVER, LIST_CAPACITY, PASSWORD_ENV};

fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}

/// A JSON string literal (the crate has no JSON dependency).
fn js(s: &str) -> String {
    let mut o = String::from('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// `--create CLASS:NAME`: a class of [`CLASSES`] (case ignored, the classic seven) and a character name.
fn parse_create(value: &str) -> Result<(u32, String), String> {
    let (class, name) = value.split_once(':').ok_or("--create needs CLASS:NAME")?;
    let class = CLASSES[..7].iter().position(|c| c.eq_ignore_ascii_case(class)).ok_or_else(|| format!("--create: unknown class {class}"))?;
    let valid = (2..=15).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-');
    if !valid {
        return Err("--create: a name of 2 to 15 letters (with - or _)".into());
    }
    Ok((class as u32, name.to_string()))
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut server = DEFAULT_SERVER.to_string();
    let mut account = None;
    let mut out = None;
    let mut delete: Vec<String> = vec![];
    let mut new_account = false;
    let mut create: Option<(u32, String)> = None;
    let mut ladder = false;
    let mut a = Args { rest: args.iter() };
    while let Some(option) = a.rest.next() {
        match option.as_str() {
            "--server" => server = a.value(option)?.into(),
            "--id" => account = Some(a.value(option)?.to_string()),
            "--out" => out = Some(std::path::PathBuf::from(a.value(option)?)),
            "--delete" => delete.push(a.value(option)?.to_string()),
            "--new-account" => new_account = true,
            "--create" => create = Some(parse_create(a.value(option)?)?),
            "--ladder" => ladder = true,
            other => return Err(format!("unknown chars option {other}")),
        }
    }
    let account = account.ok_or("chars needs --id ACCOUNT")?;
    let password = env_value(PASSWORD_ENV).ok_or("chars reads the password from D2R_REALM_PASSWORD only")?;
    let config = Config::resolve(&server).map_err(err)?;
    let mut bncs = BncsSession::connect(config.clone()).map_err(err)?;
    if new_account {
        match bncs.create_account(&account, &password) {
            Ok(_) => println!("created account {account}"),
            Err(e) => println!("account {account} not created ({}); trying the logon", err(e)),
        }
    }
    bncs.logon(&account, &password).map_err(err)?;
    drop(password);
    let realm = bncs.query_realms().map_err(err)?.first().map(|r| r.title.clone()).ok_or("the server lists no realm")?;
    let ticket = bncs.logon_realm(&realm).map_err(err)?;
    let mut mcp = McpSession::connect(&ticket, &config).map_err(err)?;
    for name in &delete {
        mcp.char_delete(name).map_err(err)?;
        println!("deleted {name}");
    }
    if let Some((class, name)) = &create {
        let flags = mc::char_flags::EXPANSION | if ladder { mc::char_flags::LADDER } else { 0 };
        mcp.char_create(*class, flags, name).map_err(err)?;
        println!("created {name} ({}, flags {flags:#x})", CLASSES[*class as usize]);
    }
    let list = mcp.char_list2(LIST_CAPACITY).map_err(err)?;
    let mut rows = vec![];
    for c in &list {
        match &c.summary {
            Some(s) => {
                let class = CLASSES.get(usize::from(s.class)).copied().unwrap_or("?");
                println!("{} {class} level {} appearance {} colors {}", c.name, s.level, hex(&s.appearance), hex(&s.colors));
                rows.push(format!(
                    "{{\"name\": {}, \"class\": {}, \"level\": {}, \"flags\": {}, \"act\": {}, \"appearance\": \"{}\", \"colors\": \"{}\"}}",
                    js(&c.name), js(class), s.level, s.flags, s.act, hex(&s.appearance), hex(&s.colors)
                ));
            }
            None => println!("{} (statstring {} bytes, no summary)", c.name, c.statstring.len()),
        }
    }
    let doc = format!("{{\"server\": {}, \"realm\": {}, \"characters\": [\n  {}\n]}}\n", js(&server), js(&realm), rows.join(",\n  "));
    match out {
        Some(p) => std::fs::write(&p, doc).map_err(|e| format!("{}: {e}", p.display()))?,
        None => print!("{doc}"),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_takes_a_classic_class_and_a_valid_name() {
        assert_eq!(parse_create("Paladin:DuoTradeB").unwrap(), (mc::class::PALADIN, "DuoTradeB".into()));
        assert_eq!(parse_create("sorceress:ab").unwrap(), (mc::class::SORCERESS, "ab".into()));
        for bad in ["Paladin", "Warlock:Name", "Monk:Name", "Paladin:a", "Paladin:has space", "Paladin:sixteen-letters-x"] {
            assert!(parse_create(bad).is_err(), "{bad}");
        }
    }
}
