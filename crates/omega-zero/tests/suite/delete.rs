//! Taking a game off the card. Y on the shelf opens DELETE for the cart the shelf is on, with
//! its cursor on KEEP; the game goes only with a move of the cursor and then A. Its ROM is the
//! one file that changes on the card: its save, its save states and its label stay. Where saves
//! sync with RomM the worker is asked first, and a save it still has to send, a conflict, a call
//! under way, a sync that is not running or one that does not answer keeps the game. Under a
//! save yet to be sent, and under a sync that is not running, the DELETE row reads DELETE ANYWAY
//! with the cursor back on KEEP; a move of the cursor and A once more ask the worker again, with
//! the reason put aside, and the game goes once it lets it. A console with no pairing keeps the
//! last two games whose ROMs are on the card, and a PlayStation game is refused.
//!
//! Set KIT_OUT to a folder to have each panel written there as a PNG.

use crate::common;
use crate::romm_app::{game, Rig};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{tmp_root_with_carts, write_gb_cart};
use omega_input::{Action, Btn};
use omega_store::Platform;
use omega_ui::kit::palette::palette;
use omega_ui::kit::panel::panel_face;
use omega_ui::kit::pixel::text_width;
use omega_ui::kit::row::{panel_height, ROW_H};
use omega_ui::{Draw, TexId, UndoFace};
use omega_zero::app::{App, Phase};
use omega_zero::nav::Dir;
use omega_zero::romm::{Needed, RommEvent, RommJob};
use omega_zero::screens::bar::{actions_on, Actions};
use omega_zero::screens::delete::{
    delete_face, DeleteRow, DeleteScreen, DeleteView, Kept, ANYWAY, STAYS, TITLE, WIDTH,
};
use omega_zero::screens::lone::{fitted, notes_height, Lone, NOTE_X};
use tempfile::TempDir;

const PANEL: TexId = TexId::from_raw(970);
const CARTS: [TexId; 3] = [
    TexId::from_raw(900),
    TexId::from_raw(901),
    TexId::from_raw(902),
];

/// Everything DELETE can say under its rows in place of what stays.
const KEPT: [Kept; 7] = [
    Kept::Needed(Needed::Unsent),
    Kept::Needed(Needed::Conflict),
    Kept::Needed(Needed::Busy),
    Kept::Needed(Needed::Unknown),
    Kept::NoAnswer,
    Kept::LastTwo,
    Kept::Failed,
];

fn write(root: &Path, rel: &str) -> PathBuf {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().expect("a folder to write in")).expect("create dir");
    std::fs::write(&path, rel.as_bytes()).expect("write file");
    path
}

/// Every file under `root`, with what it holds.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("read dir").flatten() {
            let path = entry.path();
            match entry.file_type().expect("file type").is_dir() {
                true => dirs.push(path),
                false => {
                    let held = std::fs::read(&path).unwrap_or_default();
                    found.insert(path.strip_prefix(root).unwrap().to_path_buf(), held);
                }
            }
        }
    }
    found
}

fn rom(root: &Path, stem: &str) -> PathBuf {
    root.join(format!("Games/GBA/{stem}.gba"))
}

/// A card with three GBA games and no pairing, on the shelf, on Emerald.
fn on_shelf() -> (TempDir, App) {
    let d = tmp_root_with_carts(&["Emerald", "Fusion", "Ruby"]);
    let a = booted(&d);
    (d, a)
}

fn booted(d: &TempDir) -> App {
    let mut a = common::boot(d.path());
    a.tick_ms(16);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    a
}

fn press(a: &mut App, btn: Btn) {
    a.apply(Action::GbaDown(btn));
    a.apply(Action::GbaUp(btn));
    a.update(0.016);
}

/// Y, Down and A: DELETE opened on the cart the shelf is on, and told to delete it.
fn delete(a: &mut App) {
    for btn in [Btn::Y, Btn::Down, Btn::A] {
        press(a, btn);
    }
}

fn screen(a: &App) -> &DeleteScreen {
    match a.phase() {
        Phase::Delete(screen) => screen,
        other => panic!("DELETE is not open: {other:?}"),
    }
}

fn stems(a: &App) -> Vec<&str> {
    a.carts().map(|c| c.stem.as_str()).collect()
}

fn frame(a: &App) -> Vec<Draw> {
    let mut out = Vec::new();
    a.draw(&mut out);
    out
}

fn draws(out: &[Draw], tex: TexId) -> bool {
    out.iter().any(|d| match *d {
        Draw::Tex { tex: t, .. } | Draw::Spun { tex: t, .. } | Draw::Turned { tex: t, .. } => {
            t == tex
        }
        _ => false,
    })
}

/// The way the last move slid, and whether it left DELETE.
fn slid(a: &App) -> (Dir, bool) {
    let slide = a.slide().expect("the move did not slide");
    (slide.dir, matches!(slide.from, Phase::Delete(_)))
}

#[test]
fn y_on_the_shelf_opens_delete_for_its_cart_with_the_cursor_on_keep() {
    let (d, mut a) = on_shelf();
    press(&mut a, Btn::Right);
    a.apply(Action::GbaDown(Btn::Y));
    assert_eq!(slid(&a), (Dir::Deeper, false));
    let s = screen(&a);
    assert_eq!(
        (s.platform, s.rom.as_path(), s.name.as_str()),
        (Platform::Gba, rom(d.path(), "Fusion").as_path(), "Fusion")
    );
    assert_eq!((s.row, s.kept, s.asking()), (DeleteRow::Keep, None, false));
    assert_eq!(
        a.delete_view(),
        Some(DeleteView {
            title: "DELETE",
            rows: ["KEEP", "DELETE"],
            lit: 0,
            notes: ["Fusion".into(), "Its save and save states stay.".into()],
        })
    );
}

