//! The save sync's own decisions, against a stand-in for Grout.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use omega_store::{write_selected_core, Core, Platform, StateRing};
use omega_zero::label_sync::Want;
use omega_zero::romm::jobs::{spawn, Runner, Work, SLUGS};
use omega_zero::romm::pending::{Pending, PENDING};
use omega_zero::romm::{
    pull, Engine, Game, GroutError, Issue, Keep, Needed, NoRomm, PairFail, Protocol, Pulled, Reply,
    RommConf, RommEvent, RommJob, RommJobs, Trouble, Unsynced,
};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<(i64, String, Value)>>,
    replies: Mutex<HashMap<String, Reply>>,
    /// Methods that do not return until they are told to.
    slow: Mutex<Vec<String>>,
    held: Mutex<HashMap<i64, Sender<Reply>>>,
    cancelled: Mutex<Vec<i64>>,
}

impl Engine for Fake {
    fn call(&self, id: i64, method: &str, args: &Value) -> Reply {
        let slow = self.slow.lock().unwrap().iter().any(|m| m == method);
        let answer = slow.then(|| {
            let (tx, rx) = channel();
            self.held.lock().unwrap().insert(id, tx);
            rx
        });
        self.calls
            .lock()
            .unwrap()
            .push((id, method.to_string(), args.clone()));
        if let Some(rx) = answer {
            return rx.recv().unwrap_or_else(|_| fail("cancelled"));
        }
        let replies = self.replies.lock().unwrap();
        replies.get(method).cloned().unwrap_or(Ok(json!({})))
    }

    // only asked: a call returns when the test says so, as Grout's do in their own time
    fn cancel(&self, id: i64) {
        self.cancelled.lock().unwrap().push(id);
    }
}

impl Fake {
    fn reply(&self, method: &str, reply: Reply) {
        self.replies
            .lock()
            .unwrap()
            .insert(method.to_string(), reply);
    }

    fn slow(&self, method: &str) {
        self.slow.lock().unwrap().push(method.to_string());
    }

    fn quick(&self, method: &str) {
        self.slow.lock().unwrap().retain(|m| m != method);
    }

    fn count(&self, method: &str) -> usize {
        let calls = self.calls.lock().unwrap();
        calls.iter().filter(|(_, m, _)| m == method).count()
    }

    fn last(&self, method: &str) -> (i64, Value) {
        let calls = self.calls.lock().unwrap();
        let found = calls.iter().rev().find(|(_, m, _)| m == method);
        let (id, _, args) = found.unwrap_or_else(|| panic!("{method} was never called"));
        (*id, args.clone())
    }

    fn finish(&self, id: i64, reply: Reply) {
        let tx = self.held.lock().unwrap().remove(&id).expect("not held");
        tx.send(reply).unwrap();
    }

    fn was_cancelled(&self, id: i64) -> bool {
        self.cancels(id) > 0
    }

    fn cancels(&self, id: i64) -> usize {
        let cancelled = self.cancelled.lock().unwrap();
        cancelled.iter().filter(|c| **c == id).count()
    }
}

fn fail(code: &str) -> Reply {
    Err(GroutError::new(code, ""))
}

fn report(action: &str, reason: &str, outcome: &str) -> Reply {
    Ok(json!({ "lines": [{ "action": action, "reason": reason, "outcome": outcome }] }))
}

fn same() -> Reply {
    report("nothing", "nothing-up-to-date", "skipped")
}

fn pushed() -> Reply {
    report("push", "push-local-changed", "done")
}

struct Rig {
    runner: Runner,
    back: Receiver<Work>,
    events: Receiver<RommEvent>,
    fake: Arc<Fake>,
    root: tempfile::TempDir,
}

fn card() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for dir in [
        "Config",
        "Games/GBA",
        "Games/GB",
        "Games/SNES",
        "Saves/GBA",
        "Saves/SNES",
    ] {
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
    }
    root
}

fn rig_on(root: tempfile::TempDir) -> Rig {
    let fake = Arc::new(Fake::default());
    fake.reply(
        "settings.get",
        Ok(json!({ "hosts": [{ "has_token": true, "device_id": "d1" }] })),
    );
    fake.reply("sync.run", same());
    fake.reply("sync.conflicts", Ok(json!([])));
    fake.reply("library.platforms", Ok(json!([])));
    fake.slow("installs.watch");
    let (back_tx, back) = channel();
    let (tx, events) = channel();
    let engine = fake.clone();
    let runner = Runner::new(
        root.path().to_path_buf(),
        Arc::new(Pending::load(root.path())),
        Box::new(move |_| Ok(engine as Arc<dyn Engine>)),
        back_tx,
        tx,
    );
    Rig {
        runner,
        back,
        events,
        fake,
        root,
    }
}

fn rig() -> Rig {
    rig_on(card())
}

fn conf() -> RommConf {
    RommConf {
        protocol: Protocol::Http,
        server: "romm.local".into(),
        port: Some(8080),
        self_signed: true,
        device_id: Some("d1".into()),
    }
}

impl Rig {
    fn pump(&mut self) {
        while let Ok(work) = self.back.recv_timeout(Duration::from_millis(60)) {
            self.runner.work(work);
        }
    }

    fn ask(&mut self, job: RommJob) {
        self.runner.work(Work::Job(job));
        self.pump();
    }

    fn later(&mut self, secs: u64) {
        self.runner.tick(Instant::now() + Duration::from_secs(secs));
        self.pump();
    }

    fn finish(&mut self, id: i64, reply: Reply) {
        self.fake.finish(id, reply);
        self.pump();
    }

    fn news(&self) -> Vec<RommEvent> {
        self.events.try_iter().collect()
    }

    /// What each `Ready` since the last look said.
    fn ready(&self) -> Vec<Pulled> {
        self.news()
            .into_iter()
            .filter_map(|e| match e {
                RommEvent::Ready { pulled, .. } => Some(pulled),
                _ => None,
            })
            .collect()
    }

    /// Asks for `game`'s box art as its label. The answer comes on what is returned.
    fn cover(&mut self, game: &Game) -> Receiver<bool> {
        let (told, answer) = channel();
        self.runner.work(Work::Cover(game.clone(), told));
        self.pump();
        answer
    }

    /// Grout's library with one Game Boy Advance game on the card, RomM's number 3, which it
    /// has under the file name `file`, and one that is not on the card.
    fn shelved(&self, file: &str) {
        let dir = self.root.path().join("Games/GBA");
        self.fake.reply(
            "library.platforms",
            Ok(json!([
                { "id": 7, "slug": "gba", "enabled": true, "rom_dirs": [dir] },
                { "id": 8, "slug": "gb", "enabled": true, "rom_dirs": [dir.with_file_name("GB")] },
                { "id": 9, "slug": "psx", "enabled": false, "rom_dirs": [dir] },
            ])),
        );
        self.fake.reply(
            "library.games",
            Ok(json!({ "total": 2, "games": [
                { "id": 3, "state": "downloaded" },
                { "id": 4, "state": "not_downloaded" },
            ] })),
        );
        self.fake.reply(
            "library.game_files",
            Ok(json!([
                { "id": 30, "file_name": file, "on_card": true },
                { "id": 31, "file_name": "Another Revision.gba", "on_card": false },
            ])),
        );
    }

    /// Where the shelf looks for `game`'s label.
    fn label(&self, game: &Game) -> PathBuf {
        let name = format!("{}.png", game.stem());
        self.root.path().join("Labels").join(game.folder).join(name)
    }

    /// What Grout says of a cover it wrote as `game`'s label, having put `bytes` there.
    fn art(&self, game: &Game, bytes: &[u8]) -> Reply {
        let label = self.label(game);
        std::fs::create_dir_all(label.parent().unwrap()).unwrap();
        std::fs::write(&label, bytes).unwrap();
        Ok(json!({ "written": [{ "kind": "cover", "path": label }], "failed": [] }))
    }

    fn issues(&self) -> Option<Vec<Issue>> {
        self.news().into_iter().rev().find_map(|e| match e {
            RommEvent::Issues(issues) => Some(issues),
            _ => None,
        })
    }

    fn up(mut self) -> Rig {
        self.ask(RommJob::Start(conf()));
        self.ask(RommJob::Online(true));
        self.news();
        self
    }

    fn game(&self, platform: Platform, file: &str) -> Game {
        let rom = self
            .root
            .path()
            .join("Games")
            .join(platform.dir_name())
            .join(file);
        std::fs::write(&rom, b"rom").unwrap();
        Game::new(platform, &rom).unwrap()
    }

    fn sav(&self, game: &Game) -> PathBuf {
        let name = format!("{}.sav", game.stem());
        self.root.path().join("Saves").join(game.folder).join(name)
    }

    fn write_sav(&self, game: &Game, bytes: &[u8]) {
        std::fs::write(self.sav(game), bytes).unwrap();
    }

    fn ring(&self, game: &Game, core: Core) -> StateRing {
        StateRing::new(self.root.path(), game.platform(), core, game.stem())
    }

    fn pending(&self) -> String {
        std::fs::read_to_string(self.root.path().join(PENDING)).unwrap_or_default()
    }

    /// What the worker says to taking `game` off a console the app has as paired: why its ROM
    /// is needed still, if it is.
    fn needed(&mut self, game: &Game) -> Option<Needed> {
        self.needed_as(game, true)
    }

    /// As `needed`, on a console the app has as `paired` or not.
    fn needed_as(&mut self, game: &Game, paired: bool) -> Option<Needed> {
        self.ask(remove(game, paired));
        removable(&self.news(), game)
    }

    /// As `needed`, from a player who was given `aside` and chose DELETE ANYWAY over it.
    fn needed_over(&mut self, game: &Game, aside: Needed) -> Option<Needed> {
        self.ask(remove_over(game, true, Some(aside)));
        removable(&self.news(), game)
    }

    /// How far each `Progress` since the last look said the sync of every game was.
    fn progress(&self) -> Vec<(usize, usize)> {
        self.news()
            .into_iter()
            .filter_map(|e| match e {
                RommEvent::Progress { done, total } => Some((done, total)),
                _ => None,
            })
            .collect()
    }
}

/// The asking whether `game` may be taken off the card, with the ticket 9.
fn remove(game: &Game, paired: bool) -> RommJob {
    remove_over(game, paired, None)
}

/// As `remove`, from a player who chose DELETE ANYWAY over `aside`, if over any.
fn remove_over(game: &Game, paired: bool, aside: Option<Needed>) -> RommJob {
    RommJob::Remove {
        game: game.clone(),
        ticket: 9,
        paired,
        aside,
    }
}

/// A worker on `root` nobody has started, whose Grout does not load, and what it says.
fn idle(root: &tempfile::TempDir) -> (Runner, Receiver<RommEvent>, Receiver<Work>) {
    let (back, kept) = channel();
    let (tx, events) = channel();
    let runner = Runner::new(
        root.path().to_path_buf(),
        Arc::new(Pending::load(root.path())),
        Box::new(|_| Err("no library".into())),
        back,
        tx,
    );
    (runner, events, kept)
}

/// The answer in `news` to taking `game` off the card, asked with the ticket 9.
fn removable(news: &[RommEvent], game: &Game) -> Option<Needed> {
    let said = news.iter().find_map(|e| match e {
        RommEvent::Removable {
            game: about,
            ticket: 9,
            needed,
        } if about == game => Some(*needed),
        _ => None,
    });
    said.expect("the worker did not say whether the game may go")
}

#[test]
fn an_unpaired_console_never_loads_grout() {
    let root = card();
    let (back, _keep) = channel();
    let (tx, events) = channel();
    let mut runner = Runner::new(
        root.path().to_path_buf(),
        Arc::new(Pending::load(root.path())),
        Box::new(|_| panic!("loaded")),
        back,
        tx,
    );
    let game = Game::new(Platform::Gba, &PathBuf::from("A.gba")).unwrap();
    for job in [
        RommJob::Start(RommConf::default()),
        RommJob::Online(true),
        RommJob::Pull(game.clone(), 1),
        RommJob::Push(game.clone()),
        RommJob::Free,
        RommJob::Disconnect,
    ] {
        runner.work(Work::Job(job));
    }
    let ready = RommEvent::Ready {
        game,
        ticket: 1,
        pulled: Pulled::Not(Unsynced::Unpaired),
    };
    assert!(events.try_iter().any(|e| e == ready));
}

#[test]
fn without_romm_a_game_opens_at_once() {
    let game = Game::new(Platform::Gba, &PathBuf::from("A.gba")).unwrap();
    let mut none = NoRomm::default();
    none.ask(RommJob::Pull(game, 1));
    assert_eq!(none.news().len(), 1);
}

#[test]
fn each_system_is_named_to_grout_by_what_keeps_its_save_as_sav() {
    let r = rig();
    let root = r.root.path();
    let mgba = Some(json!({ "emulator": "mgba_standalone" }));
    assert_eq!(r.game(Platform::Gba, "A.gba").runtime(root), mgba);
    assert_eq!(r.game(Platform::Gb, "A.gb").runtime(root), mgba);
    assert_eq!(
        r.game(Platform::Snes, "A.sfc").runtime(root),
        Some(json!({}))
    );
    write_selected_core(root, "B", Core::Gpsp).unwrap();
    assert_eq!(r.game(Platform::Gba, "B.gba").runtime(root), None);
    let ps1 = Game::new(Platform::Ps1, &PathBuf::from("A.cue")).unwrap();
    assert_eq!(ps1.runtime(root), None);
    for (platform, file) in [
        (Platform::Pce, "A.pce"),
        (Platform::Nes, "A.nes"),
        (Platform::Md, "A.md"),
    ] {
        let game = Game::new(platform, &PathBuf::from(file)).unwrap();
        assert_eq!(game.runtime(root), Some(json!({})), "{platform:?}");
    }
}

