//! Drive the same picker and published View as the connected client. No device or mixer required.
use super::{installed, root, seam};
use d2r_ui::{
    assets::{Assets, GameReader},
    bestiary::{Bestiary, SelectedSkill, View, draw},
    text::Fonts,
    ui::{Input, Ui, UiState},
};
use std::path::Path;

const BAALS: &[&str] = &["baalcrab", "baalclone", "uberbaal"];

fn check_skill(test: &str, actors: &[&str], slot: u8, id: u16, mut check: impl FnMut(&Path, &View)) {
    if installed(test).is_none() {
        return;
    }
    let assets = Assets::load(Box::new(GameReader::new().unwrap())).unwrap();
    let mut fonts = Fonts::new(&assets).unwrap();
    let mut state = UiState::default();
    let input = Input::default();
    let mut present = |picker: &mut Bestiary| {
        draw(
            &mut Ui::new(&assets, &mut fonts, &input, &mut state, 1920, 1080),
            picker,
            &[],
        );
    };
    let mut picker = seam::picker().unwrap();
    let mut failures = Vec::new();
    for &monster in actors {
        let case = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert!(
                picker.select_by_name(monster) && picker.pick_skill(slot),
                "{monster} SK{slot}"
            );
            present(&mut picker);
            let selection = picker.view().unwrap();
            let expected = Some(SelectedSkill {
                skill_id: id,
                monstats_slot: slot,
            });
            assert_eq!(selection.monstats_id, monster);
            assert_eq!(selection.selected_skill, expected);
            check(&root(), selection);

            let serial = picker.preview_serial();
            assert!(picker.pick_anim("NU"));
            present(&mut picker);
            assert!(picker.view().unwrap().selected_skill.is_none());
            assert!(picker.pick_skill(slot));
            present(&mut picker);
            assert_eq!(picker.view().unwrap().selected_skill, expected);
            assert!(picker.preview_serial() > serial);
        }));
        if case.is_err() {
            failures.push(monster);
        }
    }
    assert!(failures.is_empty(), "{test} failed for {failures:?}");
}

#[test]
fn installed_baal_nova316_picker_and_contact() {
    check_skill(
        "installed_baal_nova316_picker_and_contact",
        BAALS,
        1,
        316,
        seam::nova316,
    );
}

#[test]
fn installed_baal_inferno317_picker_and_receiver() {
    check_skill(
        "installed_baal_inferno317_picker_and_receiver",
        BAALS,
        2,
        317,
        seam::inferno317(),
    );
}

#[test]
fn installed_mephisto_prime_poison_nova_picker_and_clouds() {
    check_skill(
        "installed_mephisto_prime_poison_nova_picker_and_clouds",
        &["mephisto", "ubermephisto"],
        3,
        192,
        seam::poison_nova192,
    );
}
