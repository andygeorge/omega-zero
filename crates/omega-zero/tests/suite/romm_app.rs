//! When the app has a game wait for its save, and what it tells the save sync.

use crate::common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{tmp_root_with_carts, StubSnapshot};
use omega_input::{Action, Btn, RawEvent};
use omega_store::{read_app_state, write_app_state, AppState, Core, Platform, StateRing};
use omega_zero::app::{App, Phase};
use omega_zero::persist::Snapshot;
use omega_zero::romm::saves::{PULL_GIVE_UP_MS, PULL_WAIT_DOWN_MS, PULL_WAIT_MS};
use omega_zero::romm::{pull, Game, Pulled, RommConf, RommEvent, RommJob, RommJobs, Unsynced};
use omega_zero::session::Session;
use omega_zero::wifi::{Status, WifiJob, WifiJobs, WifiNews};
use omega_zero::wifi_screen::Watch;
use tempfile::TempDir;

#[derive(Default)]
struct Desk {
    asked: Vec<RommJob>,
    news: Vec<RommEvent>,
    /// The save each `Push` found on the card as it was asked for.
    root: std::path::PathBuf,
    sent: Vec<Option<Vec<u8>>>,
}

/// A worker that answers only what the test says, and remembers what it was asked.
#[derive(Clone, Default)]
pub struct Romm(Arc<Mutex<Desk>>);

impl RommJobs for Romm {
    fn ask(&mut self, job: RommJob) {
        let mut desk = self.0.lock().unwrap();
        if let RommJob::Push(game) = &job {
            let found = std::fs::read(sav(&desk.root, game.stem())).ok();
            desk.sent.push(found);
        }
        desk.asked.push(job);
    }

    fn news(&mut self) -> Vec<RommEvent> {
        std::mem::take(&mut self.0.lock().unwrap().news)
    }
}

impl Romm {
    pub fn take(&self) -> Vec<RommJob> {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }

    pub fn say(&self, event: RommEvent) {
        self.0.lock().unwrap().news.push(event);
    }

    pub fn ready(&self, stem: &str, ticket: u64, pulled: Pulled) {
        self.say(RommEvent::Ready {
            game: game(stem),
            ticket,
            pulled,
        });
    }
}

#[derive(Clone, Default)]
pub struct Radio(Arc<Mutex<Vec<WifiNews>>>);

impl WifiJobs for Radio {
    fn present(&self) -> bool {
        true
    }

    fn ask(&mut self, _: WifiJob) {}

