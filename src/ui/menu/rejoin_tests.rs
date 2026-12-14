use super::*;
use d2r_modules::{Registry, Switches};
use d2r_ui::assets::Assets;
use d2r_ui::bestiary::{Catalogue, OPEN_MESSAGE};
use std::sync::{mpsc, Arc};
use std::time::Duration;

fn overlay() -> Overlay {
    // The CPU UI constructor requires one valid font. All layout and table inputs are synthetic.
    let font = d2r_assets::gamefiles::require().read(d2r_ui::assets::FONT_FORMAL).unwrap();
    let assets = Assets::synthetic(Default::default(), vec![font], Default::default());
    assets.insert_layout(d2r_ui::pause::LAYOUT, serde_json::json!({
        "name": "PauseTable", "children": [{"children": [{
            "name": "ReturnToGame", "fields": {"onClickMessage": "PausePanelMessage:Close"}
        }]}]
    }));
    Overlay::from_assets(assets, None).unwrap()
}

#[test]
#[ignore = "exercise the process-wide Pause row in the serialized client UI batch"]
fn fresh_gameplay_overlay_restores_bestiary_row_and_catalogue() {
    let modules = OnceLock::new();
    let mut first = overlay();
    first.open(Screen::Pause);
    configure_bestiary(&mut first, false, &modules, || panic!("disabled gate started the module"));
    assert!(modules.get().is_none());
    assert_eq!(presses_to(&mut first, OPEN_MESSAGE), None);

    let disabled = OnceLock::new();
    for _ in 0..2 {
        configure_bestiary(&mut first, true, &disabled, || {
            boot::start_with(&Switches::parse(Some("-bestiary")), &|_| None)
        });
        assert_eq!(presses_to(&mut first, OPEN_MESSAGE), None);
    }

    first.bestiary.reader = Some(Arc::new(|_| Err("first page started a second load".into())));
    let (tx, rx) = mpsc::channel();
    configure_bestiary(&mut first, true, &modules, || boot::Modules {
        boot: Registry::new().start_with(&Switches::parse(None), &|_| None),
        bestiary: Some(rx),
    });
    assert_eq!(presses_to(&mut first, OPEN_MESSAGE), Some(1));
    tx.send(Ok(Catalogue {
        tables: Default::default(), entries: vec![], support: vec![],
        load_ms: 0., build: Some("first module result".into()),
    })).unwrap();
    first.bestiary.wait_loaded().unwrap();
    assert_eq!(first.bestiary.catalogue().unwrap().build.as_deref(), Some("first module result"));
    drop(first);

    let mut second = overlay();
    let (started, reads) = mpsc::channel();
    second.bestiary.reader = Some(Arc::new(move |path| {
        if path.ends_with("/monlvl.txt") {
            started.send(()).unwrap();
            return Ok(b"Level\n42\n".to_vec());
        }
        if path.ends_with(".txt") { return Ok(b"Id\n".to_vec()); }
        Err(format!("absent fixture file {path}"))
    }));
    configure_bestiary(&mut second, true, &modules, || panic!("module root restarted on rejoin"));
    second.open(Screen::Pause);
    assert_eq!(presses_to(&mut second, OPEN_MESSAGE), Some(1));
    reads.recv_timeout(Duration::from_secs(5)).expect("second overlay starts its own load");
    second.open(Screen::Bestiary);
    second.bestiary.wait_loaded().unwrap();
    assert_eq!(second.bestiary.catalogue().unwrap().tables.monlvl.get(0, "Level"), "42");
    second.open(Screen::Pause);
    second.open(Screen::Bestiary);
    second.bestiary.wait_loaded().unwrap();
    assert!(reads.try_recv().is_err(), "hot reopen read monlvl again");
}