#[test]
fn up_and_down_move_the_cursor_between_its_two_rows() {
    let (_d, mut a) = on_shelf();
    press(&mut a, Btn::Y);
    for (btn, row) in [
        (Btn::Down, DeleteRow::Delete),
        (Btn::Down, DeleteRow::Keep),
        (Btn::Up, DeleteRow::Delete),
        (Btn::Up, DeleteRow::Keep),
        (Btn::Left, DeleteRow::Keep),
        (Btn::Right, DeleteRow::Keep),
        (Btn::X, DeleteRow::Keep),
        (Btn::Y, DeleteRow::Keep),
        (Btn::Start, DeleteRow::Keep),
    ] {
        press(&mut a, btn);
        assert_eq!(screen(&a).row, row, "after {btn:?}");
    }
    assert_eq!(a.delete_view().map(|v| v.lit), Some(0));
    press(&mut a, Btn::Down);
    assert_eq!(a.delete_view().map(|v| v.lit), Some(1));
}

#[test]
fn b_and_a_on_keep_go_back_to_the_shelf_with_the_game_still_there() {
    let (d, mut a) = on_shelf();
    let before = files(d.path());
    for keys in [
        &[Btn::Y, Btn::B][..],
        &[Btn::Y, Btn::A],
        &[Btn::Y, Btn::Down, Btn::B],
        &[Btn::Y, Btn::Down, Btn::Up, Btn::A],
    ] {
        for btn in keys {
            a.apply(Action::GbaDown(*btn));
            a.apply(Action::GbaUp(*btn));
        }
        assert!(matches!(a.phase(), Phase::Shelf), "after {keys:?}");
        assert_eq!(slid(&a), (Dir::Back, true), "after {keys:?}");
        assert_eq!(stems(&a), ["Emerald", "Fusion", "Ruby"], "after {keys:?}");
        assert_eq!(a.selected_stem(), Some("Emerald"));
        a.update(1.0);
    }
    assert_eq!(files(d.path()), before);
}

#[test]
fn down_then_a_deletes_the_rom_and_nothing_else_on_the_card() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion", "Ruby"]);
    for kept in [
        "Games/GBA/Emerald.txt",
        "Games/GB/Emerald.gb",
        "Games/GB/Tetris.gb",
        "Saves/GBA/Emerald.sav",
        "Saves/GBA/Fusion.sav",
        "States/GBA/mgba/Emerald/resume.state",
        "States/GBA/mgba/Emerald/1.state",
        "Labels/GBA/Emerald.png",
        "Labels/GBA/.cut/Emerald.png",
        "Config/selected_core.ini",
        "Config/grout-pending",
    ] {
        write(d.path(), kept);
    }
    let mut a = booted(&d);
    let mut before = files(d.path());
    for btn in [Btn::Y, Btn::Down] {
        press(&mut a, btn);
    }
    a.apply(Action::GbaDown(Btn::A));
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert_eq!(slid(&a), (Dir::Back, true));
    assert!(
        before.remove(Path::new("Games/GBA/Emerald.gba")).is_some(),
        "the ROM was never there"
    );
    assert_eq!(files(d.path()), before, "more than the ROM changed");
    assert_eq!(stems(&a), ["Fusion", "Ruby", "Emerald", "Tetris"]);
    assert_eq!(a.delete_view(), None);
}

#[test]
fn the_shelf_goes_on_to_the_cart_after_the_one_deleted_or_to_the_last() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion", "Ruby", "Sapphire"]);
    let mut a = booted(&d);
    press(&mut a, Btn::Right);
    assert_eq!(a.selected_stem(), Some("Fusion"));
    delete(&mut a);
    assert_eq!(stems(&a), ["Emerald", "Ruby", "Sapphire"]);
    assert_eq!(a.selected_stem(), Some("Ruby"));
    press(&mut a, Btn::Right);
    assert_eq!(a.selected_stem(), Some("Sapphire"));
    delete(&mut a);
    assert_eq!(stems(&a), ["Emerald", "Ruby"]);
    assert_eq!(a.selected_stem(), Some("Ruby"));
}

#[test]
fn a_game_deleted_can_no_longer_be_put_in() {
    let (_d, mut a) = on_shelf();
    delete(&mut a);
    assert_eq!(a.selected_stem(), Some("Fusion"));
    a.apply(Action::Insert);
    match a.phase() {
        Phase::Inserting { cart, .. } => assert_eq!(cart, "Fusion"),
        other => panic!("no game went in: {other:?}"),
    }
}

#[test]
fn a_second_press_of_the_a_that_deleted_a_game_does_not_start_the_next() {
    let (_d, mut a) = on_shelf();
    delete(&mut a);
    press(&mut a, Btn::A);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    a.update(0.6);
    press(&mut a, Btn::A);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    a.update(0.2);
    press(&mut a, Btn::A);
    match a.phase() {
        Phase::Inserting { cart, .. } => assert_eq!(cart, "Fusion"),
        other => panic!("the shelf takes no A: {other:?}"),
    }
}

#[test]
fn a_held_before_delete_opened_starts_no_game_under_it() {
    let (d, mut a) = on_shelf();
    a.apply(Action::GbaDown(Btn::A));
    press(&mut a, Btn::Y);
    a.apply(Action::GbaUp(Btn::A));
    a.update(2.0);
    assert!(matches!(a.phase(), Phase::Delete(_)), "{:?}", a.phase());
    press(&mut a, Btn::B);
    a.update(2.0);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(rom(d.path(), "Emerald").exists());
}

#[test]
fn an_a_let_go_on_the_shelf_delete_was_shut_on_starts_no_game() {
    let (_d, mut a) = on_shelf();
    // all between two frames: nothing but DELETE opening has let go of the A
    for action in [
        Action::GbaDown(Btn::A),
        Action::GbaDown(Btn::Y),
        Action::GbaDown(Btn::B),
        Action::GbaUp(Btn::A),
    ] {
        a.apply(action);
    }
    a.update(2.0);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
}

#[test]
fn a_shelf_left_empty_gives_way_to_the_next_with_a_game() {
    let d = tmp_root_with_carts(&["Emerald"]);
    write_gb_cart(&d, "Tetris", "TETRIS");
    for file in ["Mario.sfc", "Zelda.sfc"] {
        write(d.path(), &format!("Games/SNES/{file}"));
    }
    let mut a = booted(&d);
    assert_eq!(a.pill_text().as_deref(), Some("GBA"));
    delete(&mut a);
    assert!(!rom(d.path(), "Emerald").exists());
    assert_eq!(a.pill_text().as_deref(), Some("GB"), "the shelf before it");
    assert_eq!(a.selected_stem(), Some("Tetris"));
    assert_eq!(stems(&a), ["Tetris", "Mario", "Zelda"]);
}