    fn news(&mut self) -> Vec<WifiNews> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl Radio {
    pub fn joined(&self, up: bool) {
        let state = if up { "COMPLETED" } else { "SCANNING" };
        self.0.lock().unwrap().push(WifiNews::Status(Status {
            enabled: true,
            state: state.into(),
            ..Status::default()
        }));
    }
}

pub fn game(stem: &str) -> Game {
    Game::new(Platform::Gba, Path::new(&format!("{stem}.gba"))).unwrap()
}

pub fn paired(root: &Path) {
    let conf = RommConf {
        server: "romm.test".into(),
        device_id: Some("d1".into()),
        ..RommConf::default()
    };
    conf.save(root).unwrap();
}

fn sav(root: &Path, stem: &str) -> std::path::PathBuf {
    root.join(format!("Saves/GBA/{stem}.sav"))
}

fn write_sav(root: &Path, stem: &str, bytes: &[u8]) {
    let path = sav(root, stem);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

pub struct Rig {
    pub d: TempDir,
    pub a: App,
    pub romm: Romm,
    pub radio: Radio,
}

impl Rig {
    pub fn boot(d: TempDir, cart: Option<&str>) -> Rig {
        let state = AppState {
            cart: cart.map(str::to_string),
            clock_set: true,
            wifi: true,
            ..Default::default()
        };
        write_app_state(d.path(), &state).unwrap();
        let (romm, radio) = (Romm::default(), Radio::default());
        romm.0.lock().unwrap().root = d.path().to_path_buf();
        let jobs = romm.clone();
        let mut a = App::boot_with_romm(d.path(), move |_| Box::new(jobs));
        a.set_wifi_jobs(Box::new(radio.clone()));
        Rig { d, a, romm, radio }
    }

    /// Paired, on the shelf, with two games.
    pub fn shelf() -> Rig {
        let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
        paired(d.path());
        let mut r = Rig::boot(d, None);
        r.run(16);
        r.romm.take();
        r
    }

    pub fn run(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(16) {
            self.a.update(0.016);
        }
    }

    /// The core of the game going in has opened.
    fn core_up(&mut self, snapshot: StubSnapshot) {
        self.a.set_snapshot(Box::new(snapshot));
        self.a.on_core_ready();
        self.run(1_500);
        assert!(matches!(self.a.phase(), Phase::Playing { .. }));
    }

    /// Emerald is open, its save asked for with ticket 1.
    pub fn playing() -> Rig {
        let mut r = Rig::shelf();
        r.a.apply(Action::Insert);
        r.romm.ready("Emerald", 1, Pulled::Same);
        r.run(16);
        r.core_up(snapshot(b"emerald"));
        r.romm.take();
        r
    }
}

fn snapshot(sav: &[u8]) -> StubSnapshot {
    StubSnapshot {
        state: vec![9; 64],
        sav: Some(sav.to_vec()),
        thumb: Some(b"png".to_vec()),
        loaded: common::Loaded::default(),
    }
}

#[test]
fn a_console_that_is_not_paired_asks_for_no_worker_and_waits_for_nothing() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    common::clocked(d.path());
    let mut a = App::boot_with_romm(d.path(), |_| panic!("a worker for no server"));
    a.apply(Action::Insert);
    assert!(!a.romm().waiting());
}

#[test]
fn a_game_waits_for_its_save_and_goes_on_when_it_has_come() {
    let mut r = Rig::shelf();
    r.a.apply(Action::Insert);
    assert_eq!(r.romm.take(), [RommJob::Pull(game("Emerald"), 1)]);
    r.run(1_000);
    assert!(r.a.romm().waiting());
    r.romm.ready("Emerald", 1, Pulled::Same);
    r.run(16);
    assert!(!r.a.romm().waiting());
}

#[test]
fn a_wait_grown_long_is_skipped_once_and_still_ends_only_with_an_answer() {
    let mut r = Rig::shelf();
    r.a.apply(Action::Insert);
    r.romm.take();
    r.run(PULL_WAIT_MS - 200);
    assert_eq!(r.romm.take(), []);
    r.run(5_000);
    assert_eq!(r.romm.take(), [RommJob::Skip]);
    assert!(r.a.romm().waiting(), "the save may still be written");
    r.romm.ready("Emerald", 1, Pulled::Not(Unsynced::Skipped));
    r.run(16);
    assert!(!r.a.romm().waiting());
}

#[test]
fn a_server_known_to_be_down_is_waited_for_less() {
    let mut r = Rig::shelf();
    r.romm.say(RommEvent::Server(false));
    r.run(16);
    r.a.apply(Action::Insert);
    r.romm.take();
    r.run(PULL_WAIT_DOWN_MS + 100);
    assert_eq!(r.romm.take(), [RommJob::Skip]);
}

#[test]
fn a_game_never_answered_for_goes_back_to_the_shelf() {
    let mut r = Rig::shelf();
    r.a.apply(Action::Insert);
    r.run(PULL_GIVE_UP_MS + 100);
    assert!(matches!(r.a.phase(), Phase::Ejecting { .. }));
    r.run(2_000);
    assert!(matches!(r.a.phase(), Phase::Shelf));
    assert_eq!(r.romm.take().last(), Some(&RommJob::Free));
}

#[test]
fn an_answer_to_an_earlier_asking_is_not_taken() {
    let mut r = Rig::shelf();
    r.a.apply(Action::Insert);
    r.a.apply(Action::Eject);
    r.run(2_000);
    r.a.apply(Action::Insert);
    assert_eq!(
        r.romm.take(),
        [
            RommJob::Pull(game("Emerald"), 1),
            RommJob::Free,
            RommJob::Pull(game("Emerald"), 2)
        ]
    );
    r.romm.ready("Emerald", 1, Pulled::Same);
    r.run(16);
    assert!(r.a.romm().waiting(), "ticket 1 was given up");
    r.romm.ready("Emerald", 2, Pulled::Same);
    r.run(16);
    assert!(!r.a.romm().waiting());
}

#[test]
fn a_game_taken_out_while_it_waits_is_not_given_the_last_games_save() {
    let mut r = Rig::playing();
    r.a.apply(Action::Eject);
    r.run(2_000);
    write_sav(r.d.path(), "Fusion", b"fusion");
    r.a.apply(Action::ShelfRight);
    r.run(500);
    r.romm.take();
    r.a.apply(Action::Insert);
    assert_eq!(r.romm.take(), [RommJob::Pull(game("Fusion"), 2)]);
    r.a.apply(Action::Eject);
    r.run(2_000);
    assert_eq!(std::fs::read(sav(r.d.path(), "Fusion")).unwrap(), b"fusion");
    assert_eq!(r.romm.take(), [RommJob::Free], "nothing of it to send");
}

#[test]
fn a_game_taken_out_after_its_wait_but_before_its_core_keeps_its_save() {
    let mut r = Rig::playing();
    r.a.apply(Action::Eject);
    r.run(2_000);
    write_sav(r.d.path(), "Fusion", b"fusion");
    r.a.apply(Action::ShelfRight);
    r.run(500);
    r.a.apply(Action::Insert);
    r.romm.ready("Fusion", 2, Pulled::Same);
    r.run(16);
    r.a.apply(Action::Eject);
    assert_eq!(std::fs::read(sav(r.d.path(), "Fusion")).unwrap(), b"fusion");
}

#[test]
fn an_eject_writes_the_save_then_sends_it_then_frees_the_slot() {
    let mut r = Rig::playing();
    r.a.apply(Action::Eject);
    assert_eq!(r.romm.take(), [RommJob::Push(game("Emerald"))]);
    assert_eq!(
        std::fs::read(sav(r.d.path(), "Emerald")).unwrap(),
        b"emerald"
    );
    r.run(2_000);
    assert_eq!(r.romm.take(), [RommJob::Free]);
}

#[test]
fn a_doze_sends_the_save_and_keeps_the_slot() {
    let mut r = Rig::playing();
    r.a.apply(Action::LidClose);
    r.run(500);
    assert_eq!(r.romm.take(), [RommJob::Push(game("Emerald"))]);
    r.a.apply(Action::LidOpen);
    r.run(500);
    assert_eq!(r.romm.take(), []);
}

#[test]
fn a_doze_while_a_game_waits_gives_it_up() {
    let mut r = Rig::shelf();
    r.a.apply(Action::Insert);
    r.romm.take();
    r.a.apply(Action::LidClose);
    r.run(16);
    assert_eq!(r.romm.take(), [RommJob::Free]);
    assert!(!r.a.romm().waiting());
}

#[test]
fn an_empty_battery_notes_the_save_to_send() {
    let mut r = Rig::playing();
    r.a.on_battery(omega_power::Battery {
        percent: 1,
        charge: omega_power::Charge::Discharging,
    });
    assert!(r.a.powering_off());
    assert_eq!(r.romm.take(), [RommJob::Push(game("Emerald"))]);
}

#[test]
fn a_boot_into_a_game_sends_its_last_save_and_holds_it_before_the_start() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    paired(d.path());
    let mut r = Rig::boot(d, Some("Emerald"));
    let conf = RommConf::load(r.d.path());
    assert_eq!(
        r.romm.take(),
        [
            RommJob::Push(game("Emerald")),
            RommJob::Hold(game("Emerald")),
            RommJob::Start(conf)
        ]
    );
    assert!(!r.a.romm().waiting(), "there is no network yet to ask over");
    r.run(16);
    r.core_up(snapshot(b"emerald"));
    assert_eq!(r.romm.take(), []);
}

