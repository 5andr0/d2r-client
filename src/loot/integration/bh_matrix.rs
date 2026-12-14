//! Synthetic BH profiles. No catalog, settings directory or game session required.
use super::{Facts, GroundAmount, Instant, bh, drop_at, filtered, snapshot, store};

#[test]
fn gem_cutoffs_and_notification_priority() {
    let rules = bh::Filter::parse(
        b"ItemDisplay[GEM>3]: %BLUE%[%CODE%] %NAME%%MAP%%notify-3%%CONTINUE%\n\
          ItemDisplay[GEM=5]: %NAME% +%notify-1%%SOUND-item_gem%%GLOW%\n\
          ItemDisplay[GEM]:",
    ).unwrap();
    // A mapped flawless gem survives the final Hide. A perfect gem adds
    // actions but the first explicit notification color stays in force.
    for (code, grade, name, visible, label, alert, special) in [
        ("gcr", "gem0", "Chipped Ruby", false, None, None, false),
        ("gsr", "gem2", "Ruby", false, None, None, false),
        ("glr", "gem3", "Flawless Ruby", true,
            Some("ÿc3[glr] Flawless Ruby"), Some("ÿc3[glr] Flawless Ruby"), false),
        ("gpr", "gem4", "Perfect Ruby", true,
            Some("ÿc3[gpr] Perfect Ruby +"), Some("ÿc3[gpr] Perfect Ruby +"), true),
    ] {
        let facts = Facts {
            code: code.into(),
            name: name.into(),
            types: [grade, "gemr", "gem", "sock"].map(String::from).to_vec(),
            ..Default::default()
        };
        let out = rules.evaluate(&facts).unwrap();
        assert_eq!(out.show, Some(visible), "{code}");
        assert_eq!(out.name.as_deref(), label, "{code}");
        assert_eq!(out.alert.as_deref(), alert, "{code}");
        assert_eq!(out.sound.as_deref(), special.then_some("item_gem"), "{code}");
        assert_eq!(out.glow, special, "{code}");
    }
}

#[test]
fn jewelry_uses_the_lowest_resistance_and_decisive_branches() {
    let rules = bh::Filter::parse(
        b"ItemDisplay[(amu OR rin) RARE ID FCR>=10 (RES>=10 OR STR>=15)]: %NAME% [%STAT-105%]%NOTIFY%\n\
          ItemDisplay[(amu OR rin) RARE ID]:",
    ).unwrap();
    // Missing poison resistance makes RES unknown. An independent positive
    // branch can still match, while low cast rate rules out the exception.
    for (case, cast, poison, strength, identified, show, named) in [
        ("exact floor", 10, Some(10), 8, true, Some(true), true),
        ("one low resist", 10, Some(9), 8, true, Some(false), false),
        ("strength qualifies", 10, None, 15, true, Some(true), true),
        ("missing resist", 10, None, 14, true, Some(true), false),
        ("low cast", 9, None, 14, true, Some(false), false),
        ("unidentified", 10, None, 15, false, None, false),
    ] {
        let mut facts = Facts {
            code: "amu".into(),
            name: "Amulet".into(),
            rarity: Some("rare".into()),
            identified: Some(identified),
            ..Default::default()
        };
        if identified {
            facts.stats = [(0, strength), (39, 12), (41, 11), (43, 13), (105, cast)].into();
            if let Some(value) = poison {
                facts.stats.insert(45, value);
            }
        }
        let out = rules.evaluate(&facts).unwrap_or_default();
        assert_eq!(out.show, show, "{case}");
        assert_eq!(out.name.as_deref(), named.then_some("Amulet [10]"), "{case}");
        assert_eq!(out.alert, out.name, "{case}");
    }
}

#[test]
fn superior_bases_choose_the_confirmed_enhancement_stat() {
    let rules = bh::Filter::parse(
        b"ItemDisplay[SUP !RW (CHEST OR POLEARM) ED>=12]: %NAME% [%ED%%%]%CONTINUE%\n\
          ItemDisplay[SUP !RW (CHEST OR POLEARM) ED>=12 ETH]: %NAME% eth\n\
          ItemDisplay[SUP !RW (CHEST OR POLEARM) ED<12]:",
    ).unwrap();
    for (code, kind, armor, stat, value, eth, rw, show, label) in [
        ("utp", "tors", true, 16, 12, false, false, Some(true), Some("Base [12%]")),
        ("7pa", "pole", false, 17, 15, true, false, Some(true), Some("Base [15%] eth")),
        ("7pa", "pole", false, 17, 11, true, false, Some(false), None),
        ("utp", "tors", true, 16, 15, true, true, None, None),
    ] {
        let facts = Facts {
            code: code.into(),
            name: "Base".into(),
            types: vec![kind.into()],
            rarity: Some("hiQuality".into()),
            armor: Some(armor),
            weapon: Some(!armor),
            identified: Some(true),
            runeword: Some(rw),
            ethereal: Some(eth),
            stats: [(stat, value)].into(),
            ..Default::default()
        };
        let out = rules.evaluate(&facts).unwrap_or_default();
        assert_eq!(out.show, show, "{code} ED={value}");
        assert_eq!(out.name.as_deref(), label, "{code} ED={value}");
    }
}

