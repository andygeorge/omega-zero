//! The RomM screen: what it asks of the save sync, and what it says.

use std::path::Path;

use omega_input::{Action, Btn};
use omega_store::Platform;
use omega_ui::kit::palette::palette;
use omega_ui::kit::pixel::text_width;
use omega_ui::{SettingsRow, UndoFace};
use omega_zero::app::{Phase, ASKED_MS};
use omega_zero::romm::saves::{Pairing, Saves};
use omega_zero::romm::{
    Issue, Keep, PairFail, Protocol, Pulled, RommConf, RommEvent, RommJob, Trouble, Unsynced,
};
use omega_zero::romm_screen::{Page, RommScreen, SHOWN};
use omega_zero::screens::romm::{code_room, qr_face, romm_face, RommView, WIDTH};

use crate::romm_app::{game, paired, Rig};

const URL: &str = "https://roms.example.com/pair/device?user_code=ABCD2345";

fn press(r: &mut Rig, btn: Btn) {
    r.a.apply(Action::GbaDown(btn));
    r.a.apply(Action::GbaUp(btn));
    r.run(16);
}

fn view(r: &Rig) -> RommView {
    r.a.romm_view().expect("the RomM screen is not open")
}

fn names(r: &Rig) -> Vec<String> {
    use omega_zero::list_view::RowLabel;
    let list = view(r).list;
    let name = |l: &RowLabel| match l {
        RowLabel::Setting(s) => s.to_string(),
        RowLabel::Name(s) => s.clone(),
    };
    list.rows.iter().map(|r| name(&r.label)).collect()
}

/// Every panel, drawn: its words fit, and with KIT_OUT set it is written there to look at.
fn look(r: &Rig, name: &str) -> UndoFace {
    let v = view(r);
    let well = WIDTH - 20;
    let room = match &v.code {
        Some((url, _)) => code_room(well, qr_face(url).unwrap().w),
        None => well,
    };
    for line in &v.list.status {
        assert!(text_width(line) <= room, "{name}: too long: {line}");
    }
    let face = romm_face(&v, palette(0));
    if let Some(dir) = std::env::var_os("KIT_OUT") {
        let file = std::fs::File::create(Path::new(&dir).join(format!("romm-{name}.png")));
        let mut png = png::Encoder::new(file.unwrap(), face.w, face.h);
        png.set_color(png::ColorType::Rgba);
        let mut png = png.write_header().unwrap();
        png.write_image_data(&face.rgba).unwrap();
    }
    face
}

/// Settings open on a card with the library, online, paired or not, and the RomM screen in it.
fn open(is_paired: bool) -> Rig {
    let d = crate::common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    if is_paired {
        paired(d.path());
    }
    std::fs::write(d.path().join("System/libgrout.so"), b"").unwrap();
    let mut r = Rig::boot(d, None);
    r.radio.joined(true);
    r.run(16);
    press(&mut r, Btn::Start);
    press(&mut r, Btn::X);
    assert!(matches!(r.a.phase(), Phase::Romm(_)));
    r.romm.take();
    r
}

fn conflict(stem: &str) -> Issue {
    Issue {
        name: stem.to_string(),
        game: Some(game(stem)),
        trouble: Trouble::Conflict("both".into()),
    }
}

#[test]
fn without_the_library_settings_has_no_way_in() {
    let d = crate::common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    let mut r = Rig::boot(d, None);
    press(&mut r, Btn::Start);
    assert!(r.a.bar_hints(r.a.phase()).is_empty());
    press(&mut r, Btn::X);
    assert!(matches!(r.a.phase(), Phase::Settings { .. }));
}

#[test]
fn b_goes_back_to_the_row_settings_was_on() {
    let d = crate::common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    std::fs::write(d.path().join("System/libgrout.so"), b"").unwrap();
    let mut r = Rig::boot(d, None);
    press(&mut r, Btn::Start);
    press(&mut r, Btn::Down);
    assert_eq!(r.a.bar_hints(r.a.phase()).len(), 1);
    press(&mut r, Btn::X);
    press(&mut r, Btn::B);
    assert_eq!(r.a.settings_row(), Some(SettingsRow::FastForwardSound));
}