#[test]
fn a_game_is_its_folder_and_file_and_nowhere_else() {
    let root = PathBuf::from("/card");
    let game = Game::at(&root, &root.join("Games/GBA/A (USA).gba")).unwrap();
    assert_eq!(game.key(), "GBA/A (USA).gba");
    assert_eq!(game.stem(), "A (USA)");
    assert_eq!(Game::parse(&game.key()), Some(game.clone()));
    assert_eq!(game.rom(&root), root.join("Games/GBA/A (USA).gba"));
    assert_eq!(Game::at(&root, &root.join("Games/GBA/sub/A.gba")), None);
    assert_eq!(Game::at(&root, &PathBuf::from("/other/GBA/A.gba")), None);
    assert_eq!(Game::parse("NDS/A.nds"), None);
    assert_eq!(Game::parse("GBA/../A.gba"), None);
}

#[test]
fn a_pull_asks_for_the_one_game_before_it_opens() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game.clone(), 1));
    let (_, args) = r.fake.last("sync.run");
    let rom = game.rom(r.root.path()).to_string_lossy().into_owned();
    assert_eq!(args["phase"], "pre");
    assert_eq!(args["rom_path"], rom);
    assert_eq!(args["games"][&rom]["emulator"], "mgba_standalone");
    assert_eq!(r.ready(), [Pulled::Same]);
}

#[test]
fn a_pulled_save_moves_every_cores_resume_state_aside() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"old");
    for core in [Core::Mgba, Core::Gpsp] {
        r.ring(&game, core).write_resume(b"state").unwrap();
    }
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    r.write_sav(&game, b"new");
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, report("download", "download-server-ahead", "done"));
    assert_eq!(r.ready(), [Pulled::New { settled: true }]);
    for core in [Core::Mgba, Core::Gpsp] {
        assert_eq!(r.ring(&game, core).read_resume().unwrap(), None);
    }
    assert!(
        !pull::settle(r.root.path(), &game).unwrap(),
        "the note outlived the pull"
    );
}

#[test]
fn a_save_that_did_not_change_keeps_its_resume_state() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"old");
    r.ring(&game, Core::Mgba).write_resume(b"state").unwrap();
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(r.ready(), [Pulled::Same]);
    let kept = r.ring(&game, Core::Mgba).read_resume().unwrap();
    assert_eq!(kept, Some(b"state".to_vec()));
}

#[test]
fn a_pull_cut_off_by_the_power_is_settled_at_the_next_start() {
    let r = rig();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"old");
    r.ring(&game, Core::Mgba).write_resume(b"state").unwrap();
    pull::begin(r.root.path(), &game).unwrap();
    r.write_sav(&game, b"new");
    assert!(pull::settle(r.root.path(), &game).unwrap());
    assert_eq!(r.ring(&game, Core::Mgba).read_resume().unwrap(), None);
    // played on since: the note must not come back for the new state
    r.ring(&game, Core::Mgba).write_resume(b"later").unwrap();
    r.write_sav(&game, b"newer");
    assert!(!pull::settle(r.root.path(), &game).unwrap());
    assert!(r.ring(&game, Core::Mgba).read_resume().unwrap().is_some());
}

#[test]
fn a_save_kept_as_srm_is_given_its_sav_before_grout_looks() {
    let mut r = rig().up();
    let game = r.game(Platform::Snes, "A.sfc");
    std::fs::write(r.sav(&game).with_extension("srm"), b"mine").unwrap();
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(std::fs::read(r.sav(&game)).unwrap(), b"mine");
}

#[test]
fn a_skipped_game_opens_only_once_its_pull_has_returned() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    let (id, _) = r.fake.last("sync.run");
    r.ask(RommJob::Skip);
    assert!(r.fake.was_cancelled(id));
    assert_eq!(r.ready(), [], "the pull may still be writing");
    r.finish(id, fail("cancelled"));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
}

#[test]
fn a_pull_that_finished_as_it_was_skipped_still_counts() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"old");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    let (id, _) = r.fake.last("sync.run");
    r.ask(RommJob::Skip);
    r.write_sav(&game, b"new");
    r.finish(id, fail("cancelled"));
    assert_eq!(r.ready(), [Pulled::New { settled: true }]);
}

#[test]
fn a_skip_does_not_open_a_game_another_sync_is_writing() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::SyncAll { migrate: false });
    let (id, args) = r.fake.last("sync.run");
    assert_eq!(args["phase"], "all");
    r.ask(RommJob::Pull(game, 1));
    r.ask(RommJob::Skip);
    assert_eq!(r.ready(), []);
    assert!(r.fake.was_cancelled(id));
    r.finish(id, fail("cancelled"));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
}

#[test]
fn a_skip_while_the_library_is_read_opens_the_game_at_once() {
    let r = rig();
    r.fake.slow("library.refresh");
    let mut r = r.up();
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game, 1));
    assert_eq!(r.ready(), []);
    r.ask(RommJob::Skip);
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
    assert_eq!(r.fake.count("sync.run"), 0);
}

#[test]
fn offline_a_game_opens_at_once_and_its_save_waits() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Offline)]);
    r.ask(RommJob::Push(game));
    r.ask(RommJob::Free);
    assert_eq!(r.fake.count("sync.run"), 0);
    assert_eq!(r.pending(), "GBA/A.gba\n");
    r.fake.reply("sync.run", pushed());
    r.ask(RommJob::Online(true));
    assert_eq!(r.fake.last("sync.run").1["phase"], "post");
    assert_eq!(r.pending(), "");
}

#[test]
fn a_save_left_over_from_the_last_boot_is_sent() {
    let root = card();
    std::fs::write(root.path().join(PENDING), "GBA/A.gba\nrubbish\n").unwrap();
    let r = rig_on(root).up();
    assert_eq!(r.fake.count("sync.run"), 1);
    assert_eq!(r.pending(), "");
}

#[test]
fn a_save_that_waited_since_before_its_system_synced_is_sent() {
    let root = card();
    std::fs::write(root.path().join(PENDING), "MD/A.md\nNES/A.nes\nPCE/A.pce\n").unwrap();
    let r = rig_on(root).up();
    assert_eq!(r.fake.count("sync.run"), 3);
    assert_eq!(r.pending(), "");
}

#[test]
fn a_push_is_on_the_card_before_ask_returns() {
    let root = card();
    let mut jobs = spawn(root.path().to_path_buf(), Box::new(|_| Err("none".into())));
    let game = Game::new(Platform::Gba, &PathBuf::from("A.gba")).unwrap();
    jobs.ask(RommJob::Push(game));
    let text = std::fs::read_to_string(root.path().join(PENDING)).unwrap();
    assert_eq!(text, "GBA/A.gba\n");
}

#[test]
fn a_save_made_while_the_last_one_is_sent_is_sent_too() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Push(game.clone()));
    let (first, _) = r.fake.last("sync.run");
    r.ask(RommJob::Push(game));
    r.finish(first, pushed());
    let (second, _) = r.fake.last("sync.run");
    assert_ne!(first, second);
    assert_eq!(r.pending(), "GBA/A.gba\n");
    r.finish(second, pushed());
    assert_eq!(r.pending(), "");
}

#[test]
fn a_server_out_of_reach_is_tried_again_later() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", fail("server_unreachable"));
    r.ask(RommJob::Push(game));
    assert_eq!(r.fake.count("sync.run"), 1);
    assert!(r.news().contains(&RommEvent::Server(false)));
    assert!(r.runner.wait().is_some());
    r.later(5);
    assert_eq!(r.fake.count("sync.run"), 1, "too soon");
    r.fake.reply("sync.run", pushed());
    r.later(31);
    assert_eq!(r.fake.count("sync.run"), 2);
    assert_eq!(r.pending(), "");
}

#[test]
fn one_game_that_fails_does_not_hold_up_the_rest() {
    let mut r = rig().up();
    let (a, b) = (
        r.game(Platform::Gba, "A.gba"),
        r.game(Platform::Gba, "B.gba"),
    );
    r.fake.reply("sync.run", report("push", "failed", "failed"));
    r.ask(RommJob::Push(a));
    assert_eq!(r.pending(), "GBA/A.gba\n");
    r.fake.reply("sync.run", pushed());
    r.ask(RommJob::Push(b));
    assert_eq!(r.pending(), "GBA/A.gba\n");
    r.later(301);
    assert_eq!(r.pending(), "");
}

#[test]
fn a_game_grout_does_not_know_waits_for_one_scan() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    let refreshes = r.fake.count("library.refresh");
    r.fake
        .reply("sync.run", report("skip", "untracked", "skipped"));
    r.ask(RommJob::Push(game.clone()));
    assert_eq!(r.fake.count("library.refresh"), refreshes + 1);
    assert_eq!(r.fake.count("sync.run"), 2);
    assert_eq!(r.pending(), "", "asked for ever");
    let issues = r.issues().unwrap();
    assert_eq!(issues[0].trouble, Trouble::NotInRomm);
    assert_eq!(issues[0].game, Some(game));
}

fn untracked() -> Reply {
    report("skip", "untracked", "skipped")
}

/// A game Grout does not know, its pull asked for and waiting for the scan that is under way.
fn waiting_for_a_scan() -> (Rig, Game, i64) {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", untracked());
    r.fake.slow("library.refresh");
    let refreshes = r.fake.count("library.refresh");
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(r.fake.count("sync.run"), 1);
    assert_eq!(r.fake.count("library.refresh"), refreshes + 1);
    assert_eq!(r.ready(), [], "it opened before the card was scanned");
    let (scan, _) = r.fake.last("library.refresh");
    (r, game, scan)
}

#[test]
fn a_pull_of_a_game_grout_does_not_know_is_asked_again_after_a_scan() {
    let (mut r, game, scan) = waiting_for_a_scan();
    r.fake.reply("sync.run", same());
    r.write_sav(&game, b"old");
    r.fake.slow("sync.run");
    r.finish(scan, Ok(json!({})));
    assert_eq!(r.fake.count("sync.run"), 2);
    let (pull, args) = r.fake.last("sync.run");
    assert_eq!(args["phase"], "pre");
    assert_eq!(r.ready(), [], "the second pull may still be writing");
    r.write_sav(&game, b"romm's");
    r.finish(pull, same());
    let news = r.news();
    let ready = RommEvent::Ready {
        game,
        ticket: 1,
        pulled: Pulled::New { settled: true },
    };
    assert!(news.contains(&ready), "{news:?}");
    let troubled = |e: &RommEvent| matches!(e, RommEvent::Issues(issues) if !issues.is_empty());
    assert!(!news.iter().any(troubled), "{news:?}");
    assert_eq!(r.fake.count("library.refresh"), 2, "one scan was enough");
}

#[test]
fn a_pull_waits_for_the_games_of_a_system_the_scan_turned_on() {
    let (mut r, _, scan) = waiting_for_a_scan();
    r.fake.reply(
        "library.platforms",
        Ok(json!([{ "slug": "gba", "fs_slug": "GBA", "enabled": false }])),
    );
    r.finish(scan, Ok(json!({})));
    assert_eq!(r.fake.count("settings.set_directory_mapping"), 1);
    let (again, _) = r.fake.last("library.refresh");
    assert_ne!(scan, again, "its games come with the next refresh only");
    assert_eq!(r.fake.count("sync.run"), 1);
    assert_eq!(r.ready(), []);
    r.fake.reply(
        "library.platforms",
        Ok(json!([{ "slug": "gba", "fs_slug": "GBA", "enabled": true }])),
    );
    r.fake.reply("sync.run", same());
    r.finish(again, Ok(json!({})));
    assert_eq!(r.fake.count("sync.run"), 2);
    assert_eq!(r.ready(), [Pulled::Same]);
}

#[test]
fn a_skip_while_the_card_is_scanned_for_a_game_opens_it_at_once() {
    let (mut r, _, scan) = waiting_for_a_scan();
    r.ask(RommJob::Skip);
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
    r.fake.reply("sync.run", same());
    r.finish(scan, Ok(json!({})));
    assert_eq!(
        r.fake.count("sync.run"),
        1,
        "a save was asked for under a game that is open"
    );
    assert_eq!(r.ready(), []);
}

#[test]
fn a_scan_the_player_did_not_wait_out_is_stopped_and_owed_once_the_game_is_out() {
    let (mut r, _, scan) = waiting_for_a_scan();
    assert!(!r.fake.was_cancelled(scan));
    r.ask(RommJob::Skip);
    assert!(r.fake.was_cancelled(scan), "it goes on beside the game");
    r.finish(scan, fail("cancelled"));
    assert_eq!(r.fake.count("library.refresh"), 2, "the game is open");
    r.ask(RommJob::Free);
    assert_eq!(
        r.fake.count("library.refresh"),
        3,
        "it was put off as one that failed"
    );
    let troubled = |e: &RommEvent| matches!(e, RommEvent::Issues(issues) if issues.iter().any(|i| i.trouble == Trouble::RefreshFailed));
    assert!(!r.news().iter().any(troubled));
}

#[test]
fn a_scan_that_was_not_for_a_game_is_not_stopped_by_a_skip() {
    let r = rig();
    r.fake.slow("library.refresh");
    let mut r = r.up();
    let (scan, _) = r.fake.last("library.refresh");
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game, 1));
    r.ask(RommJob::Skip);
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
    assert!(!r.fake.was_cancelled(scan));
}