#[test]
fn a_console_with_no_pairing_keeps_its_last_two_games() {
    let (d, mut a) = on_shelf();
    delete(&mut a);
    assert_eq!(stems(&a), ["Fusion", "Ruby"]);
    let before = files(d.path());
    delete(&mut a);
    let s = screen(&a);
    assert_eq!((s.row, s.kept), (DeleteRow::Delete, Some(Kept::LastTwo)));
    assert_eq!(
        a.delete_view().map(|v| v.notes),
        Some(["Fusion".into(), "The last two games stay.".into()])
    );
    press(&mut a, Btn::A);
    assert_eq!(screen(&a).kept, Some(Kept::LastTwo));
    press(&mut a, Btn::B);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert_eq!(stems(&a), ["Fusion", "Ruby"]);
    assert_eq!(files(d.path()), before);
}

#[test]
fn the_last_two_games_are_those_on_the_card_not_those_on_the_shelf() {
    // a game taken off the card by hand is on the shelf until the next boot
    let (d, mut a) = on_shelf();
    std::fs::remove_file(rom(d.path(), "Ruby")).unwrap();
    delete(&mut a);
    assert_eq!(
        screen(&a).kept,
        Some(Kept::LastTwo),
        "one game would be left"
    );
    assert!(rom(d.path(), "Emerald").exists());
    press(&mut a, Btn::B);
    // the game that has gone already leaves two behind it, and takes only its cart
    press(&mut a, Btn::Right);
    press(&mut a, Btn::Right);
    assert_eq!(a.selected_stem(), Some("Ruby"));
    delete(&mut a);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert_eq!(stems(&a), ["Emerald", "Fusion"]);
}

#[test]
fn a_game_gone_from_the_card_already_gives_up_its_cart_with_one_game_left() {
    let (d, mut a) = on_shelf();
    std::fs::remove_file(rom(d.path(), "Fusion")).unwrap();
    std::fs::remove_file(rom(d.path(), "Ruby")).unwrap();
    press(&mut a, Btn::Right);
    press(&mut a, Btn::Right);
    assert_eq!(a.selected_stem(), Some("Ruby"));
    delete(&mut a);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert_eq!(stems(&a), ["Emerald", "Fusion"]);
    assert!(rom(d.path(), "Emerald").exists());
}

#[test]
fn the_only_game_on_the_card_goes_for_it_leaves_none_alone() {
    let (d, mut a) = on_shelf();
    std::fs::remove_file(rom(d.path(), "Fusion")).unwrap();
    std::fs::remove_file(rom(d.path(), "Ruby")).unwrap();
    delete(&mut a);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(!rom(d.path(), "Emerald").exists());
    assert_eq!(stems(&a), ["Fusion", "Ruby"]);
}

#[test]
fn a_playstation_game_is_refused() {
    let d = crate::keys::root_with_games(Platform::Ps1, &["Ridge Racer", "Wipeout", "Xevious"]);
    let mut a = common::boot(d.path());
    a.tick_ms(16);
    let before = files(d.path());
    assert_eq!(a.pill_text().as_deref(), Some("PS1"));
    assert_eq!(stems(&a).len(), 3);
    a.apply(Action::GbaDown(Btn::Y));
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(a.slide().is_none());
    assert!(a.refusal_active(a.now()), "the carts did not shake");
    assert_eq!(a.delete_view(), None);
    assert_eq!(files(d.path()), before);
}

#[test]
fn y_under_the_core_picker_opens_nothing() {
    let (_d, mut a) = on_shelf();
    press(&mut a, Btn::X);
    assert!(a.core_picker().is_some(), "the core picker did not open");
    press(&mut a, Btn::Y);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(a.core_picker().is_some());
}

#[test]
fn an_app_with_no_card_opens_no_delete() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion", "Ruby"]);
    let mut a = App::new(omega_store::scan(d.path()).unwrap());
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert_eq!(a.selected_stem(), Some("Emerald"));
    press(&mut a, Btn::Y);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
}

/// A SNES shelf of Mario and two games named Zelda, with DELETE open on the Zelda `nth` along
/// the shelf; the file it is about, and the other Zelda's.
fn twins(nth: usize) -> (TempDir, App, PathBuf, PathBuf) {
    let d = tmp_root_with_carts(&[]);
    for file in ["Mario.sfc", "Zelda.sfc", "Zelda.smc"] {
        write(d.path(), &format!("Games/SNES/{file}"));
    }
    write(d.path(), "Saves/SNES/Zelda.srm");
    let mut a = booted(&d);
    a.set_faces(CARTS.to_vec());
    assert_eq!(stems(&a), ["Mario", "Zelda", "Zelda"]);
    for _ in 0..nth {
        press(&mut a, Btn::Right);
    }
    press(&mut a, Btn::Y);
    let gone = screen(&a).rom.clone();
    let stays = gone.with_extension(match gone.extension().and_then(|e| e.to_str()) {
        Some("sfc") => "smc",
        _ => "sfc",
    });
    (d, a, gone, stays)
}