#[test]
fn an_address_is_read_as_it_is_typed() {
    let read = |t: &str| RommConf::typed(t).map(|c| c.origin());
    for (typed, origin) in [
        ("roms.example.com", "https://roms.example.com"),
        (" roms.example.com/ ", "https://roms.example.com"),
        ("https://roms.example.com", "https://roms.example.com"),
        ("HTTP://10.0.0.5:8080", "http://10.0.0.5:8080"),
        ("nas:443", "https://nas:443"),
    ] {
        assert_eq!(read(typed).as_deref(), Some(origin), "{typed}");
    }
    for bad in [
        "",
        "ftp://x",
        "a b",
        "x:port",
        "x:0",
        "x:99999",
        "x/romm",
        "a\nserver=b",
    ] {
        assert_eq!(read(bad), None, "{bad:?}");
    }
    let conf = RommConf::typed("http://nas:81").unwrap();
    assert_eq!((conf.protocol, conf.port), (Protocol::Http, Some(81)));
}

#[test]
fn a_server_is_typed_kept_and_paired_with() {
    let mut r = open(false);
    look(&r, "unset");
    assert_eq!(names(&r), ["Server", "Pair"]);
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [], "there is no server to pair with");
    press(&mut r, Btn::Up);
    press(&mut r, Btn::A);
    assert!(r.a.typing().is_some());
    // one letter, and Start is Done
    press(&mut r, Btn::A);
    press(&mut r, Btn::Start);
    assert!(r.a.typing().is_none());
    let conf = RommConf::load(r.d.path());
    assert_eq!(conf.server.len(), 1);
    look(&r, "unpaired");

    r.a.set_romm_jobs(Box::new(r.romm.clone()));
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [RommJob::Pair(conf)]);
    look(&r, "asking");
    let (url, code) = (URL.to_string(), "ABCD2345".to_string());
    r.romm.say(RommEvent::PairShow { url, code });
    r.run(16);
    look(&r, "code");
    assert!(view(&r).code.is_some());
    let device_id = "d9".to_string();
    r.romm.say(RommEvent::Paired { device_id });
    r.run(32);
    assert!(view(&r).code.is_none());
    assert_eq!(names(&r).last().unwrap(), "Disconnect");
    let conf = RommConf::load(r.d.path());
    assert_eq!(conf.device_id.as_deref(), Some("d9"));
    assert_eq!(r.romm.take(), [RommJob::Start(conf), RommJob::Online(true)]);
}

#[test]
fn a_pairing_that_fails_can_be_tried_again_or_left() {
    let mut r = open(false);
    r.a.set_romm_jobs(Box::new(r.romm.clone()));
    press(&mut r, Btn::A);
    press(&mut r, Btn::A);
    press(&mut r, Btn::Start);
    press(&mut r, Btn::A);
    for why in [
        PairFail::Offline,
        PairFail::Failed,
        PairFail::TooOld,
        PairFail::Denied,
        PairFail::Expired,
    ] {
        r.romm.take();
        r.romm.say(RommEvent::PairFailed(why));
        r.run(16);
        look(&r, "failed");
        press(&mut r, Btn::A);
        assert!(matches!(r.romm.take()[..], [RommJob::Pair(_)]));
    }
    press(&mut r, Btn::B);
    assert_eq!(r.romm.take(), [RommJob::CancelPair]);
    let (url, code) = (URL.to_string(), "LATE".to_string());
    r.romm.say(RommEvent::PairShow { url, code });
    r.run(16);
    assert_eq!(
        *r.a.romm().pairing(),
        Pairing::Idle,
        "a late code came back"
    );
}

#[test]
fn every_game_is_synced_and_stopped_from_one_row() {
    let mut r = open(true);
    look(&r, "paired");
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [RommJob::SyncAll { migrate: true }]);
    r.romm.say(RommEvent::Progress { done: 3, total: 9 });
    r.run(16);
    look(&r, "syncing");
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [RommJob::StopAll]);
    r.romm.say(RommEvent::Progress { done: 9, total: 9 });
    r.run(16);
    assert_eq!(r.a.romm().progress(), None);
}