/// A game that opened without a scan, by `how`, is opened again while the refresh that turns
/// its system on runs: it still has its one wait for a scan.
fn waits_at_its_next_opening(how: fn(&mut Rig)) {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    let (pull, _) = r.fake.last("sync.run");
    r.fake.slow("library.refresh");
    how(&mut r);
    r.finish(pull, untracked());
    assert_eq!(r.ready().len(), 1, "it opens with the save on the card");
    r.ask(RommJob::Free);
    r.ask(RommJob::Online(true));
    let (first, _) = r.fake.last("library.refresh");
    r.fake.quick("sync.run");
    r.fake.reply("sync.run", untracked());
    r.ask(RommJob::Pull(game, 2));
    r.fake.reply(
        "library.platforms",
        Ok(json!([{ "slug": "gba", "fs_slug": "GBA", "enabled": false }])),
    );
    let refreshes = r.fake.count("library.refresh");
    r.finish(first, Ok(json!({})));
    assert_eq!(r.fake.count("library.refresh"), refreshes + 1);
    assert_eq!(
        r.ready(),
        [],
        "its wait was used up by an opening that had none"
    );
}

#[test]
fn a_game_skipped_before_grout_said_it_did_not_know_it_keeps_its_wait_for_a_scan() {
    waits_at_its_next_opening(|r| r.ask(RommJob::Skip));
}

#[test]
fn a_game_that_lost_the_network_before_grout_said_it_did_not_know_it_keeps_its_wait() {
    waits_at_its_next_opening(|r| r.ask(RommJob::Online(false)));
}

#[test]
fn a_game_that_has_had_its_scan_is_not_scanned_for_ahead_of_a_later_pull() {
    let (mut r, game, scan) = waiting_for_a_scan();
    r.fake.quick("library.refresh");
    r.finish(scan, Ok(json!({})));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    r.ask(RommJob::Free);
    let refreshes = r.fake.count("library.refresh");
    // Grout does not know it still, and the scan that is owed for that waits for the game
    r.ask(RommJob::Pull(game.clone(), 2));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    let pulls = r.fake.count("sync.run");
    r.ask(RommJob::Pull(game, 3));
    assert_eq!(r.fake.count("sync.run"), pulls + 1);
    assert_eq!(
        r.fake.count("library.refresh"),
        refreshes,
        "the game is open"
    );
}

#[test]
fn a_game_given_up_while_the_card_is_scanned_for_it_is_not_asked_for_again() {
    let (mut r, _, scan) = waiting_for_a_scan();
    r.ask(RommJob::Free);
    r.fake.reply("sync.run", same());
    r.finish(scan, Ok(json!({})));
    assert_eq!(r.fake.count("sync.run"), 1);
    assert_eq!(r.ready(), []);
}

#[test]
fn a_game_that_left_the_slot_before_grout_said_it_did_not_know_it_waits_for_no_scan() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game, 1));
    let (pull, _) = r.fake.last("sync.run");
    r.ask(RommJob::Free);
    r.fake.quick("sync.run");
    r.fake.reply("sync.run", same());
    r.finish(pull, untracked());
    assert_eq!(
        r.fake.count("library.refresh"),
        2,
        "the scan it is owed, as before"
    );
    assert_eq!(
        r.fake.count("sync.run"),
        1,
        "a save was asked for with nobody waiting"
    );
}

#[test]
fn a_game_skipped_before_grout_said_it_did_not_know_it_waits_for_no_scan() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game, 1));
    let (pull, _) = r.fake.last("sync.run");
    r.ask(RommJob::Skip);
    r.finish(pull, untracked());
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
    assert_eq!(r.fake.count("library.refresh"), 1, "the game is open");
    assert_eq!(r.fake.count("sync.run"), 1);
}

#[test]
fn a_game_asked_for_again_waits_for_its_scan_on_the_later_asking() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    let (first, _) = r.fake.last("sync.run");
    r.ask(RommJob::Pull(game.clone(), 2));
    r.fake.quick("sync.run");
    r.fake.reply("sync.run", untracked());
    r.fake.slow("library.refresh");
    r.finish(first, untracked());
    let tickets = |news: Vec<RommEvent>| -> Vec<u64> {
        news.into_iter()
            .filter_map(|e| match e {
                RommEvent::Ready { ticket, .. } => Some(ticket),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        tickets(r.news()),
        [1],
        "the later asking waits for the scan"
    );
    assert_eq!(r.fake.count("sync.run"), 2);
    let (scan, _) = r.fake.last("library.refresh");
    r.fake.reply("sync.run", same());
    r.finish(scan, Ok(json!({})));
    assert_eq!(r.fake.count("sync.run"), 3);
    assert_eq!(tickets(r.news()), [2]);
}

#[test]
fn a_game_romm_does_not_have_waits_for_a_scan_once_a_boot() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", untracked());
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(r.fake.count("library.refresh"), 2);
    assert_eq!(r.fake.count("sync.run"), 2);
    let news = r.news();
    let ready = RommEvent::Ready {
        game: game.clone(),
        ticket: 1,
        pulled: Pulled::Not(Unsynced::NotInRomm),
    };
    assert!(news.contains(&ready), "{news:?}");
    let told = |e: &RommEvent| matches!(e, RommEvent::Issues(issues) if issues.iter().any(|i| i.trouble == Trouble::NotInRomm));
    assert!(news.iter().any(told), "{news:?}");
    r.ask(RommJob::Free);
    r.fake.slow("library.refresh");
    r.ask(RommJob::Pull(game, 2));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    assert_eq!(r.fake.count("sync.run"), 3);
    assert_eq!(r.fake.count("library.refresh"), 2, "the game is open");
    r.ask(RommJob::Free);
    assert_eq!(
        r.fake.count("library.refresh"),
        3,
        "it may be in RomM by now"
    );
}

#[test]
fn a_scan_that_fails_does_not_hold_the_game() {
    let (mut r, game, scan) = waiting_for_a_scan();
    r.finish(scan, fail("internal"));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    assert_eq!(r.fake.count("sync.run"), 2);
    assert_eq!(
        r.fake.count("library.refresh"),
        2,
        "it is tried again later"
    );
    r.ask(RommJob::Free);
    r.ask(RommJob::Pull(game, 2));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    assert_eq!(r.fake.count("sync.run"), 3);
    assert_eq!(r.fake.count("library.refresh"), 2);
}

#[test]
fn a_game_grout_does_not_know_opens_at_once_while_no_scan_can_start() {
    let mut r = rig().up();
    r.fake.reply("library.refresh", fail("internal"));
    r.ask(RommJob::SyncAll { migrate: false });
    assert_eq!(r.fake.count("library.refresh"), 2);
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", untracked());
    r.ask(RommJob::Pull(game, 1));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    assert_eq!(
        r.fake.count("sync.run"),
        1,
        "asked again with no scan in between"
    );
    assert_eq!(r.fake.count("library.refresh"), 2);
}

#[test]
fn a_save_that_changed_under_a_game_grout_says_it_does_not_know_opens_the_game() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"old");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    let (pull, _) = r.fake.last("sync.run");
    r.write_sav(&game, b"new");
    r.fake.slow("library.refresh");
    r.finish(pull, untracked());
    assert_eq!(r.ready(), [Pulled::New { settled: true }]);
    assert_eq!(r.fake.count("library.refresh"), 1, "the game is open");
}

#[test]
fn a_scan_the_player_did_not_wait_out_goes_no_further_while_the_game_is_open() {
    let (mut r, _, scan) = waiting_for_a_scan();
    r.ask(RommJob::Skip);
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::Skipped)]);
    r.fake.reply(
        "library.platforms",
        Ok(json!([{ "slug": "gba", "fs_slug": "GBA", "enabled": false }])),
    );
    r.finish(scan, Ok(json!({})));
    assert_eq!(r.fake.count("library.refresh"), 2, "the game is open");
    r.ask(RommJob::Free);
    assert_eq!(r.fake.count("library.refresh"), 3);
}

#[test]
fn a_game_taken_off_the_card_and_put_back_waits_for_a_scan_again() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", untracked());
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    r.ask(RommJob::Free);
    r.ask(RommJob::Removed(game.clone()));
    let refreshes = r.fake.count("library.refresh");
    r.fake.slow("library.refresh");
    r.ask(RommJob::Pull(game, 2));
    assert_eq!(r.fake.count("library.refresh"), refreshes + 1);
    assert_eq!(r.ready(), []);
}

#[test]
fn a_game_waits_for_a_scan_again_under_a_new_pairing() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", untracked());
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(r.ready(), [Pulled::Not(Unsynced::NotInRomm)]);
    r.ask(RommJob::Free);
    r.ask(RommJob::Disconnect);
    let (watch, _) = r.fake.last("installs.watch");
    r.finish(watch, fail("cancelled"));
    r.ask(RommJob::Start(conf()));
    r.news();
    let refreshes = r.fake.count("library.refresh");
    r.fake.slow("library.refresh");
    r.ask(RommJob::Pull(game, 2));
    assert_eq!(r.fake.count("library.refresh"), refreshes + 1);
    assert_eq!(r.ready(), []);
}

#[test]
fn a_save_to_send_waits_while_the_card_is_scanned_for_a_game_that_opens() {
    let mut r = rig().up();
    let other = r.game(Platform::Gba, "B.gba");
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game, 1));
    let (pull, _) = r.fake.last("sync.run");
    r.ask(RommJob::Push(other));
    r.fake.quick("sync.run");
    r.fake.reply("sync.run", pushed());
    r.fake.slow("library.refresh");
    r.finish(pull, untracked());
    assert_eq!(r.fake.count("library.refresh"), 2);
    assert_eq!(
        r.fake.count("sync.run"),
        1,
        "the scan the game waits for comes first"
    );
}

#[test]
fn the_library_is_left_alone_while_a_game_is_open() {
    let mut r = rig();
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Hold(game.clone()));
    r.ask(RommJob::Start(conf()));
    r.ask(RommJob::Online(true));
    assert_eq!(r.fake.count("library.refresh"), 0);
    assert_eq!(r.fake.count("installs.watch"), 0);
    r.ask(RommJob::Push(game));
    assert_eq!(r.fake.count("sync.run"), 1, "the lid closed on it");
    r.ask(RommJob::Free);
    assert_eq!(r.fake.count("library.refresh"), 1);
    assert_eq!(r.fake.count("installs.watch"), 1);
}

#[test]
fn opening_a_game_stops_the_installs() {
    let mut r = rig().up();
    let (watch, _) = r.fake.last("installs.watch");
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game, 1));
    assert!(r.fake.was_cancelled(watch));
    r.finish(watch, fail("cancelled"));
    r.later(400);
    assert_eq!(r.fake.count("installs.watch"), 1);
    r.ask(RommJob::Free);
    assert_eq!(r.fake.count("installs.watch"), 2);
}

#[test]
fn systems_are_turned_on_by_the_servers_own_folder_names() {
    let mut r = rig();
    r.fake.reply(
        "library.platforms",
        Ok(json!([
            { "slug": "gba", "fs_slug": "GBA", "enabled": false },
            { "slug": "sfam", "fs_slug": "SFC", "enabled": false },
            { "slug": "psx", "fs_slug": "PS", "enabled": false },
        ])),
    );
    r.fake.slow("library.refresh");
    r.ask(RommJob::Start(conf()));
    r.ask(RommJob::Online(true));
    let (id, args) = r.fake.last("library.refresh");
    assert_eq!(args["scan"], true);
    r.finish(id, Ok(json!({})));
    assert_eq!(r.fake.count("settings.set_directory_mapping"), 2);
    let (_, args) = r.fake.last("settings.set_directory_mapping");
    assert_eq!(
        (&args["fs_slug"], &args["slug"]),
        (&json!("SFC"), &json!("sfam"))
    );
    // their games come with the next refresh, and there is no third
    let (again, _) = r.fake.last("library.refresh");
    assert_ne!(id, again);
    r.fake.reply(
        "library.platforms",
        Ok(json!([{ "slug": "gba", "fs_slug": "GBA", "enabled": true }])),
    );
    r.finish(again, Ok(json!({})));
    assert_eq!(r.fake.count("library.refresh"), 2);
}

#[test]
fn a_conflict_is_told_and_settled_by_choice() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"mine");
    r.ring(&game, Core::Mgba).write_resume(b"state").unwrap();
    let why = "conflict-both-changed".to_string();
    r.fake
        .reply("sync.run", report("conflict", &why, "recorded"));
    let rom = game.rom(r.root.path());
    r.fake.reply(
        "sync.conflicts",
        Ok(json!([{ "rom_path": rom, "reason": why }])),
    );
    r.ask(RommJob::Pull(game.clone(), 1));
    let news = r.news();
    assert!(news.contains(&RommEvent::Ready {
        game: game.clone(),
        ticket: 1,
        pulled: Pulled::Conflict(why.clone()),
    }));
    assert!(news.iter().any(
        |e| matches!(e, RommEvent::Issues(i) if i[0].trouble == Trouble::Conflict(why.clone()))
    ));
    r.fake.slow("sync.resolve");
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    let (id, args) = r.fake.last("sync.resolve");
    assert_eq!(args["choice"], "keep_server");
    assert_eq!(args["phase"], Value::Null, "not an argument it takes");
    r.write_sav(&game, b"theirs");
    r.fake.reply("sync.conflicts", Ok(json!([])));
    r.finish(id, report("download", &why, "done"));
    let news = r.news();
    assert!(news.contains(&RommEvent::Resolved {
        game: game.clone(),
        ok: true
    }));
    assert!(news.contains(&RommEvent::Issues(vec![])));
    assert_eq!(r.ring(&game, Core::Mgba).read_resume().unwrap(), None);
}