#[test]
fn one_of_two_games_of_a_name_goes_and_the_other_stays() {
    for nth in [1, 2] {
        let (d, mut a, gone, stays) = twins(nth);
        let nth_rom = a.carts().nth(nth).map(|c| c.rom.clone());
        assert_eq!(nth_rom.as_deref(), Some(gone.as_path()), "{nth}");
        assert_eq!(
            Some(screen(&a).name.as_str()),
            gone.file_name().and_then(|f| f.to_str()),
            "which of the two is not told"
        );
        press(&mut a, Btn::Down);
        press(&mut a, Btn::A);
        assert!(!gone.exists(), "{} is still there", gone.display());
        assert!(stays.exists(), "{} went too", stays.display());
        let left: Vec<&Path> = a.carts().map(|c| c.rom.as_path()).collect();
        assert_eq!(
            left,
            [d.path().join("Games/SNES/Mario.sfc").as_path(), &stays]
        );
        assert_eq!(a.selected_stem(), Some("Zelda"));
        assert!(d.path().join("Saves/SNES/Zelda.srm").exists());
        assert_eq!(a.take_dropped_faces(), [CARTS[nth]]);
        // the one left is drawn again: its name's label was the other's to wear
        let again: Vec<(PathBuf, TexId)> = a
            .take_stale_faces()
            .into_iter()
            .map(|(cart, face)| (cart.rom, face))
            .collect();
        assert_eq!(again, [(stays, CARTS[3 - nth])]);
    }
}

#[test]
fn a_rom_that_will_not_go_leaves_its_cart_and_says_so() {
    let (d, mut a) = on_shelf();
    press(&mut a, Btn::Y);
    // a folder where the ROM was is not a file to delete
    let path = rom(d.path(), "Emerald");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    write(d.path(), "Games/GBA/Emerald.gba/inside.txt");
    press(&mut a, Btn::Down);
    press(&mut a, Btn::A);
    let s = screen(&a);
    assert_eq!((s.row, s.kept), (DeleteRow::Delete, Some(Kept::Failed)));
    assert_eq!(
        a.delete_view().map(|v| v.notes),
        Some(["Emerald".into(), "It could not be deleted.".into()])
    );
    assert!(path.join("inside.txt").exists());
    assert_eq!(stems(&a), ["Emerald", "Fusion", "Ruby"]);
    assert_eq!(a.take_dropped_faces(), []);
    press(&mut a, Btn::B);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    // and no A is held back from the shelf for a game that did not go
    press(&mut a, Btn::Right);
    press(&mut a, Btn::A);
    assert!(matches!(a.phase(), Phase::Inserting { .. }));
}

#[test]
fn a_rom_gone_already_takes_its_cart_with_it() {
    let (d, mut a) = on_shelf();
    std::fs::remove_file(rom(d.path(), "Emerald")).unwrap();
    delete(&mut a);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert_eq!(stems(&a), ["Fusion", "Ruby"]);
}

#[test]
fn with_no_worker_a_save_that_waited_to_be_sent_waits_no_more() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion", "Ruby"]);
    let list = d.path().join("Config/grout-pending");
    std::fs::write(&list, "GBA/Emerald.gba\nGBA/Fusion.gba\n").unwrap();
    let mut a = booted(&d);
    assert!(!a.romm().paired());
    delete(&mut a);
    assert!(!rom(d.path(), "Emerald").exists());
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "GBA/Fusion.gba\n");
}

#[test]
fn the_face_of_a_cart_deleted_is_handed_back_once_to_be_let_go() {
    let (_d, mut a) = on_shelf();
    a.set_faces(CARTS.to_vec());
    assert_eq!(a.take_dropped_faces(), []);
    press(&mut a, Btn::Right);
    delete(&mut a);
    assert_eq!(a.take_dropped_faces(), [CARTS[1]]);
    assert_eq!(a.take_dropped_faces(), []);
    assert_eq!(a.take_stale_faces(), [], "no cart is left to draw again");
    assert_eq!(a.face_of(Platform::Gba, "Emerald"), Some(CARTS[0]));
    assert_eq!(a.face_of(Platform::Gba, "Ruby"), Some(CARTS[2]));
    assert_eq!(a.face_of(Platform::Gba, "Fusion"), None);
    a.update(2.0);
    let out = frame(&a);
    assert!(draws(&out, CARTS[0]) && draws(&out, CARTS[2]));
    assert!(!draws(&out, CARTS[1]), "the cart deleted is still drawn");
}

#[test]
fn delete_is_drawn_as_its_panel_over_the_backdrop_with_every_menus_bar() {
    let (_d, mut a) = on_shelf();
    a.set_faces(CARTS.to_vec());
    a.set_delete_panel(Lone {
        tex: PANEL,
        w: WIDTH,
        h: 60,
    });
    a.update(2.0);
    assert!(!draws(&frame(&a), PANEL), "the panel is on the shelf");
    press(&mut a, Btn::Y);
    assert_eq!(actions_on(a.phase()), Some(Actions::Menu));
    assert!(a.bar_hints(a.phase()).is_empty());
    a.update(2.0);
    let out = frame(&a);
    assert!(draws(&out, PANEL), "the panel is not drawn");
    assert!(!draws(&out, CARTS[0]), "a cart is drawn under the panel");
    press(&mut a, Btn::B);
    a.update(2.0);
    let out = frame(&a);
    assert!(!draws(&out, PANEL) && draws(&out, CARTS[0]));
}

#[test]
fn closing_the_lid_shuts_delete_and_keeps_the_game() {
    let (d, mut a) = on_shelf();
    press(&mut a, Btn::Y);
    press(&mut a, Btn::Down);
    a.apply(Action::LidClose);
    a.apply(Action::LidOpen);
    assert!(matches!(a.phase(), Phase::Shelf), "{:?}", a.phase());
    assert!(rom(d.path(), "Emerald").exists());
    assert_eq!(stems(&a), ["Emerald", "Fusion", "Ruby"]);
}

fn rig_press(r: &mut Rig, btn: Btn) {
    r.a.apply(Action::GbaDown(btn));
    r.a.apply(Action::GbaUp(btn));
    r.run(16);
}

/// The asking whether `stem` may go, as a paired console's app sends it.
fn remove(stem: &str, ticket: u64) -> RommJob {
    RommJob::Remove {
        game: game(stem),
        ticket,
        paired: true,
        aside: None,
    }
}

/// As `remove`, with DELETE ANYWAY chosen over `aside`.
fn remove_over(stem: &str, ticket: u64, aside: Needed) -> RommJob {
    RommJob::Remove {
        game: game(stem),
        ticket,
        paired: true,
        aside: Some(aside),
    }
}