#[test]
fn disconnecting_takes_two_presses_in_a_row() {
    let mut r = open(true);
    press(&mut r, Btn::Up);
    press(&mut r, Btn::A);
    look(&r, "disconnect");
    press(&mut r, Btn::Up);
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), []);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [RommJob::Disconnect]);
}

#[test]
fn a_conflict_is_settled_from_the_list_with_two_presses() {
    let mut r = open(true);
    let all: Vec<Issue> = (0..9).map(|n| conflict(&format!("Game {n}"))).collect();
    r.romm.say(RommEvent::Issues(all));
    r.run(16);
    look(&r, "conflict-main");
    press(&mut r, Btn::Down);
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    look(&r, "conflicts");
    assert_eq!(names(&r).len(), SHOWN);
    press(&mut r, Btn::Up);
    assert_eq!(names(&r).last().unwrap(), "Game 8", "the list follows");
    press(&mut r, Btn::A);
    look(&r, "choose");
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    look(&r, "sure");
    // B takes the press back, and so does moving
    press(&mut r, Btn::B);
    press(&mut r, Btn::A);
    press(&mut r, Btn::Up);
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), []);
    press(&mut r, Btn::A);
    assert_eq!(
        r.romm.take(),
        [RommJob::Resolve(game("Game 8"), Keep::Romm)]
    );
    r.romm.say(RommEvent::Issues(Vec::new()));
    r.romm.say(RommEvent::Resolved {
        game: game("Game 8"),
        ok: true,
    });
    r.run(32);
    assert_eq!(names(&r)[0], "Server", "nothing is left to choose");
}

/// Emerald went in and both its saves turned out to have changed.
fn asked() -> Rig {
    let mut r = Rig::shelf();
    r.radio.joined(true);
    r.run(16);
    r.romm.take();
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 1, Pulled::Conflict("both".into()));
    r.run(32);
    let Phase::Romm(RommScreen {
        page: Page::Choose(c),
        ..
    }) = r.a.phase()
    else {
        panic!("not asked: {:?}", r.a.phase());
    };
    assert_eq!(c.game, game("Emerald"));
    look(&r, "choose-to-play");
    r.run(ASKED_MS);
    assert_eq!(
        r.romm.take(),
        [RommJob::Pull(game("Emerald"), 1), RommJob::Free]
    );
    r
}

/// Chooses RomM's save on the page `asked` opens.
fn keep_romms(r: &mut Rig) {
    press(r, Btn::Up);
    press(r, Btn::A);
    press(r, Btn::A);
}

#[test]
fn a_choice_that_fails_is_asked_again_and_never_opens_the_other_save() {
    for pulled in [
        Pulled::Not(Unsynced::Offline),
        Pulled::Not(Unsynced::Skipped),
    ] {
        let mut r = asked();
        keep_romms(&mut r);
        r.romm.take();
        r.romm.say(RommEvent::Resolved {
            game: game("Emerald"),
            ok: false,
        });
        r.romm.ready("Emerald", 2, pulled);
        r.run(32);
        assert!(matches!(r.a.phase(), Phase::Romm(_)), "{:?}", r.a.phase());
        assert!(view(&r).list.status[1].contains("did not go through"));
        look(&r, "choose-failed");
        assert_eq!(r.romm.take(), [RommJob::Free]);
        // and it can still be played as it is
        r.run(ASKED_MS);
        press(&mut r, Btn::A);
        assert_eq!(r.romm.take(), [RommJob::Pull(game("Emerald"), 3)]);
        r.romm.ready("Emerald", 3, Pulled::Not(Unsynced::Offline));
        r.run(16);
        assert!(matches!(r.a.phase(), Phase::Inserting { .. }));
    }
}