#[test]
fn the_worker_hears_of_the_network_when_it_changes() {
    let mut r = Rig::shelf();
    r.radio.joined(true);
    r.run(100);
    assert_eq!(r.romm.take(), [RommJob::Online(true)]);
    r.radio.joined(false);
    r.run(100);
    assert_eq!(r.romm.take(), [RommJob::Online(false)]);
}

#[test]
fn a_link_takes_the_network_away_and_gives_it_back() {
    let mut r = Rig::playing();
    r.radio.joined(true);
    r.run(16);
    assert_eq!(r.romm.take(), [RommJob::Online(true)]);
    assert_eq!(
        r.a.wifi_watch(),
        Watch::Glance,
        "a save waits on the network"
    );
    r.a.begin_link(0);
    assert_eq!(r.a.wifi_watch(), Watch::Idle, "the radio is the link's");
    r.run(16);
    assert_eq!(r.romm.take(), [RommJob::Online(false)]);
    r.a.end_link();
    r.run(16);
    assert_eq!(r.romm.take(), [RommJob::Online(true)]);
}

#[test]
fn a_server_that_forgets_the_console_is_not_asked_again() {
    let mut r = Rig::shelf();
    r.radio.joined(true);
    r.run(16);
    r.romm.take();
    r.romm.say(RommEvent::Unpaired);
    r.run(16);
    assert!(!RommConf::load(r.d.path()).paired());
    assert_eq!(r.romm.take(), [RommJob::Online(false)]);
    r.a.apply(Action::Insert);
    r.run(100);
    assert_eq!(
        r.romm.take(),
        [RommJob::Pull(game("Emerald"), 1)],
        "a call from before may still be writing"
    );
    assert!(r.a.romm().waiting());
    r.romm.ready("Emerald", 1, Pulled::Not(Unsynced::Unpaired));
    r.run(16);
    assert!(!r.a.romm().waiting());
}