/// Paired, on the shelf with Emerald and Fusion, DELETE open on Emerald and A pressed on its
/// DELETE row: the worker has been asked, with ticket 1.
fn asked() -> Rig {
    let mut r = Rig::shelf();
    for btn in [Btn::Y, Btn::Down, Btn::A] {
        rig_press(&mut r, btn);
    }
    assert_eq!(asks(&r), [remove("Emerald", 1)]);
    assert!(screen(&r.a).asking());
    r
}

/// What the worker has been told about games leaving the card since this was last looked at.
fn asks(r: &Rig) -> Vec<RommJob> {
    let asked = r.romm.take().into_iter();
    asked
        .filter(|job| matches!(job, RommJob::Remove { .. } | RommJob::Removed(_)))
        .collect()
}

fn answer(r: &mut Rig, stem: &str, ticket: u64, needed: Option<Needed>) {
    r.romm.say(RommEvent::Removable {
        game: game(stem),
        ticket,
        needed,
    });
    r.run(16);
}

#[test]
fn a_paired_console_asks_the_save_sync_and_deletes_once_it_says_the_rom_is_not_needed() {
    let mut r = asked();
    let path = rom(r.d.path(), "Emerald");
    r.run(500);
    assert!(path.exists(), "deleted before the worker answered");
    assert!(matches!(r.a.phase(), Phase::Delete(_)));
    answer(&mut r, "Emerald", 1, None);
    assert!(!path.exists());
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    assert_eq!(stems(&r.a), ["Fusion"]);
    assert_eq!(
        asks(&r),
        [RommJob::Removed(game("Emerald"))],
        "the worker is told the ROM has gone, once"
    );
}

#[test]
fn a_paired_console_may_delete_down_to_an_empty_shelf() {
    let mut r = asked();
    answer(&mut r, "Emerald", 1, None);
    for btn in [Btn::Y, Btn::Down, Btn::A] {
        rig_press(&mut r, btn);
    }
    assert_eq!(
        asks(&r),
        [RommJob::Removed(game("Emerald")), remove("Fusion", 2)]
    );
    answer(&mut r, "Fusion", 2, None);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    assert_eq!(stems(&r.a), [""; 0]);
    assert_eq!(r.a.selected_stem(), None);
    r.run(1_000);
    for btn in [Btn::Y, Btn::A, Btn::Left, Btn::Right, Btn::Up, Btn::Down] {
        rig_press(&mut r, btn);
        assert!(matches!(r.a.phase(), Phase::Shelf), "after {btn:?}");
    }
    frame(&r.a);
}

#[test]
fn a_console_whose_pairing_is_lost_still_asks_the_worker_it_has() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion", "Ruby"]);
    crate::romm_app::paired(d.path());
    let mut r = Rig::boot(d, None);
    r.run(16);
    r.romm.say(RommEvent::Unpaired);
    r.run(16);
    r.romm.take();
    assert!(!r.a.romm().paired());
    for btn in [Btn::Y, Btn::Down, Btn::A] {
        rig_press(&mut r, btn);
    }
    // a call from before the pairing was lost may still be under way
    let asked = RommJob::Remove {
        game: game("Emerald"),
        ticket: 1,
        paired: false,
        aside: None,
    };
    assert_eq!(asks(&r), [asked]);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert!(screen(&r.a).asking());
}

#[test]
fn only_b_is_taken_while_the_save_sync_has_yet_to_answer() {
    let mut r = asked();
    for btn in [Btn::Up, Btn::Down, Btn::A, Btn::Y, Btn::X, Btn::Start] {
        rig_press(&mut r, btn);
        let s = screen(&r.a);
        assert_eq!((s.row, s.asking()), (DeleteRow::Delete, true), "{btn:?}");
    }
    assert_eq!(asks(&r), [], "asked again");
    assert!(rom(r.d.path(), "Emerald").exists());
}

#[test]
fn b_gives_up_an_asking_and_the_game_stays_whatever_the_save_sync_says_after() {
    let mut r = asked();
    rig_press(&mut r, Btn::B);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    answer(&mut r, "Emerald", 1, None);
    r.run(500);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(stems(&r.a), ["Emerald", "Fusion"]);
    assert_eq!(asks(&r), [], "the worker was told of a ROM that did not go");
}

#[test]
fn a_rom_the_save_sync_needs_stays_and_delete_says_why() {
    // under a reason that may be put aside the cursor goes back to KEEP
    let (keep, delete) = (DeleteRow::Keep, DeleteRow::Delete);
    for (needed, says, row) in [
        (Needed::Unsent, "Its save has yet to reach RomM.", keep),
        (
            Needed::Conflict,
            "Its saves here and in RomM differ.",
            delete,
        ),
        (Needed::Busy, "RomM is at work on it. Try again.", delete),
        (Needed::Unknown, "RomM may not have its save.", keep),
    ] {
        let mut r = asked();
        answer(&mut r, "Emerald", 1, Some(needed));
        let s = screen(&r.a);
        assert_eq!(
            (s.row, s.kept, s.asking()),
            (row, Some(Kept::Needed(needed)), false)
        );
        assert_eq!(
            r.a.delete_view().map(|v| v.notes),
            Some(["Emerald".into(), says.into()])
        );
        assert!(rom(r.d.path(), "Emerald").exists(), "{needed:?}");
        assert_eq!(stems(&r.a), ["Emerald", "Fusion"]);
        rig_press(&mut r, Btn::B);
        assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
        assert_eq!(asks(&r), []);
    }
}

/// DELETE ANYWAY chosen once the panel has given `needed` as its reason, with Down and A after
/// the time in which no A is taken: the worker has been asked again and told what was put aside,
/// with ticket 2.
fn anyway(needed: Needed) -> Rig {
    let mut r = asked();
    answer(&mut r, "Emerald", 1, Some(needed));
    assert_eq!(
        r.a.delete_view().map(|v| v.rows),
        Some(["KEEP", "DELETE ANYWAY"])
    );
    assert_eq!(screen(&r.a).row, DeleteRow::Keep);
    r.run(800);
    rig_press(&mut r, Btn::Down);
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [remove_over("Emerald", 2, needed)]);
    assert!(screen(&r.a).asking());
    assert!(rom(r.d.path(), "Emerald").exists());
    r
}

