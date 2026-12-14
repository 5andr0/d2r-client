//! Independent idle creation offers and the lifetime of a native save destination.
use super::{OpenGame, final_save, offline_roster, open};
use d2_gs::d2gs_messages::ServerMessage;
use d2_gs::open_game::return_parts;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

fn secondary_pin(dir: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x0200_0000 | 0x0020_0000)
        .open(dir)
}

fn checkpoint(game: &OpenGame, progress: u8) -> Vec<u8> {
    let mut image = game.save.as_ref().clone();
    image[0x15] = progress;
    let checksum = d2_save::save_header::checksum(&image);
    image[12..16].copy_from_slice(&checksum.to_le_bytes());
    for part in return_parts(&image) {
        game.sink.frame(&ServerMessage::SavePart(part).encode());
    }
    image
}

#[test]
fn secondary_offer_blocks_logon_then_cannot_interrupt_checkpoints_or_leave() {
    offline_roster::create_scan::Roots::with_test_snapshot(false, |original, secondary, reopen| {
        drop(original);
        fs::create_dir(secondary).unwrap();
        let slot = secondary.join("slot.d2s");
        let game = OpenGame::synthetic_ticket(slot.clone());
        fs::write(&slot, game.save.as_slice()).unwrap();
        let idle = reopen();
        assert_eq!(idle.read().unwrap().len(), 1);
        let error = open::NativeAdmission::acquire(&game).err().unwrap();
        assert!(error.to_string().contains("reserve the 3.4 save directory"));
        assert_eq!(fs::read(&slot).unwrap(), *game.save);
        assert_eq!(fs::read_dir(secondary).unwrap().count(), 1);
        drop(idle);

        let admission = open::NativeAdmission::acquire(&game).unwrap();
        // Neither another writer nor a replacement can change the pending upload.
        let write = fs::OpenOptions::new().write(true).open(&slot);
        assert_eq!(write.unwrap_err().raw_os_error(), Some(32));
        assert!(fs::rename(&slot, secondary.join("moved")).is_err());
        let directories = admission.into_writeback();
        assert_eq!(secondary_pin(secondary).unwrap_err().raw_os_error(), Some(32));
        let first = checkpoint(&game, 5);
        let backup = open::sibling(&slot, "bak");
        assert_eq!(fs::read(&slot).unwrap(), first);
        assert_eq!(fs::read(&backup).unwrap(), *game.save);
        game.sink.left();
        let last = checkpoint(&game, 10);
        game.sink.frame(&[open::GAME_EXIT]);
        let report = game.sink.report();
        assert!(final_save(true, &report), "{report:?}");
        assert_eq!((report.written, report.after_leave), (2, 1));
        assert_eq!(fs::read(&slot).unwrap(), last);
        assert_eq!(fs::read(&backup).unwrap(), first);
        assert_eq!(fs::read_dir(secondary).unwrap().count(), 2);
        drop(directories);
        assert_eq!(reopen().read().unwrap().len(), 1);
    });
}

#[test]
fn shared_primary_remains_playable_and_cancel_releases_every_handle() {
    offline_roster::create_scan::Roots::with_test_snapshot(false, |root, _, reopen| {
        let dir = root.directory().to_owned();
        let slot = dir.join("slot.d2s");
        let game = OpenGame::synthetic_ticket(slot.clone());
        fs::write(&slot, game.save.as_slice()).unwrap();
        let idle = reopen();
        assert_eq!(idle.read().unwrap().len(), 1);
        let pending = open::NativeAdmission::acquire(&game).unwrap();
        drop(pending);
        drop(idle);
        drop(root);
        drop(secondary_pin(&dir).unwrap());
        fs::rename(&slot, dir.join("moved")).unwrap();
    });
}