/// A worker that knows of a conflict of A.gba.
fn at_odds() -> (Rig, Game) {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    let rom = game.rom(r.root.path());
    let why = "conflict-both-changed";
    r.fake.reply(
        "sync.conflicts",
        Ok(json!([{ "rom_path": rom, "reason": why }])),
    );
    r.fake
        .reply("sync.run", report("conflict", why, "recorded"));
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Free);
    assert!(conflicted(&r.news(), &game));
    (r, game)
}

/// Whether `game`, known to be in conflict before `news`, still is after it.
fn conflicted(news: &[RommEvent], game: &Game) -> bool {
    let last = news.iter().rev().find_map(|e| match e {
        RommEvent::Issues(issues) => Some(issues),
        _ => None,
    });
    last.is_none_or(|issues| {
        issues
            .iter()
            .any(|i| i.game.as_ref() == Some(game) && matches!(i.trouble, Trouble::Conflict(_)))
    })
}

#[test]
fn a_choice_that_fails_leaves_the_conflict_to_choose_again() {
    let failed = report("download", "conflict-both-changed", "failed");
    for reply in [failed, fail("bad_request"), fail("server_unreachable")] {
        let (mut r, game) = at_odds();
        r.fake.reply("sync.resolve", reply);
        r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
        let news = r.news();
        assert!(conflicted(&news, &game));
        assert!(news.contains(&RommEvent::Resolved { game, ok: false }));
    }
    // and one that Grout no longer holds is not listed for ever
    let (mut r, game) = at_odds();
    r.fake.reply("sync.resolve", fail("bad_request"));
    r.fake.reply("sync.conflicts", Ok(json!([])));
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    assert!(!conflicted(&r.news(), &game));
}

#[test]
fn a_choice_skipped_leaves_the_conflict_to_choose_again() {
    let (mut r, game) = at_odds();
    r.fake.slow("sync.resolve");
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    r.ask(RommJob::Pull(game.clone(), 2));
    r.ask(RommJob::Skip);
    let (id, _) = r.fake.last("sync.resolve");
    r.finish(id, fail("cancelled"));
    let news = r.news();
    assert!(news.iter().any(|e| matches!(
        e,
        RommEvent::Ready {
            pulled: Pulled::Not(Unsynced::Skipped),
            ..
        }
    )));
    assert!(conflicted(&news, &game));
}

#[test]
fn a_choice_made_while_the_last_pull_runs_is_not_turned_down_with_it() {
    let (mut r, game) = at_odds();
    r.fake.slow("sync.run");
    r.fake.slow("sync.resolve");
    r.ask(RommJob::Pull(game.clone(), 2));
    r.ask(RommJob::Free);
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    r.ask(RommJob::Pull(game.clone(), 3));
    let (pull, _) = r.fake.last("sync.run");
    r.finish(pull, same());
    let refused = RommEvent::Resolved {
        game: game.clone(),
        ok: false,
    };
    assert!(!r.news().contains(&refused));
    let (id, _) = r.fake.last("sync.resolve");
    r.finish(id, report("download", "conflict-both-changed", "done"));
    let (again, _) = r.fake.last("sync.run");
    assert_ne!(again, pull, "the game's own pull comes after its choice");
    r.finish(again, same());
    let news = r.news();
    assert!(!news.contains(&refused));
    assert!(news.contains(&RommEvent::Ready {
        game,
        ticket: 3,
        pulled: Pulled::Same,
    }));
}

/// Grout leaves the action it set out on in a report that ended another way.
#[test]
fn a_conflict_found_on_the_way_is_not_taken_for_done() {
    for (action, reason, outcome, want) in [
        (
            "push",
            "conflict-moved",
            "recorded",
            Pulled::Conflict("conflict-moved".into()),
        ),
        (
            "download",
            "conflict-both-changed",
            "recorded",
            Pulled::Conflict("conflict-both-changed".into()),
        ),
        (
            "download",
            "unsupported",
            "skipped",
            Pulled::Not(Unsynced::Failed),
        ),
        (
            "download",
            "needs-sigil-choice",
            "skipped",
            Pulled::Not(Unsynced::Failed),
        ),
        (
            "download",
            "failed",
            "failed",
            Pulled::Not(Unsynced::Failed),
        ),
        ("push", "push-local-changed", "deferred", Pulled::Same),
    ] {
        let mut r = rig().up();
        let game = r.game(Platform::Gba, "A.gba");
        r.fake.reply("sync.run", report(action, reason, outcome));
        r.ask(RommJob::Pull(game.clone(), 1));
        assert_eq!(r.ready(), [want], "{action} {reason} {outcome}");
        r.fake
            .reply("sync.resolve", report(action, reason, outcome));
        r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
        let ok = outcome == "deferred";
        assert!(r.news().contains(&RommEvent::Resolved { game, ok }));
    }
}

#[test]
fn a_conflict_is_settled_before_the_game_is_told_to_open_or_not_at_all() {
    // offline: turned down there and then, not kept for when the game is running
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    let game = r.game(Platform::Gba, "A.gba");
    let refused = RommEvent::Resolved {
        game: game.clone(),
        ok: false,
    };
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    assert!(r.news().contains(&refused));
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Online(true));
    assert_eq!(r.fake.count("sync.resolve"), 0);

    // behind another call: it goes first, and the pull after it
    let mut r = rig().up();
    r.fake.slow("sync.run");
    r.fake.slow("sync.resolve");
    let other = r.game(Platform::Gba, "B.gba");
    r.ask(RommJob::Push(other));
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    r.ask(RommJob::Pull(game.clone(), 1));
    let (push, _) = r.fake.last("sync.run");
    r.finish(push, pushed());
    assert_eq!(r.fake.count("sync.run"), 1);
    let (resolve, _) = r.fake.last("sync.resolve");
    r.finish(resolve, report("download", "conflict-both-changed", "done"));
    assert_eq!(r.ready(), []);
    let (pull, _) = r.fake.last("sync.run");
    r.finish(pull, same());
    assert_eq!(r.ready(), [Pulled::Same]);
}

#[test]
fn a_conflict_still_waiting_when_its_game_opens_is_given_up() {
    let r = rig();
    r.fake.slow("library.refresh");
    let mut r = r.up();
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    r.ask(RommJob::Skip);
    let news = r.news();
    assert!(news.contains(&RommEvent::Resolved { game, ok: false }));
    assert!(news.iter().any(|e| matches!(e, RommEvent::Ready { .. })));
    let (id, _) = r.fake.last("library.refresh");
    r.finish(id, Ok(json!({})));
    assert_eq!(r.fake.count("sync.resolve"), 0);
}

#[test]
fn a_conflict_settled_too_late_is_turned_down_as_the_game_opens() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, same());
    assert!(r.news().contains(&RommEvent::Resolved { game, ok: false }));
    assert_eq!(r.fake.count("sync.resolve"), 0);
}

#[test]
fn a_game_asked_for_twice_is_answered_for_the_second_after_all_writing() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    let tickets = |r: &Rig| -> Vec<u64> {
        r.news()
            .into_iter()
            .filter_map(|e| match e {
                RommEvent::Ready { ticket, .. } => Some(ticket),
                _ => None,
            })
            .collect()
    };
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Free);
    r.ask(RommJob::Pull(game.clone(), 2));
    r.ask(RommJob::Skip);
    let (first, _) = r.fake.last("sync.run");
    assert!(!tickets(&r).contains(&2), "the first is still writing");
    r.finish(first, same());
    assert!(tickets(&r).contains(&2));
    assert_eq!(r.fake.count("sync.run"), 1, "the skip was forgotten");
}

#[test]
fn a_cancel_grout_missed_is_sent_again() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game, 1));
    r.ask(RommJob::Skip);
    let (pull, _) = r.fake.last("sync.run");
    let (watch, _) = r.fake.last("installs.watch");
    let before = (r.fake.cancels(pull), r.fake.cancels(watch));
    assert!(r.runner.wait().unwrap() < Duration::from_secs(1));
    r.later(0);
    assert!(r.fake.cancels(pull) > before.0);
    assert!(r.fake.cancels(watch) > before.1);
    r.finish(pull, fail("cancelled"));
    r.finish(watch, fail("cancelled"));
    assert_eq!(r.runner.wait(), None);
}

#[test]
fn a_resume_state_that_cannot_be_moved_is_said_so() {
    use std::os::unix::fs::PermissionsExt;
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.write_sav(&game, b"old");
    r.ring(&game, Core::Mgba).write_resume(b"state").unwrap();
    let dir = r.root.path().join("States/GBA/mgba/A");
    let set = |mode| std::fs::set_permissions(&dir, PermissionsExt::from_mode(mode)).unwrap();
    set(0o500);
    if std::fs::write(dir.join("probe"), b"").is_ok() {
        return; // root writes anywhere
    }
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    r.write_sav(&game, b"new");
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, report("download", "download-server-ahead", "done"));
    assert_eq!(r.ready(), [Pulled::New { settled: false }]);
    assert!(
        pull::settle(r.root.path(), &game).is_err(),
        "the note is gone"
    );
    // whatever comes of asking again, and with the network gone
    r.fake.quick("sync.run");
    r.ask(RommJob::Pull(game.clone(), 2));
    assert_eq!(r.ready(), [Pulled::New { settled: false }]);
    r.ask(RommJob::Online(false));
    r.ask(RommJob::Pull(game.clone(), 3));
    assert_eq!(r.ready(), [Pulled::New { settled: false }]);
    r.ask(RommJob::Online(true));
    let other = r.game(Platform::Gba, "B.gba");
    r.ask(RommJob::Pull(other, 4));
    assert_eq!(
        r.ready(),
        [Pulled::Same],
        "one game's trouble was another's"
    );
    set(0o700);
    assert!(pull::settle(r.root.path(), &game).unwrap());
    assert_eq!(r.ring(&game, Core::Mgba).read_resume().unwrap(), None);
}

#[test]
fn srm_saves_do_not_name_the_snes_folder() {
    let mut r = rig().up();
    let (a, z) = (
        r.game(Platform::Snes, "A.sfc"),
        r.game(Platform::Snes, "Z.sfc"),
    );
    std::fs::write(r.sav(&a).with_extension("srm"), b"a").unwrap();
    r.write_sav(&z, b"z");
    r.fake.reply(
        "sync.run",
        Ok(json!({ "lines": [{
            "action": "push", "reason": "push-local-changed", "outcome": "done",
            "format": "native", "save_path": "/card/Saves/SNES/Z.srm",
        }] })),
    );
    r.ask(RommJob::Push(z.clone()));
    assert_eq!(std::fs::read(r.sav(&a)).unwrap(), b"a");
    assert!(!r.sav(&a).with_extension("srm").exists());
    let kept = r.sav(&a).with_extension("srm.old");
    assert_eq!(std::fs::read(kept).unwrap(), b"a");
    assert_eq!(r.pending(), "SNES/Z.sfc\n", "taken for sent");
}

#[test]
fn a_snes_folder_grout_would_misread_is_not_synced() {
    for stray in ["A.eep", "A.sfc.sav"] {
        let mut r = rig().up();
        let z = r.game(Platform::Snes, "Z.sfc");
        r.write_sav(&z, b"z");
        std::fs::write(r.sav(&z).with_file_name(stray), b"a").unwrap();
        r.ask(RommJob::Pull(z.clone(), 1));
        assert_eq!(r.ready(), [Pulled::Not(Unsynced::Failed)], "{stray}");
        assert_eq!(r.fake.count("sync.run"), 0, "{stray}");
        std::fs::remove_file(r.sav(&z).with_file_name(stray)).unwrap();
        r.ask(RommJob::Pull(z, 2));
        assert_eq!(r.ready(), [Pulled::Same]);
    }
}

#[test]
fn a_mega_drive_folder_grout_would_misread_is_not_synced() {
    for ext in Platform::Md.extensions() {
        let root = card();
        for dir in ["Games/MD", "Saves/MD"] {
            std::fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        let mut r = rig_on(root).up();
        let z = r.game(Platform::Md, &format!("Z.{ext}"));
        r.write_sav(&z, b"z");
        // a save named after a whole ROM file, as some frontends name them
        let stray = r.sav(&z).with_file_name(format!("A.{ext}.sav"));
        std::fs::write(&stray, b"a").unwrap();
        r.ask(RommJob::Pull(z.clone(), 1));
        assert_eq!(r.ready(), [Pulled::Not(Unsynced::Failed)], "{ext}");
        assert_eq!(r.fake.count("sync.run"), 0, "{ext}");
        std::fs::remove_file(&stray).unwrap();
        r.ask(RommJob::Pull(z, 2));
        assert_eq!(r.ready(), [Pulled::Same], "{ext}");
    }
}

#[test]
fn a_second_srm_of_a_game_is_moved_too() {
    let mut r = rig().up();
    let a = r.game(Platform::Snes, "A.sfc");
    let srm = r.sav(&a).with_extension("srm");
    for (n, old) in ["srm.old", "srm.old-2"].iter().enumerate() {
        std::fs::write(&srm, [n as u8]).unwrap();
        r.ask(RommJob::Pull(a.clone(), 1));
        assert!(!srm.exists());
        assert_eq!(std::fs::read(srm.with_extension(old)).unwrap(), [n as u8]);
    }
}

#[test]
fn a_pairing_given_up_by_disconnecting_again_does_not_start() {
    let mut r = rig().up();
    let (watch, _) = r.fake.last("installs.watch");
    r.ask(RommJob::Disconnect);
    r.ask(RommJob::Pair(conf()));
    r.ask(RommJob::Disconnect);
    r.finish(watch, fail("cancelled"));
    assert_eq!(r.fake.count("auth.logout"), 1);
    assert_eq!(r.fake.count("auth.pair_start"), 0);
}

#[test]
fn a_conflict_settled_after_leaving_the_game_goes_ahead() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.fake.reply(
        "sync.resolve",
        report("push", "conflict-both-changed", "done"),
    );
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Free);
    r.ask(RommJob::Resolve(game.clone(), Keep::Card));
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, same());
    assert!(r.news().contains(&RommEvent::Resolved { game, ok: true }));
}