#[test]
fn a_choice_from_the_list_that_fails_is_said() {
    let mut r = open(true);
    r.romm.say(RommEvent::Issues(vec![conflict("Emerald")]));
    r.run(16);
    press(&mut r, Btn::Down);
    press(&mut r, Btn::Down);
    for _ in 0..4 {
        press(&mut r, Btn::A);
    }
    let job = RommJob::Resolve(game("Emerald"), Keep::Card);
    assert_eq!(r.romm.take(), [job]);
    assert!(view(&r).list.status[0].starts_with("Settling"));
    look(&r, "settling");
    r.romm.say(RommEvent::Resolved {
        game: game("Emerald"),
        ok: false,
    });
    r.run(16);
    assert!(view(&r).list.status[0].contains("did not go through"));
    look(&r, "conflicts-failed");
}

#[test]
fn hurried_presses_choose_no_save() {
    let mut r = Rig::shelf();
    r.radio.joined(true);
    r.run(16);
    r.a.apply(Action::Insert);
    r.romm.take();
    r.romm.ready("Emerald", 1, Pulled::Conflict("both".into()));
    r.run(16);
    press(&mut r, Btn::A);
    press(&mut r, Btn::A);
    assert!(matches!(r.a.phase(), Phase::Romm(_)));
    assert_eq!(r.romm.take(), [RommJob::Free]);
    // one more, once it can be read, plays and settles nothing
    r.run(ASKED_MS);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [RommJob::Pull(game("Emerald"), 2)]);
}

#[test]
fn a_lid_or_an_empty_battery_while_asked_chooses_nothing() {
    let mut r = asked();
    press(&mut r, Btn::Up);
    press(&mut r, Btn::A);
    r.a.apply(Action::LidClose);
    r.run(500);
    r.a.apply(Action::LidOpen);
    r.run(500);
    assert_eq!(r.romm.take(), []);
    assert!(matches!(r.a.phase(), Phase::Shelf));

    let mut r = asked();
    r.a.on_battery(omega_power::Battery {
        percent: 1,
        charge: omega_power::Charge::Discharging,
    });
    assert!(r.a.powering_off());
    assert_eq!(r.romm.take(), []);
}

#[test]
fn deciding_later_does_not_outlast_an_eject() {
    let mut r = asked();
    press(&mut r, Btn::A);
    r.a.apply(Action::Eject);
    // not a frame more than it takes
    for _ in 0..200 {
        if matches!(r.a.phase(), Phase::Shelf) {
            break;
        }
        r.run(16);
    }
    assert!(matches!(r.a.phase(), Phase::Shelf));
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 3, Pulled::Conflict("both".into()));
    r.run(32);
    assert!(matches!(r.a.phase(), Phase::Romm(_)));
}

#[test]
fn a_server_typed_but_not_paired_with_is_there_after_a_boot() {
    let d = crate::common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    RommConf::typed("nas:81").unwrap().save(d.path()).unwrap();
    let r = Rig::boot(d, None);
    assert_eq!(r.a.romm().conf().origin(), "https://nas:81");
    assert!(!r.a.romm().paired());
}

#[test]
fn a_server_typed_again_keeps_what_only_the_card_says_of_it() {
    let own = |server: &str| RommConf {
        self_signed: true,
        ..RommConf::typed(server).unwrap()
    };
    let mut saves = Saves::unpaired(own("nas:81"));
    saves.set_server(RommConf::typed("NAS:81").unwrap());
    assert!(saves.conf().self_signed);
    saves.set_server(RommConf::typed("other").unwrap());
    assert!(!saves.conf().self_signed, "another server is trusted too");
}

#[test]
fn a_paired_console_keeps_its_server_until_disconnected() {
    let mut r = open(true);
    press(&mut r, Btn::A);
    assert!(r.a.typing().is_none());
    // Disconnect, then pair anew: the worker is told of the network again
    r.romm.say(RommEvent::Unpaired);
    r.run(16);
    assert!(!RommConf::load(r.d.path()).paired());
    r.romm.take();
    press(&mut r, Btn::Down);
    press(&mut r, Btn::A);
    let device_id = "d2".to_string();
    r.romm.say(RommEvent::Paired { device_id });
    r.run(32);
    let jobs = r.romm.take();
    assert!(
        matches!(
            jobs[..],
            [RommJob::Pair(_), RommJob::Start(_), RommJob::Online(true)]
        ),
        "{jobs:?}"
    );
}