#[test]
fn a_new_pairing_is_kept_and_started() {
    let mut r = Rig::shelf();
    r.romm.say(RommEvent::Paired {
        device_id: "d2".into(),
    });
    r.run(16);
    let conf = RommConf::load(r.d.path());
    assert_eq!(conf.device_id.as_deref(), Some("d2"));
    assert_eq!(r.romm.take(), [RommJob::Start(conf)]);
}

#[test]
fn a_state_that_could_not_be_moved_is_not_opened_from() {
    let mut r = Rig::shelf();
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 1, Pulled::New { settled: false });
    r.run(16);
    assert!(r.a.resume_outdated());
    r.a.apply(Action::Eject);
    r.run(2_000);
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 2, Pulled::Same);
    r.run(16);
    assert!(!r.a.resume_outdated(), "said of the first asking only");
}

#[test]
fn a_console_switched_off_during_a_pull_does_not_resume_the_old_state() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    paired(d.path());
    write_sav(d.path(), "Emerald", b"old");
    let ring = StateRing::new(d.path(), Platform::Gba, Core::default(), "Emerald");
    ring.write_resume(&[1; 64]).unwrap();
    pull::begin(d.path(), &game("Emerald")).unwrap();
    write_sav(d.path(), "Emerald", b"from romm");
    let mut r = Rig::boot(d, Some("Emerald"));
    assert!(!r.a.resume_outdated(), "it was moved out of the way");
    assert_eq!(ring.read_resume().unwrap(), None);
}

#[test]
fn no_core_opens_while_a_save_may_come() {
    let d = common::tmp_root_with_real_carts(&["Emerald", "Fusion"]);
    common::clocked(d.path());
    let romm = Romm::default();
    let mut s = Session::boot(d.path().to_path_buf());
    // only now, so that the boot starts no worker of its own
    paired(d.path());
    s.app_mut().set_romm_jobs(Box::new(romm.clone()));
    let mut now = 0;
    let mut step = |s: &mut Session, events: &[RawEvent]| {
        now += 16;
        s.feed(events.iter().copied(), now);
        s.update(0.016);
    };
    step(&mut s, &[RawEvent::Down(Btn::A)]);
    step(&mut s, &[RawEvent::Up(Btn::A)]);
    for _ in 0..120 {
        step(&mut s, &[]);
        assert!(!s.has_core());
    }
    assert!(matches!(s.app().phase(), Phase::Inserting { .. }));
    romm.ready("Emerald", 1, Pulled::Same);
    step(&mut s, &[]);
    assert!(s.has_core());
}