#[test]
fn pairing_again_waits_for_the_last_pairing_to_be_left() {
    let mut r = rig().up();
    let (watch, _) = r.fake.last("installs.watch");
    r.ask(RommJob::Disconnect);
    r.ask(RommJob::Pair(conf()));
    assert_eq!(r.fake.count("auth.pair_start"), 0);
    r.finish(watch, fail("cancelled"));
    let calls = r.fake.calls.lock().unwrap();
    let at = |m: &str| calls.iter().position(|(_, c, _)| c == m);
    assert!(at("auth.logout").unwrap() < at("auth.pair_start").unwrap());
}

#[test]
fn syncing_all_takes_up_a_game_it_was_stopped_at() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::SyncAll { migrate: false });
    let (id, _) = r.fake.last("sync.run");
    r.ask(RommJob::Pull(game, 1));
    r.ask(RommJob::Skip);
    r.finish(id, fail("cancelled"));
    r.fake.quick("sync.run");
    r.ask(RommJob::Free);
    let over = RommEvent::Progress { done: 1, total: 1 };
    assert!(r.news().contains(&over));
}

#[test]
fn syncing_all_goes_game_by_game_and_leaves_out_what_cannot() {
    let mut r = rig().up();
    r.game(Platform::Gba, "A.gba");
    r.game(Platform::Gba, "B.gba");
    r.game(Platform::Snes, "C.sfc");
    write_selected_core(r.root.path(), "B", Core::Gpsp).unwrap();
    r.fake
        .reply("sync.run", report("skip", "untracked", "skipped"));
    let refreshes = r.fake.count("library.refresh");
    r.ask(RommJob::SyncAll { migrate: true });
    assert_eq!(r.fake.count("sync.run"), 2);
    assert_eq!(r.fake.last("sync.run").1["migrate"], true);
    assert_eq!(r.fake.count("library.refresh"), refreshes + 1);
    let steps: Vec<_> = r
        .news()
        .into_iter()
        .filter_map(|e| match e {
            RommEvent::Progress { done, total } => Some((done, total)),
            _ => None,
        })
        .collect();
    assert_eq!(steps, [(0, 2), (1, 2), (2, 2)]);
}

#[test]
fn a_key_turned_away_unpairs_and_still_opens_the_game() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", fail("unauthorized"));
    r.ask(RommJob::Pull(game, 1));
    let news = r.news();
    assert!(news.contains(&RommEvent::Unpaired));
    let ready = |e: &RommEvent| matches!(e, RommEvent::Ready { .. });
    assert_eq!(news.iter().filter(|e| ready(e)).count(), 1);
}

#[test]
fn disconnecting_waits_for_what_is_under_way() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Push(game));
    let (push, _) = r.fake.last("sync.run");
    let (watch, _) = r.fake.last("installs.watch");
    r.ask(RommJob::Disconnect);
    assert_eq!(r.fake.count("auth.logout"), 0);
    r.finish(push, fail("cancelled"));
    r.finish(watch, fail("cancelled"));
    assert_eq!(r.fake.count("auth.logout"), 1);
    assert!(r.news().contains(&RommEvent::Unpaired));
    assert_eq!(r.pending(), "GBA/A.gba\n");
}

#[test]
fn pairing_shows_the_code_and_ends_paired() {
    let mut r = rig();
    r.fake.reply(
        "settings.get",
        Ok(json!({ "hosts": [{ "has_token": false }] })),
    );
    r.fake.reply(
        "auth.pair_start",
        Ok(json!({ "user_code": "ABCD", "verification_url": "http://romm.local/pair" })),
    );
    r.fake.slow("auth.pair_wait");
    r.ask(RommJob::Online(true));
    r.ask(RommJob::Pair(RommConf {
        device_id: None,
        ..conf()
    }));
    let (_, host) = r.fake.last("settings.set_host");
    assert_eq!(host["root_uri"], "http://romm.local:8080");
    assert_eq!(host["insecure_skip_verify"], true);
    assert_eq!(
        r.news(),
        [RommEvent::PairShow {
            url: "http://romm.local/pair".into(),
            code: "ABCD".into()
        }]
    );
    let (id, _) = r.fake.last("auth.pair_wait");
    r.finish(id, Ok(json!({ "outcome": "approved", "device_id": "d9" })));
    assert!(r.news().contains(&RommEvent::Paired {
        device_id: "d9".into()
    }));
    assert_eq!(r.fake.count("library.refresh"), 1);
    // starting on what the app then keeps must not set the host again, which ends the watch
    r.ask(RommJob::Start(RommConf {
        device_id: Some("d9".into()),
        ..conf()
    }));
    assert_eq!(r.fake.count("settings.set_host"), 1);
}

#[test]
fn a_pairing_turned_down_says_so() {
    let mut r = rig();
    r.fake
        .reply("auth.pair_wait", Ok(json!({ "outcome": "denied" })));
    r.ask(RommJob::Pair(conf()));
    assert!(r.news().contains(&RommEvent::PairFailed(PairFail::Denied)));
}

#[test]
fn an_installed_game_is_told_by_its_shelf() {
    let mut r = rig().up();
    let (id, _) = r.fake.last("installs.watch");
    let rom = r.root.path().join("Games/GBA/New.gba");
    for event in [
        json!({ "type": "installs_online", "online": true }),
        json!({ "type": "install", "state": "done", "name": "New", "launch_path": rom }),
        json!({ "type": "install", "state": "failed", "name": "Other", "reason": "Card is full" }),
    ] {
        r.runner.work(Work::Event(id, event));
    }
    let news = r.news();
    assert!(news.contains(&RommEvent::Installed {
        platform: Platform::Gba,
        stem: "New".into()
    }));
    assert!(news
        .iter()
        .any(|e| matches!(e, RommEvent::Issues(i) if i[0].trouble == Trouble::InstallFailed)));
}

#[test]
fn a_nes_mega_drive_or_pc_engine_game_sent_is_told_by_its_shelf() {
    let mut r = rig().up();
    let (id, _) = r.fake.last("installs.watch");
    for platform in [Platform::Nes, Platform::Md, Platform::Pce] {
        let rom = r.root.path().join("Games").join(platform.dir_name());
        for ext in platform.extensions() {
            let file = format!("New.{ext}");
            let event = json!({
                "type": "install", "state": "done", "name": "New", "launch_path": rom.join(&file),
            });
            r.runner.work(Work::Event(id, event));
            let installed = RommEvent::Installed {
                platform,
                stem: "New".into(),
            };
            assert!(r.news().contains(&installed), "{file}");
        }
    }
}

/// Each system RomM may send a game of, and its saves sync: its name to RomM and its shelf.
const SENT: [(&str, Platform); 9] = [
    ("gb", Platform::Gb),
    ("gbc", Platform::Gbc),
    ("gba", Platform::Gba),
    ("snes", Platform::Snes),
    ("sfam", Platform::Snes),
    ("nes", Platform::Nes),
    ("famicom", Platform::Nes),
    ("genesis", Platform::Md),
    ("tg16", Platform::Pce),
];

/// The rows of the card's description under `[platforms]`, as they are written.
fn described() -> Vec<&'static str> {
    omega_zero::romm::grout::DEFINITION
        .split_once("\n[platforms]\n")
        .expect("the description names its systems")
        .1
        .lines()
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .collect()
}

#[test]
fn the_card_is_described_with_saves_for_the_systems_that_sync_and_no_others() {
    let root = card();
    let definition = omega_zero::romm::grout::DEFINITION;
    // Grout reads the description as TOML and this test reads it as text, so each row is held to
    // the one way of writing it: a row spaced another way, or one in a table of its own, fails
    let rows: Vec<String> = SENT
        .iter()
        .map(|(slug, platform)| {
            let dir = platform.dir_name();
            format!("{slug} = {{ roms = [\"{dir}\"], saves = [\"{dir}\"] }}")
        })
        .collect();
    assert_eq!(described(), rows);
    let tables = definition
        .lines()
        .filter(|l| l.trim_start().starts_with('[') && l.contains("platforms"))
        .count();
    assert_eq!(
        tables, 1,
        "a system is described outside the rows read here"
    );
    // under the other layout Grout looks for a save beside its game, `saves` in its row or none
    assert!(definition.contains("\nlayout = { value = \"per-emulator\" }\n"));

    let syncing: Vec<&str> = SENT.iter().map(|s| s.0).collect();
    assert_eq!(syncing, SLUGS, "a system has a saves folder and no sync");
    for (slug, platform) in SENT {
        let file = format!("A.{}", platform.extensions()[0]);
        let game = Game::new(platform, &PathBuf::from(file)).unwrap();
        assert!(
            game.runtime(root.path()).is_some(),
            "{slug}: it has a saves folder, and Grout is not asked for its save"
        );
    }
    for platform in Platform::ALL {
        let sent = SENT.iter().any(|s| s.1 == platform);
        // the PlayStation is the one system the card is described as taking no game of
        assert_eq!(sent, platform != Platform::Ps1, "{platform:?}");
    }
}

#[test]
fn a_game_whose_save_grout_cannot_read_never_has_it_asked_after() {
    let mut r = rig().up();
    let before = r.fake.count("sync.run");
    write_selected_core(r.root.path(), "A", Core::Gpsp).unwrap();
    for (n, (platform, file)) in [(Platform::Gba, "A.gba"), (Platform::Ps1, "A.cue")]
        .into_iter()
        .enumerate()
    {
        for dir in ["Games", "Saves"] {
            std::fs::create_dir_all(r.root.path().join(dir).join(platform.dir_name())).unwrap();
        }
        let game = r.game(platform, file);
        r.write_sav(&game, b"the card's own");
        let srm = r.sav(&game).with_extension("srm");
        std::fs::write(&srm, b"the core's own").unwrap();
        r.ask(RommJob::Pull(game.clone(), n as u64));
        assert_eq!(r.ready(), [Pulled::Not(Unsynced::Unsupported)], "{file}");
        r.ask(RommJob::Push(game.clone()));
        r.ask(RommJob::Free);
        r.ask(RommJob::Resolve(game.clone(), Keep::Romm));
        r.ask(RommJob::Resolve(game.clone(), Keep::Card));
        r.ask(RommJob::SyncAll { migrate: true });
        r.later(400);
        assert_eq!(std::fs::read(r.sav(&game)).unwrap(), b"the card's own");
        assert_eq!(std::fs::read(&srm).unwrap(), b"the core's own", "{file}");
        assert_eq!(r.pending(), "", "{file} is still to be sent");
    }
    assert_eq!(r.fake.count("sync.run"), before);
    assert_eq!(r.fake.count("sync.resolve"), 0);
    assert!(!r.root.path().join("Config/.grout-pull").exists());
}

#[test]
fn a_nes_mega_drive_or_pc_engine_save_syncs_as_a_snes_one_does() {
    let mut r = rig().up();
    r.fake.slow("sync.run");
    let files = [
        (Platform::Nes, Core::Fceumm),
        (Platform::Md, Core::GenesisPlusGx),
        (Platform::Pce, Core::PceFast),
    ]
    .into_iter()
    .flat_map(|(platform, core)| {
        let files = platform.extensions().iter();
        files.map(move |ext| (platform, format!("As {ext}.{ext}"), core))
    });
    for (n, (platform, file, core)) in files.enumerate() {
        for dir in ["Games", "Saves"] {
            std::fs::create_dir_all(r.root.path().join(dir).join(platform.dir_name())).unwrap();
        }
        let game = r.game(platform, &file);
        let rom = game.rom(r.root.path()).to_string_lossy().into_owned();
        // a save from before its system synced, named as another frontend names it
        let srm = r.sav(&game).with_extension("srm");
        std::fs::write(&srm, b"old").unwrap();
        r.ring(&game, core).write_resume(b"state").unwrap();

        r.ask(RommJob::Pull(game.clone(), n as u64));
        let (id, args) = r.fake.last("sync.run");
        assert_eq!(args["phase"], "pre", "{file}");
        assert_eq!(args["rom_path"], rom, "{file}");
        // named a core, Grout would look for the save as that core's own frontend keeps it
        assert_eq!(args["games"], json!({ rom.clone(): {} }), "{file}");
        assert_eq!(std::fs::read(r.sav(&game)).unwrap(), b"old", "{file}");
        let aside = srm.with_extension("srm.old");
        assert_eq!(std::fs::read(aside).unwrap(), b"old", "{file}");
        assert!(!srm.exists(), "{file}: Grout names each save by the first");
        r.write_sav(&game, b"new");
        r.finish(id, report("download", "download-server-ahead", "done"));
        assert_eq!(r.ready(), [Pulled::New { settled: true }], "{file}");
        assert_eq!(r.ring(&game, core).read_resume().unwrap(), None, "{file}");

        r.ask(RommJob::Push(game.clone()));
        let (id, args) = r.fake.last("sync.run");
        assert_eq!(args["phase"], "post", "{file}");
        assert_eq!(args["games"], json!({ rom: {} }), "{file}");
        assert_eq!(r.pending(), format!("{}\n", game.key()), "{file}");
        r.finish(id, pushed());
        r.ask(RommJob::Free);
        assert_eq!(r.pending(), "", "{file} is still to be sent");
        assert_eq!(r.needed(&game), None, "{file}");
    }
}