#[test]
fn delete_anyway_tells_the_save_sync_what_was_put_aside_and_the_game_goes_once_it_is_let() {
    for needed in [Needed::Unsent, Needed::Unknown] {
        let mut r = anyway(needed);
        for kept in ["Saves/GBA/Emerald.sav", "States/GBA/mgba/Emerald/1.state"] {
            write(r.d.path(), kept);
        }
        let mut before = files(r.d.path());
        answer(&mut r, "Emerald", 2, None);
        assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
        assert!(
            before.remove(Path::new("Games/GBA/Emerald.gba")).is_some(),
            "the ROM was never there"
        );
        assert_eq!(files(r.d.path()), before, "more than the ROM changed");
        assert_eq!(stems(&r.a), ["Fusion"]);
        assert_eq!(
            asks(&r),
            [RommJob::Removed(game("Emerald"))],
            "{needed:?}: the worker is told the ROM has gone, once"
        );
    }
}

#[test]
fn a_reason_the_save_sync_gives_again_keeps_a_game_told_to_go_anyway() {
    // whether a reason is put aside is the worker's to say, which holds its calls off the game
    for needed in [Needed::Unsent, Needed::Unknown] {
        let mut r = anyway(needed);
        answer(&mut r, "Emerald", 2, Some(needed));
        assert!(rom(r.d.path(), "Emerald").exists(), "{needed:?}");
        let s = screen(&r.a);
        assert_eq!(
            (s.row, s.kept),
            (DeleteRow::Keep, Some(Kept::Needed(needed)))
        );
        assert_eq!(asks(&r), []);
        r.run(800);
        rig_press(&mut r, Btn::Down);
        rig_press(&mut r, Btn::A);
        assert_eq!(asks(&r), [remove_over("Emerald", 3, needed)]);
    }
}

#[test]
fn a_second_press_of_the_a_that_asked_does_not_shut_delete() {
    let mut r = asked();
    answer(&mut r, "Emerald", 1, Some(Needed::Unsent));
    // the cursor is on KEEP now, where an A goes back to the shelf
    rig_press(&mut r, Btn::A);
    r.run(600);
    rig_press(&mut r, Btn::A);
    assert!(matches!(r.a.phase(), Phase::Delete(_)), "{:?}", r.a.phase());
    assert_eq!(screen(&r.a).row, DeleteRow::Keep);
    r.run(100);
    rig_press(&mut r, Btn::A);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(asks(&r), []);
}

#[test]
fn the_cursor_moves_at_once_under_delete_anyway_and_only_a_waits() {
    let mut r = asked();
    answer(&mut r, "Emerald", 1, Some(Needed::Unknown));
    rig_press(&mut r, Btn::Down);
    assert_eq!(screen(&r.a).row, DeleteRow::Delete);
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [], "asked by a press too soon to be meant");
    assert!(!screen(&r.a).asking());
    r.run(700);
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [remove_over("Emerald", 2, Needed::Unknown)]);
    // B is taken at once, as it is on every panel
    let mut r = asked();
    answer(&mut r, "Emerald", 1, Some(Needed::Unknown));
    rig_press(&mut r, Btn::B);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
}

#[test]
fn another_reason_is_shown_in_place_of_the_one_put_aside() {
    let mut r = anyway(Needed::Unsent);
    answer(&mut r, "Emerald", 2, Some(Needed::Unknown));
    assert!(rom(r.d.path(), "Emerald").exists());
    let s = screen(&r.a);
    assert_eq!(
        (s.row, s.kept),
        (DeleteRow::Keep, Some(Kept::Needed(Needed::Unknown)))
    );
    assert_eq!(
        r.a.delete_view().map(|v| v.notes),
        Some(["Emerald".into(), "RomM may not have its save.".into()])
    );
    assert_eq!(asks(&r), []);
    // the cursor was put back once more, and A waits once more
    rig_press(&mut r, Btn::Down);
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [], "asked by a press too soon to be meant");
    r.run(700);
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [remove_over("Emerald", 3, Needed::Unknown)]);
    answer(&mut r, "Emerald", 3, None);
    assert!(!rom(r.d.path(), "Emerald").exists());
    assert_eq!(asks(&r), [RommJob::Removed(game("Emerald"))]);
}

#[test]
fn a_conflict_or_a_call_under_way_keeps_a_game_told_to_go_anyway() {
    for needed in [Needed::Conflict, Needed::Busy] {
        let mut r = anyway(Needed::Unsent);
        answer(&mut r, "Emerald", 2, Some(needed));
        let s = screen(&r.a);
        assert_eq!(
            (s.row, s.kept),
            (DeleteRow::Delete, Some(Kept::Needed(needed)))
        );
        assert_eq!(r.a.delete_view().map(|v| v.rows), Some(["KEEP", "DELETE"]));
        // the row reads DELETE again, and an A on it puts nothing aside
        rig_press(&mut r, Btn::A);
        assert_eq!(asks(&r), [remove("Emerald", 3)], "{needed:?}");
        answer(&mut r, "Emerald", 3, Some(needed));
        let s = screen(&r.a);
        assert_eq!(
            (s.row, s.kept),
            (DeleteRow::Delete, Some(Kept::Needed(needed)))
        );
        // nor is the first reason, back again, put aside before it has been shown again
        rig_press(&mut r, Btn::A);
        assert_eq!(asks(&r), [remove("Emerald", 4)], "{needed:?}");
        answer(&mut r, "Emerald", 4, Some(Needed::Unsent));
        assert!(rom(r.d.path(), "Emerald").exists(), "{needed:?}");
        let s = screen(&r.a);
        assert_eq!(
            (s.row, s.kept),
            (DeleteRow::Keep, Some(Kept::Needed(Needed::Unsent)))
        );
    }
}

