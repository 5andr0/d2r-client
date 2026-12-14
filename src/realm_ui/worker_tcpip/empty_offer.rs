// Included in creation_gate so the installed profile, scratch policy and
// pointer harness are shared with the existing serial native batch.
const EMPTY: &str = "empty_primary_cancel_and_retry";

#[test]
#[ignore = "dedicated native 93847 WINDOW batch with isolated TEMP"]
fn installed_93847_empty_primary_cancel_and_retry() {
    empty_primary_cancel_and_retry(93847);
}

#[test]
#[ignore = "dedicated native 95032 WINDOW batch with isolated TEMP"]
fn installed_95032_empty_primary_cancel_and_retry() {
    empty_primary_cancel_and_retry(95032);
}

fn empty_primary_cancel_and_retry(build: u32) {
    use std::os::windows::fs::OpenOptionsExt;

    let profile = installed(build);
    let scratch = Scratch::new("empty");
    let [primary, _] = scratch.dirs();
    // Model equal executable and working directories using only owned paths.
    // Never scan the real executable directory or change the process CWD.
    let mut worker = target(&[primary.clone(), primary.clone()]);
    let mut creator = Creator::default();
    let (tx, rx) = mpsc::channel();
    let mut front = Frontend::tcpip(false, 4000);
    front.warlock = warlock_dialog::State::bound(profile);
    let mut panel = Panel::new();
    let probe = || {
        fs::OpenOptions::new()
            .read(true)
            .access_mode(0x0001_0000) // DELETE access only, no deletion
            .custom_flags(0x0200_0000 | 0x0020_0000) // directory, open reparse point
            .open(&primary)
            .map(drop)
    };
    probe().unwrap();
    worker.characters(&tx);
    for expected_looks in [true, false] {
        let reply = rx.try_recv().unwrap();
        match &reply {
            Reply::Looks(looks) if expected_looks => assert!(looks.is_empty()),
            Reply::Characters(rows) if !expected_looks => assert!(rows.is_empty()),
            _ => panic!("expected empty Looks then Characters"),
        }
        front.reply(reply);
    }
    assert_eq!(front.screen, Screen::Select);
    assert!(!front.busy && front.select_stage_input().is_none());
    panel.click(&mut front, "CreateCharacter", "");
    assert_eq!(front.screen, Screen::Select);
    assert!(front.outbox.is_empty());

    creator.ready(&worker, &tx);
    if creator.offer.is_none() {
        let reason = creator.snapshot(&worker.saves, Some(&worker.listed)).err();
        panic!("no initial empty-roster permission, repeat snapshot error {reason:?}");
    }
    let first = offer(&mut front, &rx, true);
    assert!(creator.writer.is_some());
    assert_eq!(creator.latest, Some(first));
    assert_eq!(creator.offer.as_ref().unwrap().1.directory(), primary);
    assert_eq!(probe().unwrap_err().raw_os_error(), Some(32));

    // A temporarily blocked stage must not spend the permission.
    front.stage_entry_blocked = true;
    panel.click(&mut front, "CreateCharacter", "");
    assert_eq!(front.screen, Screen::Select);
    front.stage_entry_blocked = false;

    // Back must discard the draft but keep the one unspent permission.
    panel.click(&mut front, "CreateCharacter", "");
    assert_eq!(front.screen, Screen::Create);
    panel.click(&mut front, "Warlock", "");
    assert_eq!(front.create.class, Some(7));
    panel.click(&mut front, "ToMainMenu", "Discard");
    assert_eq!((front.screen, front.create.class), (Screen::Select, None));
    assert!(!front.busy && !front.warlock.waiting() && front.outbox.is_empty());
    assert!(fs::read_dir(&primary).unwrap().next().is_none());
    panel.click(&mut front, "CreateCharacter", "");
    assert_eq!((front.screen, front.create.class), (Screen::Create, None));
    panel.click(&mut front, "ToMainMenu", "");
    assert_eq!(probe().unwrap_err().raw_os_error(), Some(32));

    // An explicit refresh rotates the permission even with zero characters.
    assert!(front.refresh_warlocks());
    let Some(Cmd::RefreshWarlocks { generation }) = front.outbox.pop() else {
        panic!("missing empty roster refresh");
    };
    assert_eq!(generation, first);
    assert!(front.outbox.is_empty() && front.busy);
    creator.refresh(&mut worker, generation, &tx);
    let refreshed = rx.try_recv().unwrap();
    let next = match &refreshed {
        Reply::WarlockRefreshed {
            generation,
            next: Some(next),
            result: Ok(roster),
        } if *generation == first && *next > first => {
            assert_eq!(roster.profile, profile);
            assert!(roster.rows.is_empty() && roster.looks.is_empty());
            *next
        }
        _ => panic!("expected a verified empty refresh"),
    };
    front.reply(refreshed);
    assert!(!front.busy && front.notice.is_none() && front.select_stage_input().is_none());
    assert!(creator.consume(first).is_none());
    front.reply(Reply::WarlockReady {
        generation: first,
        profile: None,
    });

    // Stop at the worker boundary. No staged file, published save or host.
    panel.click(&mut front, "CreateCharacter", "");
    panel.click(&mut front, "Warlock", "");
    panel.click(&mut front, "ToGame", "Retry");
    assert!(matches!(front.outbox.as_slice(),
        [Cmd::CreateWarlock { generation, profile: p, name, class: 7, edition: 3 }]
            if *generation == next && *p == profile && name == "Retry"));
    assert!(front.busy && front.warlock.waiting());
    assert!(rx.try_recv().is_err());
    let roots = creator.consume(next).unwrap();
    assert!(roots.read().unwrap().is_empty());
    assert!(creator.consume(next).is_none());
    assert_eq!(probe().unwrap_err().raw_os_error(), Some(32));
    drop(roots);
    probe().unwrap();
    assert!(fs::read_dir(&primary).unwrap().next().is_none());
}