#[test]
fn syncing_all_takes_in_the_nes_the_mega_drive_and_the_pc_engine() {
    let mut r = rig().up();
    for platform in [Platform::Nes, Platform::Md, Platform::Pce] {
        // with no saves folder yet, as on a card whose games of the system were never played
        std::fs::create_dir_all(r.root.path().join("Games").join(platform.dir_name())).unwrap();
        r.game(platform, &format!("A.{}", platform.extensions()[0]));
    }
    r.ask(RommJob::SyncAll { migrate: false });
    let calls = r.fake.calls.lock().unwrap();
    let mut asked: Vec<&str> = calls
        .iter()
        .filter(|(_, method, _)| method == "sync.run")
        .filter_map(|(_, _, args)| args["rom_path"].as_str())
        .filter_map(|rom| rom.strip_prefix(r.root.path().to_str()?))
        .collect();
    asked.sort_unstable();
    assert_eq!(
        asked,
        ["/Games/MD/A.md", "/Games/NES/A.nes", "/Games/PCE/A.pce"]
    );
    assert_eq!(r.issues(), None, "a game of theirs did not sync");
}

#[test]
fn the_nes_the_mega_drive_and_the_pc_engine_are_turned_on_at_the_server() {
    let mut r = rig();
    let theirs = ["nes", "famicom", "genesis", "tg16"];
    let off: Vec<Value> = theirs
        .iter()
        .chain(&["psx"])
        .map(|slug| json!({ "slug": slug, "fs_slug": slug, "enabled": false }))
        .collect();
    r.fake.reply("library.platforms", Ok(json!(off)));
    r.fake.slow("library.refresh");
    r.ask(RommJob::Start(conf()));
    r.ask(RommJob::Online(true));
    let (id, _) = r.fake.last("library.refresh");
    r.finish(id, Ok(json!({})));
    let calls = r.fake.calls.lock().unwrap();
    let on: Vec<&Value> = calls
        .iter()
        .filter(|(_, method, _)| method == "settings.set_directory_mapping")
        .map(|(_, _, args)| &args["slug"])
        .collect();
    assert_eq!(on, theirs);
}

#[test]
fn a_game_whose_save_romm_has_may_leave_the_card() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Push(game.clone()));
    r.ask(RommJob::Free);
    assert_eq!(r.pending(), "", "its save is still to be sent");
    assert_eq!(r.needed(&game), None);
}

#[test]
fn a_game_whose_save_has_yet_to_reach_romm_stays_until_it_has() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    let game = r.game(Platform::Gba, "A.gba");
    let other = r.game(Platform::Gba, "B.gba");
    r.ask(RommJob::Push(game.clone()));
    assert_eq!(r.needed(&game), Some(Needed::Unsent));
    assert_eq!(
        r.needed_as(&game, false),
        Some(Needed::Unsent),
        "the worker holds a pairing the app has yet to hear of"
    );
    assert_eq!(
        r.pending(),
        "GBA/A.gba\n",
        "it was taken off the list unsent"
    );
    assert_eq!(r.needed(&other), None, "another game's save holds this one");
    r.fake.reply("sync.run", pushed());
    r.ask(RommJob::Online(true));
    assert_eq!(r.pending(), "");
    assert_eq!(r.needed(&game), None);
}

#[test]
fn asking_whether_a_game_may_go_changes_nothing() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    std::fs::create_dir_all(r.root.path().join("Games/PS1")).unwrap();
    let ps1 = r.game(Platform::Ps1, "A.cue");
    r.ask(RommJob::Push(ps1.clone()));
    r.news();
    for paired in [true, false] {
        r.ask(remove(&ps1, paired));
        let news = r.news();
        assert_eq!(removable(&news, &ps1), None);
        assert_eq!(news.len(), 1, "{news:?}");
        assert_eq!(r.pending(), "PS1/A.cue\n", "the game is still on the card");
    }
}

#[test]
fn a_game_in_conflict_stays_on_the_card() {
    let (mut r, game) = at_odds();
    assert_eq!(r.needed(&game), Some(Needed::Conflict));
    assert!(conflicted(&r.news(), &game), "the conflict was dropped");
}

#[test]
fn a_game_a_call_is_about_stays_on_the_card() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    let other = r.game(Platform::Gba, "B.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(game.clone(), 1));
    assert_eq!(
        r.needed(&game),
        Some(Needed::Busy),
        "its save is being brought"
    );
    assert_eq!(r.needed(&other), None);
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, same());
    assert_eq!(r.needed(&game), Some(Needed::Busy), "it is open");
    r.ask(RommJob::Free);
    assert_eq!(r.needed(&game), None);

    r.ask(RommJob::Push(game.clone()));
    assert_eq!(r.fake.last("sync.run").1["phase"], "post");
    assert_eq!(
        r.needed(&game),
        Some(Needed::Busy),
        "its save is being sent"
    );
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, pushed());
    assert_eq!(r.needed(&game), None);
}

#[test]
fn a_call_told_to_stop_keeps_its_game_until_it_has_returned() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Push(game.clone()));
    let (push, _) = r.fake.last("sync.run");
    let (watch, _) = r.fake.last("installs.watch");
    r.ask(RommJob::Disconnect);
    assert!(r.fake.was_cancelled(push));
    assert_eq!(
        r.needed_as(&game, false),
        Some(Needed::Busy),
        "Grout may still be reading its ROM"
    );
    r.finish(push, fail("cancelled"));
    r.finish(watch, fail("cancelled"));
    assert!(r.news().contains(&RommEvent::Unpaired));
    assert_eq!(r.needed_as(&game, false), None);
}

#[test]
fn a_game_whose_conflict_is_being_settled_stays_on_the_card() {
    let (mut r, game) = at_odds();
    r.fake.slow("sync.resolve");
    r.ask(RommJob::Resolve(game.clone(), Keep::Card));
    assert_eq!(r.fake.count("sync.resolve"), 1);
    assert_eq!(r.needed(&game), Some(Needed::Busy));
}

#[test]
fn a_game_whose_conflict_waits_its_turn_to_be_settled_stays_on_the_card() {
    let (mut r, game) = at_odds();
    let other = r.game(Platform::Gba, "B.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Push(other));
    r.ask(RommJob::Resolve(game.clone(), Keep::Card));
    assert_eq!(r.fake.count("sync.resolve"), 0, "the choice did not wait");
    assert_eq!(r.needed(&game), Some(Needed::Busy));
}

#[test]
fn a_game_the_sync_of_every_game_has_yet_to_reach_stays_on_the_card() {
    let mut r = rig().up();
    let first = r.game(Platform::Gba, "A.gba");
    let second = r.game(Platform::Gba, "B.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::SyncAll { migrate: false });
    let (id, args) = r.fake.last("sync.run");
    assert!(args["games"][first.rom(r.root.path()).to_str().unwrap()].is_object());
    assert_eq!(r.needed(&first), Some(Needed::Busy), "it is being synced");
    assert_eq!(
        r.needed(&second),
        Some(Needed::Unsent),
        "its turn is to come"
    );
    r.fake.quick("sync.run");
    r.finish(id, same());
    assert_eq!(r.fake.count("sync.run"), 2, "the second game was left out");
    assert_eq!(r.needed(&second), None);
}

#[test]
fn a_sync_of_every_game_that_waits_for_the_server_owes_its_games_with_no_call_under_way() {
    let mut r = rig().up();
    let first = r.game(Platform::Gba, "A.gba");
    let second = r.game(Platform::Gba, "B.gba");
    r.fake.reply("sync.run", fail("server_unreachable"));
    r.ask(RommJob::SyncAll { migrate: false });
    assert_eq!(r.fake.count("sync.run"), 1, "it did not stop to wait");
    for game in [&first, &second] {
        assert_eq!(r.needed(game), Some(Needed::Unsent));
    }
}

#[test]
fn a_game_whose_saves_never_sync_leaves_with_its_place_on_the_list() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    std::fs::create_dir_all(r.root.path().join("Games/PS1")).unwrap();
    let ps1 = r.game(Platform::Ps1, "A.cue");
    let gpsp = r.game(Platform::Gba, "B.gba");
    write_selected_core(r.root.path(), "B", Core::Gpsp).unwrap();
    for game in [&ps1, &gpsp] {
        r.ask(RommJob::Push(game.clone()));
    }
    assert_eq!(r.pending(), "GBA/B.gba\nPS1/A.cue\n");
    assert_eq!(r.needed(&ps1), None);
    r.ask(RommJob::Removed(ps1));
    assert_eq!(r.pending(), "GBA/B.gba\n");
    assert_eq!(r.needed(&gpsp), None);
    r.ask(RommJob::Removed(gpsp));
    assert_eq!(r.pending(), "");
    assert_eq!(r.fake.count("sync.run"), 0);
}

#[test]
fn with_no_pairing_a_save_that_waited_is_owed_to_nobody() {
    let root = card();
    std::fs::write(root.path().join(PENDING), "GBA/A.gba\nGBA/B.gba\n").unwrap();
    let (mut runner, events, _kept) = idle(&root);
    let game = Game::new(Platform::Gba, &PathBuf::from("A.gba")).unwrap();
    runner.work(Work::Job(remove(&game, false)));
    let news: Vec<RommEvent> = events.try_iter().collect();
    assert_eq!(removable(&news, &game), None);
    runner.work(Work::Job(RommJob::Removed(game)));
    let left = std::fs::read_to_string(root.path().join(PENDING)).unwrap();
    assert_eq!(
        left, "GBA/B.gba\n",
        "a later pairing would send a save with no ROM to read"
    );
}

#[test]
fn a_console_the_app_has_as_paired_keeps_its_games_where_grout_cannot_be_had() {
    let root = card();
    std::fs::write(root.path().join(PENDING), "GBA/A.gba\n").unwrap();
    let (mut runner, events, _kept) = idle(&root);
    runner.work(Work::Job(RommJob::Start(conf())));
    let news: Vec<RommEvent> = events.try_iter().collect();
    assert!(news.contains(&RommEvent::NoLibrary), "{news:?}");
    let game = Game::new(Platform::Gba, &PathBuf::from("A.gba")).unwrap();
    let unlisted = Game::new(Platform::Gba, &PathBuf::from("B.gba")).unwrap();
    let never = Game::new(Platform::Ps1, &PathBuf::from("C.cue")).unwrap();
    for (game, paired, needed) in [
        (&game, true, Some(Needed::Unknown)),
        // a conflict from an earlier boot is on books that were never read
        (&unlisted, true, Some(Needed::Unknown)),
        (&never, true, None),
        (&game, false, None),
    ] {
        runner.work(Work::Job(remove(game, paired)));
        let news: Vec<RommEvent> = events.try_iter().collect();
        assert_eq!(removable(&news, game), needed, "{game:?}, paired: {paired}");
    }
    let left = std::fs::read_to_string(root.path().join(PENDING)).unwrap();
    assert_eq!(left, "GBA/A.gba\n");
}

#[test]
fn a_save_yet_to_be_sent_is_put_aside_only_for_a_player_given_that_reason() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Push(game.clone()));
    assert_eq!(r.needed(&game), Some(Needed::Unsent));
    for other in [Needed::Unknown, Needed::Conflict, Needed::Busy] {
        assert_eq!(
            r.needed_over(&game, other),
            Some(Needed::Unsent),
            "{other:?}"
        );
    }
    assert_eq!(r.needed_over(&game, Needed::Unsent), None);
    assert_eq!(r.pending(), "GBA/A.gba\n", "its ROM is still on the card");
    // what was put aside once is not put aside for the next asking
    assert_eq!(r.needed(&game), Some(Needed::Unsent));
}

#[test]
fn a_conflict_and_a_call_under_way_are_never_put_aside() {
    let (mut r, game) = at_odds();
    assert_eq!(
        r.needed_over(&game, Needed::Conflict),
        Some(Needed::Conflict)
    );
    assert!(conflicted(&r.news(), &game), "the conflict was dropped");
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Push(game.clone()));
    for aside in [Needed::Busy, Needed::Unsent] {
        assert_eq!(r.needed_over(&game, aside), Some(Needed::Busy), "{aside:?}");
    }
    let (id, _) = r.fake.last("sync.run");
    r.finish(id, pushed());
    assert_eq!(r.pending(), "", "the save being sent did not get there");
}

#[test]
fn no_call_starts_about_a_game_let_go_while_its_rom_goes() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    let game = r.game(Platform::Gba, "A.gba");
    let other = r.game(Platform::Gba, "B.gba");
    for waiting in [&game, &other] {
        r.ask(RommJob::Push(waiting.clone()));
    }
    assert_eq!(r.needed_over(&game, Needed::Unsent), None);
    // the network is back the moment after: Grout would read a save whose ROM is being deleted
    r.fake.reply("sync.run", pushed());
    r.ask(RommJob::Online(true));
    assert_eq!(
        r.fake.count("sync.run"),
        1,
        "the other game's save waits too"
    );
    let (_, args) = r.fake.last("sync.run");
    let rom = |g: &Game| g.rom(r.root.path()).to_str().unwrap().to_string();
    assert!(args["games"][rom(&other)].is_object(), "{args}");
    assert!(args["games"][rom(&game)].is_null(), "{args}");
    assert_eq!(r.pending(), "GBA/A.gba\n");
    r.ask(RommJob::Removed(game));
    assert_eq!(r.pending(), "");
    r.later(120);
    assert_eq!(r.fake.count("sync.run"), 1, "a save with no ROM was sent");
}

