//! A Mega Drive save on the card is the game's bytes up to the last one that is not `0xFF`.
//! Genesis Plus GX gives its save RAM so once it has run a frame, and as 64 KB filled with `0xFF`
//! before that, so a flush before the first frame must not write what the core gave as it is.

use crate::common;

use std::path::Path;

use common::{tmp_root_with_carts, Loaded, StubSnapshot};
use omega_input::Action;
use omega_store::{read_app_state, write_app_state, AppState, Core, Platform, StateRing};
use omega_zero::app::{App, Phase};
use omega_zero::persist;

/// What Genesis Plus GX holds for a game: 64 KB, `0xFF` wherever the game wrote nothing.
const HELD: usize = 0x10000;

/// The save RAM as the core gives it before its first frame, `data` at its start.
fn padded(data: &[u8]) -> Vec<u8> {
    let mut sav = vec![0xffu8; HELD];
    sav[..data.len()].copy_from_slice(data);
    sav
}

fn sav_file(root: &Path) -> std::path::PathBuf {
    root.join("Saves/MD/Sonic 3.sav")
}

fn write(root: &Path, sav: &[u8]) -> bool {
    persist::write_sav(root, Platform::Md, "Sonic 3", sav).expect("write the save")
}

/// The save file on the card and its inode. A write puts a new file in the old one's place, so
/// the inode tells of one that the bytes and the clock would not.
fn on_card(root: &Path) -> (Vec<u8>, u64) {
    use std::os::unix::fs::MetadataExt;
    let at = sav_file(root);
    let inode = std::fs::metadata(&at).expect("the save's inode").ino();
    (std::fs::read(&at).expect("the save"), inode)
}

#[test]
fn a_mega_drive_save_padded_with_ff_is_written_without_the_padding() {
    let d = tempfile::tempdir().unwrap();
    assert!(write(d.path(), &padded(&[1, 2, 3, 4])));
    assert_eq!(std::fs::read(sav_file(d.path())).unwrap(), [1, 2, 3, 4]);
}

#[test]
fn a_save_written_before_the_first_frame_is_the_one_written_after_it() {
    let before = tempfile::tempdir().unwrap();
    let after = tempfile::tempdir().unwrap();
    let data = [0x53, 0x33, 0x4b, 0x00, 0x00, 0x07];
    write(before.path(), &padded(&data));
    write(after.path(), &data);
    assert_eq!(
        std::fs::read(sav_file(before.path())).unwrap(),
        std::fs::read(sav_file(after.path())).unwrap()
    );
}

#[test]
fn ff_inside_a_mega_drive_save_is_kept() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), &padded(&[1, 0xff, 0xff, 2, 0xff]));
    assert_eq!(
        std::fs::read(sav_file(d.path())).unwrap(),
        [1, 0xff, 0xff, 2],
        "only the 0xFF after the last byte of the game's is padding"
    );
}

#[test]
fn a_mega_drive_save_with_no_ff_at_its_end_is_written_whole() {
    let d = tempfile::tempdir().unwrap();
    let full = vec![0x5au8; HELD];
    assert!(write(d.path(), &full));
    assert_eq!(std::fs::read(sav_file(d.path())).unwrap(), full);
}

#[test]
fn a_mega_drive_save_of_nothing_but_ff_writes_no_file() {
    let d = tempfile::tempdir().unwrap();
    assert!(!write(d.path(), &padded(&[])));
    assert!(!write(d.path(), &[0xff]));
    assert!(!write(d.path(), &[]));
    assert!(
        !d.path().join("Saves/MD").exists(),
        "a game with no save got a file, and RomM would be sent it"
    );
}

#[test]
fn a_mega_drive_save_of_nothing_but_ff_leaves_the_save_on_the_card_alone() {
    let d = tempfile::tempdir().unwrap();
    assert!(write(d.path(), &[1, 2, 3, 4]));
    let kept = on_card(d.path());
    assert!(!write(d.path(), &padded(&[])));
    assert_eq!(on_card(d.path()), kept);
}

#[test]
fn a_padded_save_on_the_card_is_not_rewritten_for_the_same_bytes_without_the_padding() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Saves/MD")).unwrap();
    std::fs::write(sav_file(d.path()), padded(&[1, 2, 3, 4])).unwrap();
    let kept = on_card(d.path());
    assert!(
        !write(d.path(), &[1, 2, 3, 4]),
        "the game saved nothing new, and a file that changes is sent to RomM"
    );
    assert!(!write(d.path(), &padded(&[1, 2, 3, 4])));
    assert_eq!(on_card(d.path()), kept);
}

#[test]
fn a_padded_save_on_the_card_is_replaced_when_the_game_saves_something_else() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Saves/MD")).unwrap();
    std::fs::write(sav_file(d.path()), padded(&[1, 2, 3, 4])).unwrap();
    assert!(write(d.path(), &padded(&[1, 2, 3, 5])));
    assert_eq!(std::fs::read(sav_file(d.path())).unwrap(), [1, 2, 3, 5]);
    assert!(
        write(d.path(), &[1, 2, 3]),
        "a shorter save is another save"
    );
    assert_eq!(std::fs::read(sav_file(d.path())).unwrap(), [1, 2, 3]);
}