#[test]
fn menu_gives_a_pairing_up() {
    let mut r = open(false);
    r.a.set_romm_jobs(Box::new(r.romm.clone()));
    press(&mut r, Btn::A);
    press(&mut r, Btn::A);
    press(&mut r, Btn::Start);
    press(&mut r, Btn::A);
    r.romm.take();
    r.a.apply(Action::QuickMenu);
    r.run(16);
    assert_eq!(r.romm.take(), [RommJob::CancelPair]);
    assert!(matches!(r.a.phase(), Phase::Settings { .. }));
}

#[test]
fn a_sync_of_every_game_says_so_when_romm_is_down() {
    let mut r = open(true);
    r.romm.say(RommEvent::Progress { done: 3, total: 9 });
    r.romm.say(RommEvent::Server(false));
    r.run(16);
    assert!(view(&r).list.status[0].contains("not answering"));
    look(&r, "syncing-down");
}

#[test]
fn the_only_game_of_a_paired_console_comes_out() {
    let d = crate::common::tmp_root_with_carts(&["Emerald"]);
    paired(d.path());
    let mut r = Rig::boot(d, None);
    r.run(16);
    assert!(matches!(r.a.phase(), Phase::Inserting { .. }));
    r.a.apply(Action::Eject);
    r.run(2_000);
    assert!(matches!(r.a.phase(), Phase::Shelf));
}

#[test]
fn the_first_game_ever_and_one_of_another_system_find_their_shelves() {
    let d = crate::common::tmp_root_with_carts(&[]);
    paired(d.path());
    let mut r = Rig::boot(d, None);
    r.run(16);
    for (platform, file, tex) in [
        (Platform::Gbc, "Crystal.gbc", 5),
        (Platform::Gba, "Dawn.gba", 6),
    ] {
        let dir = r.d.path().join("Games").join(platform.dir_name());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), [0; 0x200]).unwrap();
        let stem = file.split('.').next().unwrap().to_string();
        r.romm.say(RommEvent::Installed { platform, stem });
        r.run(16);
        let new = r.a.take_new_carts();
        assert_eq!(new.len(), 1, "{file}");
        for cart in new {
            r.a.add_cart(cart, omega_ui::TexId::from_raw(tex));
        }
        assert_eq!(r.a.selected_stem(), Some("Crystal"));
    }
    let face = r.a.face_of(Platform::Gba, "Dawn");
    assert_eq!(face, Some(omega_ui::TexId::from_raw(6)));
}

#[test]
fn a_game_with_two_saves_asks_first_and_opens_once_told() {
    let mut r = asked();
    keep_romms(&mut r);
    assert_eq!(
        r.romm.take(),
        [
            RommJob::Resolve(game("Emerald"), Keep::Romm),
            RommJob::Pull(game("Emerald"), 2)
        ]
    );
    assert!(matches!(r.a.phase(), Phase::Inserting { .. }));
    assert!(r.a.romm().waiting());
}

#[test]
fn deciding_later_opens_with_the_cards_save_and_asks_again_next_time() {
    let mut r = asked();
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), [RommJob::Pull(game("Emerald"), 2)]);
    r.romm.ready("Emerald", 2, Pulled::Conflict("both".into()));
    r.run(16);
    assert!(matches!(r.a.phase(), Phase::Inserting { .. }));
    assert!(!r.a.romm().waiting());
    r.a.apply(Action::Eject);
    r.run(2_000);
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 3, Pulled::Conflict("both".into()));
    r.run(32);
    assert!(matches!(r.a.phase(), Phase::Romm(_)));
}

#[test]
fn a_game_given_up_before_its_answer_is_asked_about_the_next_time() {
    let mut r = asked();
    press(&mut r, Btn::A);
    r.a.apply(Action::Eject);
    r.run(2_000);
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 3, Pulled::Conflict("both".into()));
    r.run(32);
    assert!(matches!(r.a.phase(), Phase::Romm(_)));
}

#[test]
fn b_leaves_a_game_with_two_saves_on_the_shelf() {
    let mut r = asked();
    press(&mut r, Btn::B);
    assert!(matches!(r.a.phase(), Phase::Shelf));
    assert_eq!(r.romm.take(), []);
}