#[test]
fn a_game_let_go_that_stays_after_all_has_its_save_sent_in_the_end() {
    let mut r = rig();
    r.ask(RommJob::Start(conf()));
    let game = r.game(Platform::Gba, "A.gba");
    r.ask(RommJob::Push(game.clone()));
    assert_eq!(r.needed_over(&game, Needed::Unsent), None);
    r.fake.reply("sync.run", pushed());
    r.ask(RommJob::Online(true));
    r.later(50);
    assert_eq!(r.fake.count("sync.run"), 0, "its ROM may be going still");
    assert_eq!(r.needed(&game), Some(Needed::Unsent));
    // the delete was given up, or the file would not go: the worker is never told
    r.later(61);
    assert_eq!(r.fake.count("sync.run"), 1, "its save was never sent");
    assert_eq!(r.pending(), "");
}

#[test]
fn a_game_let_go_gives_up_its_turn_in_a_sync_of_every_game() {
    let mut r = rig().up();
    let first = r.game(Platform::Gba, "A.gba");
    let second = r.game(Platform::Gba, "B.gba");
    r.fake.reply("sync.run", fail("server_unreachable"));
    r.ask(RommJob::SyncAll { migrate: false });
    assert_eq!(r.fake.count("sync.run"), 1, "it did not stop to wait");
    // the first is back at the head of the queue, and is the one to go
    assert_eq!(r.needed_over(&first, Needed::Unsent), None);
    r.fake.reply("sync.run", same());
    r.news();
    r.later(31);
    assert_eq!(
        r.fake.count("sync.run"),
        2,
        "the game after it lost its turn"
    );
    let (_, args) = r.fake.last("sync.run");
    assert!(args["games"][second.rom(r.root.path()).to_str().unwrap()].is_object());
    assert_eq!(r.progress(), [(1, 2)], "the sync of every game is over");
    r.ask(RommJob::Removed(first));
    assert_eq!(r.progress(), [(2, 2)], "the sync of every game did not end");
    r.later(120);
    assert_eq!(r.fake.count("sync.run"), 2, "a game with no ROM was synced");
}

#[test]
fn the_only_game_left_in_a_sync_of_every_game_ends_it_as_it_goes() {
    let mut r = rig().up();
    let first = r.game(Platform::Gba, "A.gba");
    let second = r.game(Platform::Gba, "B.gba");
    let third = r.game(Platform::Gba, "C.gba");
    r.fake.reply("sync.run", fail("server_unreachable"));
    r.ask(RommJob::SyncAll { migrate: false });
    r.news();
    // with games still to come it only says how far the sync is
    assert_eq!(r.needed_over(&second, Needed::Unsent), None);
    r.ask(RommJob::Removed(second));
    assert_eq!(r.progress(), [(1, 3)]);
    assert_eq!(r.needed_over(&first, Needed::Unsent), None);
    r.ask(RommJob::Removed(first));
    assert_eq!(r.progress(), [(2, 3)]);
    assert_eq!(r.needed_over(&third, Needed::Unsent), None);
    r.ask(RommJob::Removed(third));
    assert_eq!(r.progress(), [(3, 3)], "the sync of every game did not end");
    r.later(120);
    assert_eq!(r.fake.count("sync.run"), 1, "a game with no ROM was synced");
}

#[test]
fn a_game_let_go_while_another_is_synced_leaves_that_one_to_end_the_sync_of_every_game() {
    let mut r = rig().up();
    let first = r.game(Platform::Gba, "A.gba");
    let second = r.game(Platform::Gba, "B.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::SyncAll { migrate: false });
    let (id, args) = r.fake.last("sync.run");
    assert!(args["games"][first.rom(r.root.path()).to_str().unwrap()].is_object());
    r.news();
    assert_eq!(r.needed_over(&second, Needed::Unsent), None);
    r.ask(RommJob::Removed(second));
    assert_eq!(r.progress(), [], "said over with a game being synced still");
    r.fake.quick("sync.run");
    r.finish(id, same());
    assert_eq!(r.progress(), [(2, 2)]);
    assert_eq!(r.fake.count("sync.run"), 1, "a game with no ROM was synced");
}

#[test]
fn a_sync_that_is_not_running_is_put_aside_and_the_game_comes_off_the_list_once_gone() {
    let root = card();
    std::fs::write(root.path().join(PENDING), "GBA/A.gba\nGBA/B.gba\n").unwrap();
    let (mut runner, events, _kept) = idle(&root);
    runner.work(Work::Job(RommJob::Start(conf())));
    let game = Game::new(Platform::Gba, &PathBuf::from("A.gba")).unwrap();
    for (aside, needed) in [
        (None, Some(Needed::Unknown)),
        (Some(Needed::Unsent), Some(Needed::Unknown)),
        (Some(Needed::Unknown), None),
    ] {
        runner.work(Work::Job(remove_over(&game, true, aside)));
        let news: Vec<RommEvent> = events.try_iter().collect();
        assert_eq!(removable(&news, &game), needed, "{aside:?}");
    }
    let list = || std::fs::read_to_string(root.path().join(PENDING)).unwrap();
    assert_eq!(list(), "GBA/A.gba\nGBA/B.gba\n", "its ROM is still there");
    runner.work(Work::Job(RommJob::Removed(game)));
    assert_eq!(list(), "GBA/B.gba\n");
}

#[test]
fn a_game_that_leaves_the_card_leaves_no_trouble_behind() {
    let mut r = rig().up();
    let game = r.game(Platform::Gba, "A.gba");
    r.fake.reply("sync.run", fail("boom"));
    r.ask(RommJob::Pull(game.clone(), 1));
    r.ask(RommJob::Free);
    let told = r.news();
    let failed = |i: &Vec<Issue>| i.len() == 1 && i[0].trouble == Trouble::SyncFailed;
    assert!(
        told.iter()
            .any(|e| matches!(e, RommEvent::Issues(i) if failed(i))),
        "{told:?}"
    );
    // a save that did not sync is not one the sync still has to send
    r.ask(remove(&game, true));
    let news = r.news();
    assert_eq!(removable(&news, &game), None);
    assert_eq!(news.len(), 1, "asking dropped the trouble: {news:?}");
    r.ask(RommJob::Removed(game));
    assert_eq!(r.news(), [RommEvent::Issues(vec![])]);
}

#[test]
fn installs_switched_off_are_not_asked_after_at_once() {
    let mut r = rig().up();
    let (id, _) = r.fake.last("installs.watch");
    r.fake.quick("installs.watch");
    r.fake.reply("installs.watch", fail("installs_disabled"));
    r.finish(id, fail("installs_disabled"));
    assert_eq!(r.issues().unwrap()[0].trouble, Trouble::InstallsOff);
    r.later(60);
    assert_eq!(r.fake.count("installs.watch"), 1);
    r.later(301);
    assert_eq!(r.fake.count("installs.watch"), 2);
}

#[test]
fn the_server_file_reads_back_as_written() {
    let root = card();
    conf().save(root.path()).unwrap();
    assert_eq!(RommConf::load(root.path()), conf());
    let typed = RommConf {
        server: "HTTPS://roms.example/login".into(),
        ..RommConf::default()
    };
    assert_eq!(typed.origin(), "https://roms.example");
}

/// The real library, when `OMEGA_LIBGROUT` names one: it takes the card's description, and a
/// call comes back.
#[test]
fn the_real_library_takes_the_definition() {
    if std::env::var_os("OMEGA_LIBGROUT").is_none() {
        eprintln!("skipped: OMEGA_LIBGROUT is not set");
        return;
    }
    let root = card();
    let (tx, _rx) = channel();
    let lib = omega_zero::romm::grout::open(root.path(), tx).expect("open");
    let settings = lib.call(1, "settings.get", &json!({})).expect("settings");
    assert!(settings["save_backup_limit"].is_number());
    assert_eq!(
        lib.call(2, "no.such", &json!({})).unwrap_err().code,
        "bad_request"
    );
}

#[test]
fn a_worker_that_fell_over_does_not_keep_a_game_from_opening() {
    let d = tempfile::tempdir().unwrap();
    let mut jobs = spawn(d.path().to_path_buf(), Box::new(|_| panic!("on purpose")));
    let conf = RommConf {
        server: "romm.test".into(),
        device_id: Some("d1".into()),
        ..RommConf::default()
    };
    jobs.ask(RommJob::Start(conf));
    let game = Game::parse("GBA/Emerald.gba").unwrap();
    jobs.ask(RommJob::Pull(game.clone(), 7));
    let end = Instant::now() + Duration::from_secs(5);
    let mut news = Vec::new();
    while news.is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        news = jobs.news();
    }
    let pulled = Pulled::Not(Unsynced::Failed);
    let ticket = 7;
    assert_eq!(
        news,
        [RommEvent::Ready {
            game,
            ticket,
            pulled
        }]
    );
    assert_eq!(jobs.news(), [], "said once");
}

/// Grout as `Fake`, but for falling over whoever asks it to stop a call.
struct Brittle(Arc<Fake>);

impl Engine for Brittle {
    fn call(&self, id: i64, method: &str, args: &Value) -> Reply {
        self.0.call(id, method, args)
    }

    fn cancel(&self, _: i64) {
        panic!("on purpose");
    }
}

#[test]
fn a_worker_that_fell_over_leaves_a_game_waiting_only_for_a_call_that_writes() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Games/GBA")).unwrap();
    std::fs::write(d.path().join("Games/GBA/A.gba"), b"rom").unwrap();
    let fake = Arc::new(Fake::default());
    fake.slow("sync.run");
    fake.reply(
        "settings.get",
        Ok(json!({ "hosts": [{ "has_token": true, "device_id": "d1" }] })),
    );
    let engine = fake.clone();
    let mut jobs = spawn(
        d.path().to_path_buf(),
        Box::new(move |_| Ok(Arc::new(Brittle(engine)) as Arc<dyn Engine>)),
    );
    let until = |what: &str, done: &mut dyn FnMut() -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let conf = RommConf {
        server: "romm.test".into(),
        device_id: Some("d1".into()),
        ..RommConf::default()
    };
    let game = Game::parse("GBA/A.gba").unwrap();
    jobs.ask(RommJob::Hold(game.clone()));
    jobs.ask(RommJob::Start(conf));
    jobs.ask(RommJob::Online(true));
    jobs.ask(RommJob::Pull(game, 1));
    until("the pull", &mut || fake.count("sync.run") == 1);
    jobs.ask(RommJob::Skip);
    std::thread::sleep(Duration::from_millis(300));
    let ready = |news: Vec<RommEvent>| news.iter().any(|e| matches!(e, RommEvent::Ready { .. }));
    assert!(!ready(jobs.news()), "the call may still write the save");
    let (id, _) = fake.last("sync.run");
    let held = fake.held.lock().unwrap().remove(&id).unwrap();
    held.send(fail("cancelled")).unwrap();
    until("the answer", &mut || ready(jobs.news()));
}

fn picture() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 2, 3);
        enc.set_color(png::ColorType::Rgba);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(&[0x80; 2 * 3 * 4]).unwrap();
    }
    out
}

#[test]
fn a_cover_is_fetched_as_the_label_of_the_game_grout_has_under_the_roms_name() {
    let mut r = rig().up();
    // RomM's own name for the file, which a card that takes no heed of case has as the ROM's
    r.shelved("golden sun.GBA");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.slow("fetch.art");
    let answer = r.cover(&game);
    let (id, args) = r.fake.last("fetch.art");
    assert_eq!(args, json!({ "game_id": 3 }));
    assert!(answer.try_recv().is_err(), "answered before Grout was back");
    let art = r.art(&game, &picture());
    r.finish(id, art);
    assert_eq!(answer.try_recv(), Ok(true));
    // only the games on the card are looked into, and only the system's own
    assert_eq!(r.fake.last("library.games").1, json!({ "platform_id": 7 }));
    assert_eq!(r.fake.count("library.games"), 1);
    assert_eq!(r.fake.count("library.game_files"), 1);
    assert_eq!(r.fake.last("library.game_files").1, json!({ "game_id": 3 }));
    // the library is read once for a sync of labels, not once for each cart
    std::fs::remove_file(r.label(&game)).unwrap();
    let again = r.cover(&game);
    let (id, _) = r.fake.last("fetch.art");
    r.finish(id, Ok(json!({ "written": [], "failed": [] })));
    assert_eq!(again.try_recv(), Ok(false), "RomM had no art to write");
    assert_eq!(r.fake.count("library.games"), 1);
}

#[test]
fn a_game_grout_has_not_found_on_the_card_is_asked_no_cover_for() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let hack = r.game(Platform::Gba, "Golden Sun Hack.gba");
    assert_eq!(r.cover(&hack).try_recv(), Ok(false));
    // one of the same name on another shelf is another game
    let other = r.game(Platform::Snes, "Golden Sun.sfc");
    assert_eq!(r.cover(&other).try_recv(), Ok(false));
    assert_eq!(r.fake.count("fetch.art"), 0);
}