#[test]
fn a_first_save_replaces_a_file_of_nothing_but_ff() {
    // A card can hold such a file from before a Mega Drive save was cut.
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Saves/MD")).unwrap();
    std::fs::write(sav_file(d.path()), padded(&[])).unwrap();
    assert!(write(d.path(), &[1, 2, 3, 4]));
    assert_eq!(std::fs::read(sav_file(d.path())).unwrap(), [1, 2, 3, 4]);
}

#[test]
fn a_padded_srm_beside_no_sav_is_the_save_on_the_card() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Saves/MD")).unwrap();
    std::fs::write(d.path().join("Saves/MD/Sonic 3.srm"), padded(&[1, 2, 3, 4])).unwrap();
    assert!(!write(d.path(), &padded(&[1, 2, 3, 4])));
    assert!(!sav_file(d.path()).exists());
}

#[test]
fn the_ff_at_the_end_of_another_systems_save_is_its_own() {
    for platform in Platform::ALL {
        if platform == Platform::Md {
            continue;
        }
        let d = tempfile::tempdir().unwrap();
        let at = |stem: &str| {
            d.path()
                .join("Saves")
                .join(platform.dir_name())
                .join(format!("{stem}.sav"))
        };
        // An erased flash chip reads so, as a Game Boy Advance game's does before its first save.
        let blank = vec![0xffu8; 0x2000];
        assert!(persist::write_sav(d.path(), platform, "Blank", &blank).unwrap());
        assert_eq!(std::fs::read(at("Blank")).unwrap(), blank, "{platform:?}");

        let mut tail = vec![0xffu8; 0x2000];
        tail[..4].copy_from_slice(&[1, 2, 3, 4]);
        assert!(persist::write_sav(d.path(), platform, "Tail", &tail).unwrap());
        assert_eq!(std::fs::read(at("Tail")).unwrap(), tail, "{platform:?}");
        assert!(
            persist::write_sav(d.path(), platform, "Tail", &[1, 2, 3, 4]).unwrap(),
            "{platform:?}: a save without its last bytes is another save"
        );
        assert_eq!(std::fs::read(at("Tail")).unwrap(), [1, 2, 3, 4]);
    }
}

/// An app with the Mega Drive cart `Sonic 3` on its way in and its core open, which gives `sav`
/// as its save RAM. No frame of the game has run.
fn going_in(root: &Path, sav: Vec<u8>) -> App {
    // A card with one game alone keeps it in, so there is a second.
    std::fs::create_dir_all(root.join("Games/MD")).unwrap();
    for stem in ["Sonic 3", "Thunder Force IV"] {
        std::fs::write(root.join(format!("Games/MD/{stem}.md")), vec![0u8; 0x8000]).unwrap();
    }
    write_app_state(
        root,
        &AppState {
            cart: Some("Sonic 3".into()),
            cart_platform: Some(Platform::Md),
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
    .expect("write omega-zero.state");
    let mut a = App::boot(root);
    assert_eq!(
        a.seated_cart().map(|c| c.platform),
        Some(Platform::Md),
        "the game did not go in"
    );
    // The session does this when it opens the game's core.
    a.set_platform(Platform::Md);
    a.set_core(Core::GenesisPlusGx);
    a.set_snapshot(Box::new(StubSnapshot {
        state: vec![9u8; 1024],
        sav: Some(sav),
        thumb: None,
        loaded: Loaded::default(),
    }));
    a.on_core_ready();
    assert!(
        matches!(a.phase(), Phase::Inserting { .. }),
        "the cart is not on its way in"
    );
    a
}

fn resume(root: &Path) -> Option<Vec<u8>> {
    StateRing::new(root, Platform::Md, Core::GenesisPlusGx, "Sonic 3")
        .read_resume()
        .unwrap()
}

#[test]
fn an_eject_before_the_first_frame_of_a_game_with_no_save_writes_no_save() {
    let d = tmp_root_with_carts(&[]);
    let mut a = going_in(d.path(), padded(&[]));
    a.apply(Action::Eject);
    assert!(matches!(a.phase(), Phase::Ejecting { .. }));
    assert!(resume(d.path()).is_some(), "the eject wrote nothing at all");
    assert_eq!(read_app_state(d.path()).cart, None);
    assert!(!sav_file(d.path()).exists());
}

#[test]
fn an_eject_before_the_first_frame_leaves_the_games_save_as_it_was() {
    let d = tmp_root_with_carts(&[]);
    std::fs::create_dir_all(d.path().join("Saves/MD")).unwrap();
    std::fs::write(sav_file(d.path()), [1, 2, 3, 4]).unwrap();
    let kept = on_card(d.path());
    let mut a = going_in(d.path(), padded(&[1, 2, 3, 4]));
    a.apply(Action::Eject);
    assert!(resume(d.path()).is_some(), "the eject wrote nothing at all");
    assert_eq!(on_card(d.path()), kept);
}

#[test]
fn a_flush_of_a_padded_save_writes_it_without_its_padding() {
    let d = tmp_root_with_carts(&[]);
    let mut a = going_in(d.path(), padded(&[1, 2, 3, 4]));
    // A flush writes nothing until the cart is in.
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    assert!(matches!(a.phase(), Phase::Playing { .. }));
    a.flush_resume();
    assert!(resume(d.path()).is_some(), "the flush wrote nothing at all");
    assert_eq!(std::fs::read(sav_file(d.path())).unwrap(), [1, 2, 3, 4]);
}