#[test]
fn a_save_sync_that_does_not_answer_keeps_a_game_told_to_go_anyway() {
    let mut r = anyway(Needed::Unknown);
    r.run(2_200);
    let s = screen(&r.a);
    assert_eq!(
        (s.row, s.kept, s.asking()),
        (DeleteRow::Delete, Some(Kept::NoAnswer), false)
    );
    assert_eq!(r.a.delete_view().map(|v| v.rows), Some(["KEEP", "DELETE"]));
    answer(&mut r, "Emerald", 2, None);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(asks(&r), []);
    // and the next asking puts nothing aside
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [remove("Emerald", 3)]);
}

#[test]
fn an_answer_older_than_two_seconds_is_not_acted_on() {
    // the worker keeps its own calls off a game it has let go only so long
    let mut r = asked();
    r.romm.say(RommEvent::Removable {
        game: game("Emerald"),
        ticket: 1,
        needed: None,
    });
    r.a.update(2.5);
    let s = screen(&r.a);
    assert_eq!((s.kept, s.asking()), (Some(Kept::NoAnswer), false));
    r.run(500);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(asks(&r), []);
}

#[test]
fn b_gives_up_a_game_told_to_go_anyway_and_delete_opens_afresh() {
    let mut r = anyway(Needed::Unsent);
    rig_press(&mut r, Btn::B);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    answer(&mut r, "Emerald", 2, None);
    r.run(500);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(asks(&r), []);
    // what was put aside is not put aside for the next time
    rig_press(&mut r, Btn::Y);
    let view = r.a.delete_view().expect("DELETE is not open");
    assert_eq!(view.rows, ["KEEP", "DELETE"]);
    assert_eq!(view.notes[1], STAYS);
    for btn in [Btn::Down, Btn::A] {
        rig_press(&mut r, btn);
    }
    assert_eq!(asks(&r), [remove("Emerald", 3)]);
    answer(&mut r, "Emerald", 3, Some(Needed::Unsent));
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(screen(&r.a).row, DeleteRow::Keep);
}

#[test]
fn a_rom_that_will_not_go_anyway_is_kept_and_the_worker_is_not_told() {
    let mut r = anyway(Needed::Unsent);
    let path = rom(r.d.path(), "Emerald");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    answer(&mut r, "Emerald", 2, None);
    let s = screen(&r.a);
    assert_eq!((s.kept, s.asking()), (Some(Kept::Failed), false));
    assert_eq!(r.a.delete_view().map(|v| v.rows), Some(["KEEP", "DELETE"]));
    assert_eq!(stems(&r.a), ["Emerald", "Fusion"]);
    assert_eq!(asks(&r), []);
    // a file that would not go is no reason to put aside
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [remove("Emerald", 3)]);
}

#[test]
fn a_game_kept_can_be_asked_for_again_and_only_the_last_asking_is_answered() {
    let mut r = asked();
    answer(&mut r, "Emerald", 1, Some(Needed::Busy));
    rig_press(&mut r, Btn::A);
    assert_eq!(asks(&r), [remove("Emerald", 2)]);
    assert!(screen(&r.a).asking());
    // the first asking's answer, said again, is not the second's
    answer(&mut r, "Emerald", 1, None);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert!(screen(&r.a).asking());
    answer(&mut r, "Emerald", 2, None);
    assert!(!rom(r.d.path(), "Emerald").exists());
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
}

#[test]
fn a_save_sync_that_does_not_answer_in_two_seconds_keeps_the_game() {
    let mut r = asked();
    r.run(1_800);
    assert!(screen(&r.a).asking());
    r.run(400);
    let s = screen(&r.a);
    assert_eq!((s.kept, s.asking()), (Some(Kept::NoAnswer), false));
    assert_eq!(
        r.a.delete_view().map(|v| v.notes),
        Some(["Emerald".into(), "The save sync did not answer.".into()])
    );
    // an answer that comes after all is to an asking given up
    answer(&mut r, "Emerald", 1, None);
    assert!(rom(r.d.path(), "Emerald").exists());
    assert!(matches!(r.a.phase(), Phase::Delete(_)));
    assert_eq!(asks(&r), []);
    rig_press(&mut r, Btn::Up);
    assert_eq!(screen(&r.a).row, DeleteRow::Keep, "a press is taken again");
}

#[test]
fn a_rom_that_will_not_go_once_the_save_sync_let_it_is_kept_and_the_worker_is_not_told() {
    let mut r = asked();
    let path = rom(r.d.path(), "Emerald");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    answer(&mut r, "Emerald", 1, None);
    let s = screen(&r.a);
    assert_eq!((s.kept, s.asking()), (Some(Kept::Failed), false));
    assert_eq!(stems(&r.a), ["Emerald", "Fusion"]);
    assert_eq!(asks(&r), []);
    rig_press(&mut r, Btn::B);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
}

#[test]
fn an_answer_that_comes_once_the_lid_has_shut_delete_takes_no_game() {
    let mut r = asked();
    r.a.apply(Action::LidClose);
    answer(&mut r, "Emerald", 1, None);
    r.a.apply(Action::LidOpen);
    r.run(500);
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    assert!(rom(r.d.path(), "Emerald").exists());
    assert_eq!(stems(&r.a), ["Emerald", "Fusion"]);
    // and the next asking is a new one
    for btn in [Btn::Y, Btn::Down, Btn::A] {
        rig_press(&mut r, btn);
    }
    assert_eq!(asks(&r), [remove("Emerald", 2)]);
    assert!(rom(r.d.path(), "Emerald").exists());
}

#[test]
fn a_game_the_save_sync_lets_go_under_the_power_menu_still_goes() {
    let mut r = asked();
    r.a.apply(Action::PowerHold);
    assert!(r.a.power_screen().is_some(), "the POWER menu did not open");
    answer(&mut r, "Emerald", 1, None);
    assert!(!rom(r.d.path(), "Emerald").exists());
    assert!(matches!(r.a.phase(), Phase::Shelf), "{:?}", r.a.phase());
    assert!(r.a.power_screen().is_some());
    assert_eq!(stems(&r.a), ["Fusion"]);
    frame(&r.a);
}