#[test]
fn the_library_is_read_again_for_covers_once_it_has_changed() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Minish Cap.gba");
    assert_eq!(r.cover(&game).try_recv(), Ok(false));
    // RomM came to know the game, and a refresh brought that to the card
    r.shelved("Minish Cap.gba");
    assert_eq!(
        r.cover(&game).try_recv(),
        Ok(false),
        "read before a refresh"
    );
    r.ask(RommJob::SyncAll { migrate: false });
    r.fake.slow("fetch.art");
    let answer = r.cover(&game);
    let (id, _) = r.fake.last("fetch.art");
    let art = r.art(&game, &picture());
    r.finish(id, art);
    assert_eq!(answer.try_recv(), Ok(true));
}

#[test]
fn a_cover_the_shelf_cannot_draw_is_taken_away_again() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.slow("fetch.art");
    let answer = r.cover(&game);
    let (id, _) = r.fake.last("fetch.art");
    let art = r.art(&game, b"<html>not found</html>");
    r.finish(id, art);
    assert_eq!(answer.try_recv(), Ok(false));
    assert!(!r.label(&game).exists(), "it would be in a label's way");
}

#[test]
fn a_label_that_is_there_already_is_left_as_it_is_and_said_to_be_there() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    // Grout leaves a file that is there as it is, and so does not say it wrote one
    r.fake
        .reply("fetch.art", Ok(json!({ "written": [], "failed": [] })));
    assert_eq!(r.cover(&game).try_recv(), Ok(false), "RomM has no art");
    // one of the player's own that is no picture is theirs to put right
    let _ = r.art(&game, b"mine");
    assert_eq!(r.cover(&game).try_recv(), Ok(false));
    assert_eq!(std::fs::read(r.label(&game)).unwrap(), b"mine");
    let _ = r.art(&game, &picture());
    assert_eq!(r.cover(&game).try_recv(), Ok(true));
    assert_eq!(std::fs::read(r.label(&game)).unwrap(), picture());
}

#[test]
fn a_cover_written_as_it_was_told_to_stop_is_a_label_all_the_same() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.slow("fetch.art");
    let answer = r.cover(&game);
    let (id, _) = r.fake.last("fetch.art");
    r.ask(RommJob::Hold(r.game(Platform::Gba, "Emerald.gba")));
    assert!(r.fake.was_cancelled(id));
    let _ = r.art(&game, &picture());
    r.finish(id, fail("cancelled"));
    assert_eq!(answer.try_recv(), Ok(true));
}

#[test]
fn a_game_with_two_files_on_the_card_is_asked_for_by_the_one_grout_names_its_art_after() {
    let mut r = rig().up();
    r.shelved("unused.gba");
    r.fake.reply(
        "library.game_files",
        Ok(json!([
            { "file_name": "Golden Sun (USA).gba", "on_card": true },
            { "file_name": "Golden Sun (Europe).gba", "on_card": true },
            { "file_name": "Golden Sun (Asia).gba", "on_card": false },
        ])),
    );
    let usa = r.game(Platform::Gba, "Golden Sun (USA).gba");
    let europe = r.game(Platform::Gba, "Golden Sun (Europe).gba");
    // its picture would go to the other's name
    assert_eq!(r.cover(&usa).try_recv(), Ok(false));
    assert_eq!(r.fake.count("fetch.art"), 0);
    r.fake.slow("fetch.art");
    let _answer = r.cover(&europe);
    assert_eq!(r.fake.count("fetch.art"), 1);
}

#[test]
fn a_cover_that_takes_too_long_is_stopped_and_the_next_is_not_tried_at_once() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.slow("fetch.art");
    let answer = r.cover(&game);
    let (id, _) = r.fake.last("fetch.art");
    r.later(29);
    assert!(!r.fake.was_cancelled(id), "stopped in good time");
    r.later(31);
    // told at the tick after, as every call that is to stop is
    r.later(31);
    assert!(r.fake.was_cancelled(id), "all else waits behind it");
    r.finish(id, fail("cancelled"));
    assert_eq!(answer.try_recv(), Ok(false));
    assert_eq!(r.cover(&game).try_recv(), Ok(false));
    assert_eq!(r.fake.count("fetch.art"), 1, "half a minute for each cart");
}

#[test]
fn a_save_to_settle_or_send_and_a_lost_network_each_stop_a_cover() {
    type Asks = fn(&Game) -> RommJob;
    let stops: [(&str, Asks); 4] = [
        ("resolve", |g| RommJob::Resolve(g.clone(), Keep::Card)),
        ("push", |g| RommJob::Push(g.clone())),
        ("sync all", |_| RommJob::SyncAll { migrate: false }),
        ("offline", |_| RommJob::Online(false)),
    ];
    for (what, job) in stops {
        let mut r = rig().up();
        r.shelved("Golden Sun.gba");
        let game = r.game(Platform::Gba, "Golden Sun.gba");
        r.fake.slow("fetch.art");
        let answer = r.cover(&game);
        let (id, _) = r.fake.last("fetch.art");
        r.fake.slow("sync.run");
        r.fake.slow("sync.resolve");
        r.ask(job(&game));
        assert!(r.fake.was_cancelled(id), "{what}: the cover went on");
        r.finish(id, fail("cancelled"));
        assert_eq!(answer.try_recv(), Ok(false), "{what}");
    }
}

#[test]
fn a_cover_has_its_turn_between_the_games_of_a_sync_of_every_game() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.game(Platform::Gba, "Emerald.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::SyncAll { migrate: false });
    let (first, _) = r.fake.last("sync.run");
    let answer = r.cover(&game);
    assert_eq!(r.fake.count("fetch.art"), 0, "beside a sync");
    r.fake.slow("fetch.art");
    r.finish(first, same());
    let (id, _) = r.fake.last("fetch.art");
    assert_eq!(r.fake.count("sync.run"), 1, "two calls at a time");
    let art = r.art(&game, &picture());
    r.finish(id, art);
    assert_eq!(answer.try_recv(), Ok(true));
    assert_eq!(r.fake.count("sync.run"), 2, "the sync did not go on");
}

#[test]
fn no_cover_is_fetched_by_a_library_that_is_yet_to_be_read_again() {
    let r = rig();
    // the last server's games, by numbers that are other games' on this one
    r.shelved("Golden Sun.gba");
    r.fake.reply("library.refresh", fail("server_unreachable"));
    let mut r = r.up();
    assert_eq!(r.fake.count("library.refresh"), 1);
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    let answer = r.cover(&game);
    assert!(answer.try_recv().is_err(), "the refresh may yet come");
    r.later(31);
    assert_eq!(answer.try_recv(), Ok(false));
    assert_eq!(r.fake.count("fetch.art"), 0);
}

#[test]
fn a_game_that_opens_stops_a_cover_and_none_is_fetched_beside_it() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    let played = r.game(Platform::Gba, "Emerald.gba");
    r.fake.slow("fetch.art");
    let answer = r.cover(&game);
    let (id, _) = r.fake.last("fetch.art");
    r.fake.slow("sync.run");
    r.ask(RommJob::Pull(played.clone(), 1));
    assert!(r.fake.was_cancelled(id), "the cover went on");
    assert_eq!(r.fake.count("sync.run"), 0, "two calls at a time");
    r.finish(id, fail("cancelled"));
    assert_eq!(answer.try_recv(), Ok(false));
    // the save is asked for as soon as the cover is out of the way
    let (pull, _) = r.fake.last("sync.run");
    r.finish(pull, same());
    assert_eq!(r.ready(), [Pulled::Same]);
    assert_eq!(r.cover(&game).try_recv(), Ok(false), "beside a game");
    assert_eq!(r.fake.count("fetch.art"), 1);
    r.ask(RommJob::Free);
    let after = r.cover(&game);
    assert_eq!(r.fake.count("fetch.art"), 2);
    assert!(after.try_recv().is_err());
}

#[test]
fn a_cover_waits_for_a_save_on_its_way_and_is_given_up_when_that_takes_too_long() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.slow("sync.run");
    r.ask(RommJob::Push(game.clone()));
    let (push, _) = r.fake.last("sync.run");
    let first = r.cover(&game);
    assert!(
        first.try_recv().is_err(),
        "answered while it could still come"
    );
    assert_eq!(r.fake.count("fetch.art"), 0, "beside a save being sent");
    r.later(31);
    assert_eq!(first.try_recv(), Ok(false));
    // one asked for in time has its turn once the save is sent
    let second = r.cover(&game);
    r.fake.slow("fetch.art");
    r.finish(push, pushed());
    let (id, _) = r.fake.last("fetch.art");
    let art = r.art(&game, &picture());
    r.finish(id, art);
    assert_eq!(second.try_recv(), Ok(true));
    assert_eq!(r.fake.count("fetch.art"), 1);
}

#[test]
fn no_cover_is_asked_for_without_a_pairing_or_a_network() {
    let mut unpaired = rig();
    unpaired.shelved("Golden Sun.gba");
    let game = unpaired.game(Platform::Gba, "Golden Sun.gba");
    assert_eq!(unpaired.cover(&game).try_recv(), Ok(false));
    let mut offline = rig();
    offline.shelved("Golden Sun.gba");
    offline.ask(RommJob::Start(conf()));
    assert_eq!(offline.cover(&game).try_recv(), Ok(false));
    assert_eq!(offline.fake.count("fetch.art"), 0);
    let cart = Want {
        platform: Platform::Gba,
        stem: "Golden Sun".into(),
        rom: game.rom(unpaired.root.path()),
        code: String::new(),
        disc: 0,
        discs: 1,
    };
    let stop = AtomicBool::new(false);
    assert!(!NoRomm::default().covers().cover(&cart, &stop));
}

#[test]
fn a_romm_out_of_reach_is_not_asked_for_the_next_carts_cover() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.reply("fetch.art", fail("server_unreachable"));
    assert_eq!(r.cover(&game).try_recv(), Ok(false));
    assert_eq!(r.cover(&game).try_recv(), Ok(false));
    assert_eq!(
        r.fake.count("fetch.art"),
        1,
        "ten seconds lost to each cart"
    );
    // a network that comes back is a reason to try again
    r.ask(RommJob::Online(false));
    r.ask(RommJob::Online(true));
    r.cover(&game);
    assert_eq!(r.fake.count("fetch.art"), 2);
}

#[test]
fn a_cover_being_fetched_does_not_keep_its_game_on_the_card() {
    let mut r = rig().up();
    r.shelved("Golden Sun.gba");
    let game = r.game(Platform::Gba, "Golden Sun.gba");
    r.fake.slow("fetch.art");
    let _answer = r.cover(&game);
    assert_eq!(r.fake.count("fetch.art"), 1);
    assert_eq!(r.needed(&game), None);
}

#[test]
fn a_sync_of_labels_asks_the_worker_for_a_cover_and_is_answered() {
    let root = card();
    let fake = Arc::new(Fake::default());
    let rom = root.path().join("Games/GBA/Golden Sun.gba");
    std::fs::write(&rom, b"rom").unwrap();
    let label = root.path().join("Labels/GBA/Golden Sun.png");
    std::fs::create_dir_all(label.parent().unwrap()).unwrap();
    let host = json!({ "hosts": [{ "has_token": true, "device_id": "d1" }] });
    fake.reply("settings.get", Ok(host));
    fake.reply("sync.conflicts", Ok(json!([])));
    fake.slow("installs.watch");
    let dir = rom.parent().unwrap();
    let platform = json!({ "id": 7, "slug": "gba", "enabled": true, "rom_dirs": [dir] });
    fake.reply("library.platforms", Ok(json!([platform])));
    let games = json!({ "games": [{ "id": 3, "state": "downloaded" }] });
    fake.reply("library.games", Ok(games));
    let files = json!([{ "file_name": "Golden Sun.gba", "on_card": true }]);
    fake.reply("library.game_files", Ok(files));
    let written = json!({ "written": [{ "kind": "cover", "path": label }] });
    fake.reply("fetch.art", Ok(written));
    let engine = fake.clone();
    let mut jobs = spawn(
        root.path().to_path_buf(),
        Box::new(move |_| Ok(engine as Arc<dyn Engine>)),
    );
    let mut covers = jobs.covers();
    let cart = Want {
        platform: Platform::Gba,
        stem: "Golden Sun".into(),
        rom,
        code: String::new(),
        disc: 0,
        discs: 1,
    };
    let stop = AtomicBool::new(false);
    assert!(
        !covers.cover(&cart, &stop),
        "from a console that is not started"
    );
    jobs.ask(RommJob::Start(conf()));
    jobs.ask(RommJob::Online(true));
    // what Grout wrote, as far as this Grout goes
    std::fs::write(&label, picture()).unwrap();
    assert!(covers.cover(&cart, &stop));
    assert_eq!(fake.last("fetch.art").1, json!({ "game_id": 3 }));
    // a disc's label is kept under names Grout does not give its art
    let disc = root.path().join("Games/PS1/Final Fantasy VII (Disc 2).chd");
    let second = Want {
        platform: Platform::Ps1,
        stem: "Final Fantasy VII".into(),
        rom: disc,
        code: String::new(),
        disc: 1,
        discs: 3,
    };
    assert!(!covers.cover(&second, &stop));
    // nor a game of one disc, whose label is kept by the game's own name
    let lone = Want {
        platform: Platform::Ps1,
        stem: "Golden Sun".into(),
        rom: root.path().join("Games/PS1/Golden Sun.chd"),
        code: String::new(),
        disc: 0,
        discs: 1,
    };
    assert!(!covers.cover(&lone, &stop));
    assert_eq!(fake.count("fetch.art"), 1, "a disc was asked for");
    // a sync of labels the player stops does not wait for the picture
    fake.slow("fetch.art");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    std::fs::remove_file(&label).unwrap();
    assert!(!covers.cover(&cart, &stop));
}