#[test]
fn no_core_opens_while_the_player_is_asked_which_save_to_keep() {
    let d = common::tmp_root_with_real_carts(&["Emerald", "Fusion"]);
    common::clocked(d.path());
    let romm = Romm::default();
    let mut s = Session::boot(d.path().to_path_buf());
    paired(d.path());
    s.app_mut().set_romm_jobs(Box::new(romm.clone()));
    let mut now = 0;
    let mut step = |s: &mut Session, events: &[RawEvent]| {
        now += 16;
        s.feed(events.iter().copied(), now);
        s.update(0.016);
    };
    step(&mut s, &[RawEvent::Down(Btn::A)]);
    step(&mut s, &[RawEvent::Up(Btn::A)]);
    step(&mut s, &[]);
    romm.ready("Emerald", 1, Pulled::Conflict("both".into()));
    for _ in 0..120 {
        step(&mut s, &[]);
        assert!(!s.has_core());
    }
    assert!(matches!(s.app().phase(), Phase::Romm(_)));
    step(&mut s, &[RawEvent::Down(Btn::A)]);
    step(&mut s, &[RawEvent::Up(Btn::A)]);
    for _ in 0..120 {
        step(&mut s, &[]);
        assert!(!s.has_core(), "opened before the answer");
    }
    romm.ready("Emerald", 2, Pulled::Conflict("both".into()));
    step(&mut s, &[]);
    assert!(s.has_core());
}

#[test]
fn a_game_left_in_the_slot_is_out_of_it_once_ejected() {
    let r = {
        let mut r = Rig::playing();
        r.a.apply(Action::Eject);
        r
    };
    assert_eq!(read_app_state(r.d.path()).cart, None);
}

#[test]
fn a_restart_and_a_power_off_from_the_menu_note_the_save_to_send() {
    for down in 0..2 {
        let mut r = Rig::playing();
        r.a.apply(Action::PowerPress);
        r.a.apply(Action::PowerHold);
        let first = r.a.power_menu().unwrap();
        if first != down {
            r.a.apply(Action::GbaDown(Btn::Down));
        }
        r.a.apply(Action::GbaDown(Btn::A));
        assert!(r.a.shutting_down());
        assert_eq!(r.a.restarting(), down == 0);
        assert_eq!(r.romm.take(), [RommJob::Push(game("Emerald"))]);
    }
}

#[test]
fn a_game_lost_to_a_link_that_would_not_load_still_sends_its_save() {
    let _link = common::link_port_lock();
    let mut r = Rig::playing();
    r.a.apply(Action::GameMenu);
    r.a.apply(Action::GbaDown(Btn::A));
    for _ in 0..2 {
        r.a.take_link_reload().expect("no reload asked for");
        r.a.link_reload_failed();
    }
    assert!(matches!(r.a.phase(), Phase::Ejecting { .. }));
    assert_eq!(r.romm.take(), [RommJob::Push(game("Emerald"))]);
}