#[test]
fn no_save_is_chosen_without_a_network() {
    let mut r = asked();
    r.radio.joined(false);
    r.run(16);
    r.romm.take();
    press(&mut r, Btn::Down);
    look(&r, "choose-offline");
    press(&mut r, Btn::A);
    press(&mut r, Btn::A);
    assert_eq!(r.romm.take(), []);
    assert!(matches!(r.a.phase(), Phase::Romm(_)));
}

#[test]
fn a_game_sent_from_romm_takes_its_place_and_the_shelf_stays_put() {
    let mut r = Rig::shelf();
    r.a.set_faces(vec![
        omega_ui::TexId::from_raw(1),
        omega_ui::TexId::from_raw(2),
    ]);
    let other = crate::common::tmp_root_with_carts(&["Dawn"]);
    std::fs::copy(
        other.path().join("Games/GBA/Dawn.gba"),
        r.d.path().join("Games/GBA/Dawn.gba"),
    )
    .unwrap();
    for _ in 0..2 {
        r.romm.say(RommEvent::Installed {
            platform: Platform::Gba,
            stem: "Dawn".into(),
        });
        r.run(16);
    }
    let new = r.a.take_new_carts();
    assert_eq!(new.len(), 1);
    for cart in new {
        r.a.add_cart(cart, omega_ui::TexId::from_raw(3));
    }
    let stems: Vec<_> = r.a.carts().map(|c| c.stem.clone()).collect();
    assert_eq!(stems, ["Dawn", "Emerald", "Fusion"]);
    assert_eq!(r.a.selected_stem(), Some("Emerald"));
    for (stem, tex) in [("Dawn", 3), ("Emerald", 1), ("Fusion", 2)] {
        let face = r.a.face_of(Platform::Gba, stem);
        assert_eq!(face, Some(omega_ui::TexId::from_raw(tex)), "{stem}");
    }
}

#[test]
fn a_game_that_comes_while_one_is_played_waits_for_the_shelf() {
    let mut r = Rig::playing();
    std::fs::write(r.d.path().join("Games/GBA/Dawn.gba"), [0; 0x100]).unwrap();
    r.romm.say(RommEvent::Installed {
        platform: Platform::Gba,
        stem: "Dawn".into(),
    });
    r.run(100);
    assert!(r.a.take_new_carts().is_empty());
    r.a.apply(Action::Eject);
    r.run(2_000);
    assert_eq!(r.a.take_new_carts().len(), 1);
}

#[test]
fn a_phone_reads_the_code() {
    let face = qr_face(URL).unwrap();
    let (w, h) = (face.w as usize, face.h as usize);
    let grey = |x: usize, y: usize| face.rgba[(y * w + x) * 4];
    let mut seen = rqrr::PreparedImage::prepare_from_greyscale(w, h, grey);
    let grids = seen.detect_grids();
    assert_eq!(grids.len(), 1);
    assert_eq!(grids[0].decode().unwrap().1, URL);
    assert_eq!(face.w, face.h);
    let at = |x: u32, y: u32| face.rgba[((y * face.w + x) * 4) as usize];
    assert_eq!(at(0, 0), 255, "no quiet zone");
    assert_eq!(at(8, 8), 0, "no finder where a phone looks for one");
}

#[test]
fn every_word_of_the_screen_fits() {
    let mut r = open(true);
    for trouble in [
        Trouble::NotInRomm,
        Trouble::OldSave,
        Trouble::NotPulled,
        Trouble::SyncFailed,
        Trouble::InstallFailed,
        Trouble::InstallsOff,
        Trouble::NoPermission,
        Trouble::RefreshFailed,
    ] {
        let issue = Issue {
            name: String::new(),
            game: None,
            trouble,
        };
        r.romm.say(RommEvent::Issues(vec![issue]));
        r.run(16);
        look(&r, "trouble");
    }
    r.romm.say(RommEvent::Server(false));
    r.run(16);
    look(&r, "down");
    r.radio.joined(false);
    r.run(16);
    look(&r, "offline");
    r.romm.say(RommEvent::NoLibrary);
    r.run(16);
    look(&r, "nolib");
}