#[test]
fn with_a_worker_the_list_of_saves_to_send_is_the_workers_to_change() {
    let mut r = Rig::shelf();
    let list = r.d.path().join("Config/grout-pending");
    std::fs::write(&list, "GBA/Emerald.gba\n").unwrap();
    for btn in [Btn::Y, Btn::Down, Btn::A] {
        rig_press(&mut r, btn);
    }
    answer(&mut r, "Emerald", 1, None);
    assert!(!rom(r.d.path(), "Emerald").exists());
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "GBA/Emerald.gba\n");
}

#[test]
fn a_game_deleted_and_sent_again_from_romm_is_back_on_the_shelf() {
    let mut r = asked();
    r.a.set_faces(CARTS[..2].to_vec());
    answer(&mut r, "Emerald", 1, None);
    assert_eq!(stems(&r.a), ["Fusion"]);
    assert_eq!(r.a.take_dropped_faces(), [CARTS[0]]);
    std::fs::write(rom(r.d.path(), "Emerald"), vec![0u8; 0x100]).unwrap();
    r.romm.say(RommEvent::Installed {
        platform: Platform::Gba,
        stem: "Emerald".into(),
    });
    r.run(16);
    let new = r.a.take_new_carts();
    assert_eq!(new.len(), 1, "{new:?}");
    for cart in new {
        r.a.add_cart(cart, CARTS[2]);
    }
    assert_eq!(stems(&r.a), ["Emerald", "Fusion"]);
    assert_eq!(r.a.face_of(Platform::Gba, "Emerald"), Some(CARTS[2]));
    assert_eq!(r.a.selected_stem(), Some("Fusion"));
}

fn view(name: &str, row: DeleteRow, kept: Option<Kept>) -> DeleteView {
    let cart = omega_store::Cart {
        platform: Platform::Gba,
        stem: name.to_string(),
        rom: PathBuf::from(format!("/card/Games/GBA/{name}.gba")),
        label: None,
        title: String::new(),
        code: String::new(),
        shell: None,
    };
    let mut screen = DeleteScreen::new(&cart, false);
    (screen.row, screen.kept) = (row, kept);
    DeleteView::of(&screen)
}

/// The panel `view` makes, the size every DELETE panel is; with KIT_OUT set it is written there
/// to look at.
fn look(view: &DeleteView, name: &str) -> UndoFace {
    let face = delete_face(view, palette(0));
    let content = 2 * ROW_H + notes_height(2);
    assert_eq!((face.w, face.h), (WIDTH, panel_height(content)), "{name}");
    if let Some(dir) = std::env::var_os("KIT_OUT") {
        let file = std::fs::File::create(Path::new(&dir).join(format!("delete-{name}.png")));
        let mut png = png::Encoder::new(file.unwrap(), face.w, face.h);
        png.set_color(png::ColorType::Rgba);
        let mut png = png.write_header().unwrap();
        png.write_image_data(&face.rgba).unwrap();
    }
    face
}

/// How wide a note may be in the panel, in art pixels.
fn note_room() -> u32 {
    let panel = panel_face(WIDTH, panel_height(0), TITLE, true, palette(0));
    panel.well[2] - NOTE_X
}

#[test]
fn everything_delete_says_under_its_rows_fits_its_panel() {
    let room = note_room();
    assert!(text_width(STAYS) <= room, "too long: {STAYS}");
    let mut said = vec![STAYS];
    for kept in KEPT {
        let text = kept.text();
        assert!(text_width(text) <= room, "too long: {text}");
        assert!(!said.contains(&text), "said for two things: {text}");
        said.push(text);
    }
}

#[test]
fn delete_anyway_is_offered_only_over_a_save_yet_to_be_sent_or_a_sync_not_running() {
    let plain = view("Emerald", DeleteRow::Keep, None);
    assert_eq!(plain.rows, ["KEEP", "DELETE"]);
    for kept in KEPT {
        let offered = matches!(kept, Kept::Needed(Needed::Unsent | Needed::Unknown));
        let second = match offered {
            true => "DELETE ANYWAY",
            false => "DELETE",
        };
        assert_eq!(kept.anyway(), offered, "{kept:?}");
        let rows = view("Emerald", DeleteRow::Keep, Some(kept)).rows;
        assert_eq!(rows, ["KEEP", second], "{kept:?}");
    }
}

#[test]
fn delete_anyway_fits_the_panel_and_is_drawn_on_its_row() {
    assert_eq!(ANYWAY, "DELETE ANYWAY");
    assert!(text_width(ANYWAY) <= note_room(), "too long: {ANYWAY}");
    let unsent = Some(Kept::Needed(Needed::Unsent));
    let mut said = view("Emerald", DeleteRow::Keep, unsent);
    let anyway = look(&said, "anyway-keep");
    said.rows[1] = "DELETE";
    let plain = look(&said, "anyway-not");
    assert_ne!(anyway.rgba, plain.rgba, "the row reads as it did");
    let on = look(&view("Emerald", DeleteRow::Delete, unsent), "anyway-on");
    assert_ne!(anyway.rgba, on.rgba, "the cursor does not show");
}

#[test]
fn the_panel_is_one_size_whatever_it_says_and_shows_where_its_cursor_is() {
    let keep = look(&view("Emerald", DeleteRow::Keep, None), "keep");
    let delete = look(&view("Emerald", DeleteRow::Delete, None), "delete");
    assert_ne!(keep.rgba, delete.rgba, "the cursor does not show");
    for (i, kept) in KEPT.into_iter().enumerate() {
        let said = look(
            &view("Emerald", DeleteRow::Delete, Some(kept)),
            &format!("kept-{i}"),
        );
        assert_ne!(said.rgba, delete.rgba, "{kept:?} does not show");
    }
}

#[test]
fn a_name_too_long_for_the_panel_is_cut_short() {
    let name = "Ultima - Exodus Remastered (2020)(Fox Cunning)";
    let room = note_room();
    assert!(text_width(name) > room);
    let shown = fitted(name, room);
    assert!(
        shown.ends_with('…') && text_width(&shown) <= room,
        "{shown}"
    );
    let long = look(&view(name, DeleteRow::Keep, None), "long-name");
    let cut = look(&view(&shown, DeleteRow::Keep, None), "long-name-cut");
    assert_eq!(long.rgba, cut.rgba);
}