#[test]
fn bh_runtime_fallback_and_independent_json_actions() {
    let plugin = store::Plugin::Bh(bh::Filter::parse(
        b"ItemDisplay[GOLD<50]:\n\
          ItemDisplay[GOLD>=200]: %NAME% !%MAP%%SOUND-item_gold%%GLOW%",
    ).unwrap());
    let json = br#"{"rules":[
        {"when":{"gold":25},"show":true},
        {"when":{"gold":200},"name":"%stat:39","alert":"Found %gold","glow":false},
        {"when":{"gold":201},"show":false,"sound":"item_gem"},
        {"when":{"gold":202},"name":"Stack %gold","alert":"%stat:39"}
    ]}"#;
    // filtered() supplies a native Hide below 100. Each row is a new arrival
    // in an independent runtime. Missing substitutions omit only that action.
    for (amount, native_on, advanced_on, visible, name, alert, sound, glow) in [
        (24, false, true, false, None, None, None, false),
        (25, true, true, true, None, None, None, false),
        (50, true, true, false, None, None, None, false),
        (50, false, true, true, None, None, None, false),
        (100, true, true, true, None, None, None, false),
        (200, true, false, true, None, None, None, false),
        (200, true, true, true, Some("Gold !"), Some("Found 200"), Some("item_gold"), true),
        (201, true, true, false, Some("Gold !"), Some("Gold !"), Some("item_gem"), false),
        (202, true, true, true, Some("Stack 202"), Some("Gold !"), Some("item_gold"), true),
    ] {
        let mut rt = filtered(json, plugin.clone());
        rt.settings.enabled = native_on;
        rt.settings.advanced_enabled = advanced_on;
        let mut drop = drop_at(601, 1, "gld", "Gold");
        drop.amount = GroundAmount::Gold(amount);
        let key = drop.key;
        let items = [drop];
        rt.update(&items, Some(&snapshot(&items)), Instant::now());
        let case = format!("gold={amount} native={native_on} advanced={advanced_on}");
        assert_eq!(rt.visible(key), visible, "{case}");
        assert_eq!(rt.name(key), name, "{case}");
        assert!(rt.alerts().eq(alert), "{case}");
        assert!(rt.take_sounds().iter().map(String::as_str).eq(sound), "{case}");
        assert!(rt.glowing().eq(glow.then_some(key)), "{case}");
    }
}

#[test]
fn name_only_after_failed_or_blank_rename_preserves_formatted_ground_text() {
    for (code, raw, displayed, action, expected) in [
        ("gld", "Gold", "202 Gold", "%NAME%", "202 Gold"),
        ("gld", "Gold", "202 Gold", "%BLUE%%NAME%", "\u{ff}c3202 Gold"),
        ("uit", "Spirit", "\u{ff}c5Monarch\nSpirit", "%NAME%", "\u{ff}c5Monarch\nSpirit"),
        ("gld", "Gold", "202 Gold", "Pile %NAME%", "Pile Gold"),
    ] {
        let rules = format!(
            "ItemDisplay[]: %NAME% [%SOCKETS%]%CONTINUE%\n\
             ItemDisplay[]: %RED%|C00FF0000|R%CONTINUE%\nItemDisplay[]: {action}%GLOW%"
        );
        let mut rt = filtered(br#"{"rules":[]}"#, store::Plugin::parse(rules.as_bytes()).unwrap());
        let mut drop = drop_at(610, 1, code, raw);
        if code == "gld" {
            drop.amount = GroundAmount::Gold(202);
        }
        let items = [drop];
        rt.update(&items, Some(&snapshot(&items)), Instant::now());
        let mut text = displayed.to_owned();
        rt.style_label(items[0].key, &mut text);
        assert_eq!(text, expected, "{action}");
        assert!(rt.visible(items[0].key));
        assert_eq!(rt.glowing().next(), Some(items[0].key));
    }
}