/// Whether Emerald's core was given its resume state, one no core can read and so turns down.
fn resumed_after(pulled: Pulled) -> bool {
    let d = common::tmp_root_with_real_carts(&["Emerald", "Fusion"]);
    common::clocked(d.path());
    let ring = StateRing::new(d.path(), Platform::Gba, Core::Mgba, "Emerald");
    ring.write_resume(b"not a state").unwrap();
    let romm = Romm::default();
    let mut s = Session::boot(d.path().to_path_buf());
    // only now, so that the boot starts no worker of its own
    paired(d.path());
    s.app_mut().set_romm_jobs(Box::new(romm.clone()));
    s.app_mut().apply(Action::Insert);
    romm.ready("Emerald", 1, pulled);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut now = 0;
    while !matches!(s.app().phase(), Phase::Playing { .. }) {
        assert!(std::time::Instant::now() < end, "Emerald never opened");
        now += 16;
        s.feed([], now);
        s.update(0.016);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    !s.emu().expect("a core").snapshot().resume_trusted()
}

#[test]
fn a_core_is_not_given_a_state_older_than_its_save() {
    let _core = common::core_lock();
    assert!(resumed_after(Pulled::Same), "it was not given its state");
    assert!(!resumed_after(Pulled::New { settled: false }));
}

#[test]
fn a_save_is_on_the_card_before_it_is_sent() {
    let mut r = Rig::playing();
    r.a.apply(Action::LidClose);
    r.a.apply(Action::LidOpen);
    r.a.set_snapshot(Box::new(snapshot(b"later")));
    r.a.apply(Action::Eject);
    let sent = r.romm.0.lock().unwrap().sent.clone();
    assert_eq!(sent, [Some(b"emerald".to_vec()), Some(b"later".to_vec())]);
}

#[test]
fn the_slot_is_not_free_in_the_switcher_or_while_a_cart_comes_out() {
    let mut r = Rig::playing();
    r.a.apply(Action::SaveState);
    r.a.apply(Action::Polaroids);
    assert!(matches!(r.a.phase(), Phase::Polaroids { .. }));
    r.run(200);
    assert_eq!(r.romm.take(), []);
    r.a.apply(Action::Polaroids);
    r.a.apply(Action::Eject);
    r.romm.take();
    r.run(100);
    assert!(matches!(r.a.phase(), Phase::Ejecting { .. }));
    assert_eq!(r.romm.take(), []);
}

#[test]
fn a_state_the_app_cannot_move_itself_is_not_opened_from() {
    use std::os::unix::fs::PermissionsExt;
    let mut r = Rig::shelf();
    let root = r.d.path().to_path_buf();
    write_sav(&root, "Emerald", b"old");
    StateRing::new(&root, Platform::Gba, Core::Mgba, "Emerald")
        .write_resume(b"state")
        .unwrap();
    pull::begin(&root, &game("Emerald")).unwrap();
    write_sav(&root, "Emerald", b"from romm");
    let dir = root.join("States/GBA/mgba/Emerald");
    let set = |mode| std::fs::set_permissions(&dir, PermissionsExt::from_mode(mode)).unwrap();
    set(0o500);
    let as_root = std::fs::write(dir.join("probe"), b"").is_ok();
    r.a.apply(Action::Insert);
    r.romm.ready("Emerald", 1, Pulled::Same);
    r.run(16);
    let outdated = r.a.resume_outdated();
    set(0o700);
    assert!(outdated || as_root);
}

#[test]
fn a_save_that_comes_as_the_console_goes_off_opens_no_core() {
    let d = common::tmp_root_with_real_carts(&["Emerald", "Fusion"]);
    common::clocked(d.path());
    let romm = Romm::default();
    let mut s = Session::boot(d.path().to_path_buf());
    paired(d.path());
    s.app_mut().set_romm_jobs(Box::new(romm.clone()));
    s.app_mut().apply(Action::Insert);
    s.update(0.016);
    s.app_mut().on_battery(omega_power::Battery {
        percent: 1,
        charge: omega_power::Charge::Discharging,
    });
    assert!(s.app().powering_off());
    romm.ready("Emerald", 1, Pulled::Same);
    for _ in 0..30 {
        s.update(0.016);
        assert!(!s.has_core());
    }
}

#[test]
fn a_console_switched_off_as_a_game_opens_does_not_blame_the_game() {
    for restart in [false, true] {
        let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
        let mut a = common::boot(d.path());
        omega_zero::persist::mark_starting(d.path(), Platform::Gba, "Emerald");
        match restart {
            true => a.restart(),
            false => a.poweroff(),
        }
        assert_eq!(omega_zero::persist::take_starting(d.path()), None);
    }
}
