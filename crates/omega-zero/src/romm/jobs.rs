//! When a game's save goes to RomM and when it comes from there. One thread takes the jobs the
//! app asks for and what Grout answers, and each call to Grout runs on a thread of its own.
//!
//! One call that touches saves or the library runs at a time, a game about to open first. No
//! save is written under a running game: while one is open only sends run, and a game that asked
//! for its save is told to go on only once nothing can write that save any more, even when the
//! player would not wait.
//!
//! A sync of labels may ask here for a game's box art, for a cart ScreenScraper has no label
//! of. That comes after every save a game or the player waits for, gives way to them when they
//! come, and is given only so long.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use omega_store::{scan, Platform};
use serde_json::{json, Value};

use super::conf::RommConf;
use super::game::Game;
use super::grout::{Engine, GroutError, Reply};
use super::pending::Pending;
use super::pull;
use crate::label_sync::{is_png, label_path, Covers, NoCovers, Want};

/// How long a server that could not be reached is left alone.
const RETRY: Duration = Duration::from_secs(30);
/// How long one that said no, or a game that failed, is.
const BACK_OFF: Duration = Duration::from_secs(300);
/// How long to wait out a call of Grout's own, such as a game it is installing.
const BUSY: Duration = Duration::from_secs(5);
/// How often a call that is to stop is told so.
const STOPPING: Duration = Duration::from_millis(100);
/// How long no call starts about a game the player was let delete over a save yet to be sent:
/// the app deletes the ROM within the time it gives an answer, far less than this, or not at
/// all.
const GOING: Duration = Duration::from_secs(60);
/// Seconds Grout gives one request.
const API_TIMEOUT: u64 = 10;
/// How long a cover asked for waits its turn before it is given up: the sync of labels that
/// asked goes no further until it is answered.
const COVER_WAIT: Duration = Duration::from_secs(30);
/// How long a cover may take to fetch. Grout gives a download an hour, which is for a game: all
/// else that waits its turn would wait behind the picture.
const COVER_RUN: Duration = Duration::from_secs(30);

/// RomM's names for the systems whose games sync, each one firmware.toml gives a saves folder. The
/// Super Famicom and the Famicom have names of their own.
pub const SLUGS: [&str; 9] = [
    "gb", "gbc", "gba", "snes", "sfam", "nes", "famicom", "genesis", "tg16",
];

/// Which save a conflict is settled with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    Card,
    Romm,
}

#[derive(Clone, PartialEq, Debug)]
pub enum RommJob {
    /// The server set up, asked once at boot and again when it changes.
    Start(RommConf),
    /// Whether there is a network to use. Without one, nothing is tried.
    Online(bool),
    Pair(RommConf),
    CancelPair,
    Disconnect,
    /// `game` opens without asking for its save.
    Hold(Game),
    /// `game` is about to open: bring its save down. A `Ready` with the same ticket answers,
    /// unless another `Pull` or a `Free` comes first. The ticket is the asker's own count, so
    /// that an answer to an asking it has given up is not taken for the one it waits on.
    Pull(Game, u64),
    /// The player will not wait for the save asked for. The `Ready` still comes.
    Skip,
    /// `game`'s save was written: send it.
    Push(Game),
    /// No game is open any more.
    Free,
    /// Settles a conflict, at once or not at all. Only for a game that is not open, and one
    /// about to open waits for the `Resolved`.
    Resolve(Game, Keep),
    /// Syncs every game on the card, both ways. `migrate` also takes up saves RomM holds from
    /// before it kept them by console.
    SyncAll {
        migrate: bool,
    },
    StopAll,
    /// The player wants `game` off the card: say whether its ROM is needed there still, in a
    /// `Removable` with the same ticket. `paired` is whether the console holds a pairing as the
    /// app has it, which it may while Grout cannot be used: what is owed cannot be told then.
    /// `aside` is the reason the player was last given and chose to delete the game over, if
    /// they did: where that is the reason still, and one that may be put aside, the ROM is said
    /// not to be needed, and no call about the game starts while it goes.
    Remove {
        game: Game,
        ticket: u64,
        paired: bool,
        aside: Option<Needed>,
    },
    /// `game`'s ROM has left the card, after a `Removable` that said it was not needed: nothing
    /// more is kept about the game, and nothing asked of Grout about it.
    Removed(Game),
}

/// Why a game's ROM is to stay on the card for now. Grout reads the ROM to tell what a save of
/// it holds, a Game Boy's clock for one, so a save sent or brought once the ROM has gone may
/// not be the whole of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Needed {
    /// A call about the game is under way, or the game is open or has a call waiting its turn.
    Busy,
    /// The console holds a pairing and Grout cannot be used, so whether the game's save is in
    /// conflict or has reached RomM cannot be told.
    Unknown,
    /// Its save changed here and in RomM, and which to keep is not chosen yet.
    Conflict,
    /// Its save has yet to reach RomM: it waits to be sent, or for its turn in a sync of every
    /// game.
    Unsent,
}

impl Needed {
    /// Whether the player may have the game deleted over it, as they could not otherwise while
    /// RomM will not take the save or Grout cannot be used: the save stays on the card as it
    /// is. A conflict is the player's to settle first, and a call under way ends by itself.
    pub fn anyway(self) -> bool {
        matches!(self, Needed::Unsent | Needed::Unknown)
    }
}

/// Why a game's save did not sync.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Unsynced {
    Unpaired,
    Offline,
    Skipped,
    /// The core the game runs on keeps its save as Grout cannot read it.
    Unsupported,
    NotInRomm,
    /// RomM's only save of it is from before it kept them by console.
    OldSave,
    Failed,
}

/// What came of asking for a game's save.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pulled {
    /// The save on the card is the one to play.
    Same,
    /// The save was replaced with RomM's. The game's resume state is out of its way, or if
    /// `settled` is false could not be moved and must not be opened from.
    New {
        settled: bool,
    },
    /// Both changed, for Grout's reason, and neither was touched.
    Conflict(String),
    Not(Unsynced),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trouble {
    Conflict(String),
    NotInRomm,
    OldSave,
    /// The game was opened before its save had come.
    NotPulled,
    SyncFailed,
    InstallFailed,
    InstallsOff,
    NoPermission,
    RefreshFailed,
}

/// Something the player should know of, until it is put right.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Issue {
    /// The game's name, or empty for the server's own trouble.
    pub name: String,
    pub game: Option<Game>,
    pub trouble: Trouble,
}

#[derive(Clone, PartialEq, Debug)]
pub enum PairFail {
    Offline,
    /// Whatever else went wrong; the log says what.
    Failed,
    TooOld,
    Denied,
    Expired,
}

#[derive(Clone, PartialEq, Debug)]
pub enum RommEvent {
    NoLibrary,
    PairShow {
        url: String,
        code: String,
    },
    PairFailed(PairFail),
    Paired {
        device_id: String,
    },
    Unpaired,
    /// Whether RomM answers.
    Server(bool),
    /// `game` may open now, whatever came of its save.
    Ready {
        game: Game,
        ticket: u64,
        pulled: Pulled,
    },
    Resolved {
        game: Game,
        ok: bool,
    },
    /// How far `SyncAll` has got. It is over when the two are equal.
    Progress {
        done: usize,
        total: usize,
    },
    /// A game sent from RomM is on the card.
    Installed {
        platform: Platform,
        stem: String,
    },
    Issues(Vec<Issue>),
    /// Whether `game` may be taken off the card, as `Remove` asked: `needed` says why not.
    Removable {
        game: Game,
        ticket: u64,
        needed: Option<Needed>,
    },
}

pub trait RommJobs: Send {
    fn ask(&mut self, job: RommJob);

    fn news(&mut self) -> Vec<RommEvent>;

    /// A way to ask, from another thread, for RomM's box art of a game as its label. With no
    /// worker there is nobody to ask.
    fn covers(&self) -> Box<dyn Covers> {
        Box::new(NoCovers)
    }
}

/// No RomM at all: a game is told to open at once.
#[derive(Default)]
pub struct NoRomm {
    news: Vec<RommEvent>,
}

impl RommJobs for NoRomm {
    fn ask(&mut self, job: RommJob) {
        if let RommJob::Pull(game, ticket) = job {
            self.news.push(RommEvent::Ready {
                game,
                ticket,
                pulled: Pulled::Not(Unsynced::Unpaired),
            });
        }
    }

    fn news(&mut self) -> Vec<RommEvent> {
        std::mem::take(&mut self.news)
    }
}

pub type Opener = Box<dyn FnOnce(Sender<(i64, Value)>) -> Result<Arc<dyn Engine>, String> + Send>;

/// A call to Grout under way.
#[derive(Clone, PartialEq, Debug)]
enum Call {
    PairStart,
    PairWait,
    Watch,
    Main(Main),
}

/// The calls that run one at a time.
#[derive(Clone, PartialEq, Debug)]
enum Main {
    Refresh,
    /// With its ticket.
    Pull(Game, u64),
    /// With the number of its asking on the pending list.
    Push(Game, u64),
    Resolve(Game, Keep),
    Both(Game, bool),
    /// Fetches the game's box art as its label. It writes that one file, and no save.
    Cover(Game),
}

impl Main {
    /// The game whose save the call may write.
    fn writes(&self) -> Option<&Game> {
        match self {
            Main::Pull(g, _) | Main::Resolve(g, _) | Main::Both(g, _) => Some(g),
            Main::Push(..) | Main::Refresh | Main::Cover(_) => None,
        }
    }
}

/// A cover asked for and not begun yet.
struct CoverAsk {
    game: Game,
    /// Told whether the label is there, once that is known.
    told: Sender<bool>,
    /// When it is given up, if its turn has not come.
    until: Instant,
}

/// The cover being fetched.
struct Fetching {
    told: Sender<bool>,
    /// When it is stopped, if it is not back.
    until: Instant,
    /// It was stopped for taking too long.
    late: bool,
}

/// Counts a call that may write a save for as long as it runs, even should the worker fall over.
struct Out(Arc<AtomicUsize>);

impl Out {
    fn new(calls: &Arc<AtomicUsize>) -> Out {
        calls.fetch_add(1, Ordering::SeqCst);
        Out(calls.clone())
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Running {
    id: i64,
    call: Call,
    /// Its answer is no longer wanted.
    dropped: bool,
    /// To be cancelled, over and over until it returns: Grout forgets a cancel that reaches it
    /// before the call does.
    stop: bool,
}

pub enum Work {
    Job(RommJob),
    Event(i64, Value),
    Done(i64, Reply),
    /// Fetch RomM's box art of the game as its label, if it has none, and say on the sender
    /// whether a label is there now. Every asking is answered.
    Cover(Game, Sender<bool>),
}

/// What a call about one game came to.
enum Outcome {
    Fine,
    Conflict(String),
    Not(Unsynced),
    Unreachable,
    Busy,
    Unauthorized,
}

#[derive(Default)]
struct All {
    left: VecDeque<Game>,
    total: usize,
    migrate: bool,
}

pub struct Runner {
    root: PathBuf,
    pending: Arc<Pending>,
    opener: Option<Opener>,
    engine: Option<Arc<dyn Engine>>,
    back: Sender<Work>,
    tx: Sender<RommEvent>,
    next_id: i64,
    calls: Vec<Running>,
    out: Arc<AtomicUsize>,
    conf: Option<RommConf>,
    paired: bool,
    leaving: bool,
    /// A pairing asked for while the last one is still being left.
    pair_next: Option<RommConf>,
    online: bool,
    server: Option<bool>,
    /// The game open, or about to be.
    held: Option<Game>,
    pull: Option<(Game, u64)>,
    skipped: bool,
    resolves: VecDeque<(Game, Keep)>,
    /// A game the player was let delete over what is owed for it, and until when no call about
    /// it starts.
    going: Option<(Game, Instant)>,
    all: All,
    covers: VecDeque<CoverAsk>,
    cover: Option<Fetching>,
    /// Until when no cover is tried, after RomM could not be reached for one, or was too slow
    /// with it.
    cover_at: Option<Instant>,
    /// RomM's number for each game on the card that it knows, by system folder and then by the
    /// ROM's name without its ending, in small letters. Read from Grout's library when first
    /// wanted, and again once that library may have changed.
    ids: HashMap<&'static str, HashMap<String, i64>>,
    refresh_wanted: bool,
    /// Games Grout did not know, waiting for the card to be scanned again.
    unknown: HashSet<Game>,
    /// Those the last scan was meant to find.
    scanned: HashSet<Game>,
    /// The game whose pull waits for the card to be scanned again, Grout not having known it.
    scan_for: Option<Game>,
    /// Games whose pull has waited for a scan since the boot. None waits for a second: a game
    /// RomM does not have would be held up at every opening.
    sought: HashSet<Game>,
    watch_at: Option<Instant>,
    refresh_at: Option<Instant>,
    push_at: Option<Instant>,
    game_at: HashMap<Game, Instant>,
    issues: BTreeMap<String, Issue>,
    shown: Vec<Issue>,
}

fn device_name() -> String {
    match omega_power::baseos_release().and_then(|r| r.model) {
        Some(model) => format!("omega-zero on {model}"),
        None => "omega-zero".to_string(),
    }
}

fn due(at: Option<Instant>, now: Instant) -> bool {
    at.is_none_or(|at| now >= at)
}

fn outcome_of(reply: &Reply) -> Outcome {
    let report = match reply {
        Ok(report) => report,
        Err(e) => {
            return match e.code.as_str() {
                "server_unreachable" | "rate_limited" => Outcome::Unreachable,
                "busy" => Outcome::Busy,
                "unauthorized" | "not_configured" => Outcome::Unauthorized,
                "cancelled" => Outcome::Not(Unsynced::Skipped),
                _ => Outcome::Not(Unsynced::Failed),
            }
        }
    };
    // Grout keeps the action it set out on when it ends some other way, so how it ended is
    // looked at first
    let line = &report["lines"][0];
    let reason = line["reason"].as_str().unwrap_or("");
    match line["outcome"].as_str() {
        Some("recorded") => Outcome::Conflict(reason.to_string()),
        Some("done" | "deferred") => Outcome::Fine,
        Some("skipped") if line["action"] == "nothing" => Outcome::Fine,
        Some("skipped") => match reason {
            "untracked" => Outcome::Not(Unsynced::NotInRomm),
            "skip-legacy-saves" => Outcome::Not(Unsynced::OldSave),
            _ => Outcome::Not(Unsynced::Failed),
        },
        _ => Outcome::Not(Unsynced::Failed),
    }
}

fn log_report(what: &str, game: &Game, reply: &Reply) {
    match reply {
        Ok(report) => {
            let line = &report["lines"][0];
            eprintln!(
                "omega-zero: romm: {what} {}: {} {} {}",
                game.key(),
                line["reason"].as_str().unwrap_or("no report"),
                line["outcome"].as_str().unwrap_or(""),
                line["error"].as_str().unwrap_or("")
            );
        }
        Err(e) => eprintln!("omega-zero: romm: {what} {}: {e}", game.key()),
    }
}

impl Runner {
    pub fn new(
        root: PathBuf,
        pending: Arc<Pending>,
        opener: Opener,
        back: Sender<Work>,
        tx: Sender<RommEvent>,
    ) -> Runner {
        Runner {
            root,
            pending,
            opener: Some(opener),
            engine: None,
            back,
            tx,
            next_id: 0,
            calls: Vec::new(),
            out: Arc::default(),
            conf: None,
            paired: false,
            leaving: false,
            pair_next: None,
            online: false,
            server: None,
            held: None,
            pull: None,
            skipped: false,
            resolves: VecDeque::new(),
            going: None,
            all: All::default(),
            covers: VecDeque::new(),
            cover: None,
            cover_at: None,
            ids: HashMap::new(),
            refresh_wanted: false,
            unknown: HashSet::new(),
            scanned: HashSet::new(),
            scan_for: None,
            sought: HashSet::new(),
            watch_at: None,
            refresh_at: None,
            push_at: None,
            game_at: HashMap::new(),
            issues: BTreeMap::new(),
            shown: Vec::new(),
        }
    }

    pub fn work(&mut self, work: Work) {
        match work {
            Work::Job(job) => self.job(job),
            Work::Event(id, event) => self.event(id, &event),
            Work::Done(id, reply) => self.done(id, reply),
            Work::Cover(game, told) => self.covers.push_back(CoverAsk {
                game,
                told,
                until: Instant::now() + COVER_WAIT,
            }),
        }
        self.tick(Instant::now());
    }

    /// Starts whatever is owed and may run now.
    pub fn tick(&mut self, now: Instant) {
        if let Some(engine) = &self.engine {
            for running in self.calls.iter().filter(|r| r.stop) {
                engine.cancel(running.id);
            }
        }
        self.watch(now);
        self.advance(now);
    }

    /// How soon `tick` is wanted if no work comes before, if it is.
    pub fn wait(&self) -> Option<Duration> {
        if self.calls.iter().any(|r| r.stop) {
            return Some(STOPPING);
        }
        let owed = self.refresh_wanted
            || !self.pending.is_empty()
            || !self.all.left.is_empty()
            || !self.covers.is_empty()
            || self.cover.is_some()
            || (self.held.is_none() && self.watching().is_none());
        (self.paired && self.online && owed).then_some(BUSY)
    }

    fn emit(&self, event: RommEvent) {
        let _ = self.tx.send(event);
    }

    // Grout is loaded when it is first needed, and so never on a console that is not paired: its
    // runtime takes over some of the process's signals.
    fn engine(&mut self) -> Option<Arc<dyn Engine>> {
        if let Some(opener) = self.opener.take() {
            let (events, rx) = channel::<(i64, Value)>();
            let back = self.back.clone();
            std::thread::spawn(move || {
                for (id, event) in rx {
                    if back.send(Work::Event(id, event)).is_err() {
                        return;
                    }
                }
            });
            match opener(events) {
                Ok(engine) => self.engine = Some(engine),
                Err(e) => eprintln!("omega-zero: romm: {e}"),
            }
        }
        if self.engine.is_none() {
            self.emit(RommEvent::NoLibrary);
        }
        self.engine.clone()
    }

    /// A call that stays on the card, and so is back at once.
    fn quick(&mut self, method: &str, args: Value) -> Reply {
        let engine = self
            .engine()
            .ok_or_else(|| GroutError::new("internal", "no library"))?;
        self.next_id += 1;
        engine.call(self.next_id, method, &args)
    }

    fn spawn(&mut self, call: Call, method: &'static str, args: Value) -> bool {
        let Some(engine) = self.engine() else {
            return false;
        };
        self.next_id += 1;
        let id = self.next_id;
        let writes = matches!(&call, Call::Main(main) if main.writes().is_some());
        let out = writes.then(|| Out::new(&self.out));
        self.calls.push(Running {
            id,
            call,
            dropped: false,
            stop: false,
        });
        let back = self.back.clone();
        std::thread::spawn(move || {
            let reply = engine.call(id, method, &args);
            drop(out);
            let _ = back.send(Work::Done(id, reply));
        });
        true
    }

    /// Cancels every call `which` names, now and at each tick. They stay on the books until
    /// each has returned.
    fn cancel(&mut self, which: impl Fn(&Call) -> bool) {
        for running in self.calls.iter_mut().filter(|r| which(&r.call)) {
            running.dropped = true;
            running.stop = true;
        }
    }

    fn main(&self) -> Option<&Main> {
        self.calls.iter().find_map(|r| match &r.call {
            Call::Main(main) => Some(main),
            _ => None,
        })
    }

    fn watching(&self) -> Option<i64> {
        self.calls
            .iter()
            .find(|r| r.call == Call::Watch)
            .map(|r| r.id)
    }

    fn job(&mut self, job: RommJob) {
        match job {
            RommJob::Start(conf) => self.start(conf),
            RommJob::Online(up) => self.network(up),
            RommJob::Pair(conf) => self.pair(conf),
            RommJob::CancelPair => {
                self.pair_next = None;
                self.cancel(|c| matches!(c, Call::PairStart | Call::PairWait));
            }
            RommJob::Disconnect => self.disconnect(),
            RommJob::Hold(game) => self.hold(game),
            RommJob::Pull(game, ticket) => {
                self.hold(game.clone());
                self.pull = Some((game, ticket));
                self.skipped = false;
            }
            RommJob::Skip => self.skip(),
            RommJob::Push(game) => {
                self.game_at.remove(&game);
                self.pending.add(&game);
                self.stop_cover();
            }
            RommJob::Free => {
                self.held = None;
                self.pull = None;
            }
            RommJob::Resolve(game, keep) => {
                self.stop_cover();
                self.resolves.push_back((game, keep));
                if !self.paired || !self.online {
                    self.refuse_resolves(|_| true);
                }
            }
            RommJob::SyncAll { migrate } => self.sync_all(migrate),
            RommJob::StopAll => self.stop_all(),
            RommJob::Remove {
                game,
                ticket,
                paired,
                aside,
            } => {
                let mut needed = self.needed(&game, paired);
                // the player was given this very reason, and chose to delete the game over it
                if needed.is_some_and(Needed::anyway) && needed == aside {
                    eprintln!("omega-zero: romm: delete anyway: {}", game.key());
                    self.going = Some((game.clone(), Instant::now() + GOING));
                    needed = None;
                }
                self.emit(RommEvent::Removable {
                    game,
                    ticket,
                    needed,
                });
            }
            RommJob::Removed(game) => self.forget(&game),
        }
    }

    /// Why `game`'s ROM has to stay on the card for now, if it has to. `paired` is the app's
    /// word that the console holds a pairing.
    fn needed(&self, game: &Game, paired: bool) -> Option<Needed> {
        let about = |main: &Main| match main {
            // the label it fetches is kept when its game is deleted
            Main::Refresh | Main::Cover(_) => false,
            Main::Pull(g, _) | Main::Push(g, _) | Main::Resolve(g, _) | Main::Both(g, _) => {
                g == game
            }
        };
        // one told to stop is still there until it has returned
        let running = self
            .calls
            .iter()
            .any(|r| matches!(&r.call, Call::Main(main) if about(main)));
        let waiting = self.held.as_ref() == Some(game)
            || self.pull.as_ref().is_some_and(|(g, _)| g == game)
            || self.resolves.iter().any(|(g, _)| g == game);
        if running || waiting {
            return Some(Needed::Busy);
        }
        // a save that never syncs is owed to nobody, and with no pairing there is nobody to owe
        let syncs = game.runtime(&self.root).is_some();
        // the app's pairing is one Grout did not take up, so nothing here tells what is owed
        if syncs && paired && !self.paired {
            return Some(Needed::Unknown);
        }
        let conflict = self
            .issues
            .get(&game.key())
            .is_some_and(|i| matches!(i.trouble, Trouble::Conflict(_)));
        if conflict {
            return Some(Needed::Conflict);
        }
        let owed = syncs && self.paired;
        let listed = owed && self.pending.all().iter().any(|(g, _)| g == game);
        // a sync of every game stalls while there is no network, with nothing under way
        let unsent = listed || self.all.left.contains(game);
        unsent.then_some(Needed::Unsent)
    }

    /// Whether `game` is one the player was let delete a moment ago, its ROM going or gone.
    fn going(&self, game: &Game, now: Instant) -> bool {
        let still = |(g, until): &(Game, Instant)| g == game && now < *until;
        self.going.as_ref().is_some_and(still)
    }

    /// Drops all that is kept about `game`, whose ROM has left the card: nothing is left to
    /// start a call about it, and a save that waited to be sent, or for its turn in a sync of
    /// every game, is not sent without its ROM.
    fn forget(&mut self, game: &Game) {
        self.unknown.remove(game);
        self.scanned.remove(game);
        self.sought.remove(game);
        self.game_at.remove(game);
        self.going.take_if(|(g, _)| g == game);
        let listed = self.pending.all().into_iter().find(|(g, _)| g == game);
        if let Some((_, asking)) = listed {
            self.pending.sent(game, asking);
        }
        self.issue(game, None);
        let waited = self.all.left.len();
        self.all.left.retain(|g| g != game);
        // a game being synced says how far the sync of every game is, or ends it, once done
        let both = |r: &Running| matches!(r.call, Call::Main(Main::Both(..)));
        if self.all.left.len() == waited || self.calls.iter().any(both) {
            return;
        }
        match self.all.left.is_empty() {
            true => self.end_all(),
            false => self.progress(),
        }
    }

    /// Gives up the conflicts waiting to be settled that `which` names. One settled later than
    /// it was asked for could replace the save of a game opened since.
    fn refuse_resolves(&mut self, which: impl Fn(&Game) -> bool) {
        let (refused, kept) = std::mem::take(&mut self.resolves)
            .into_iter()
            .partition(|(game, _)| which(game));
        self.resolves = kept;
        for (game, _) in refused {
            self.emit(RommEvent::Resolved { game, ok: false });
        }
    }

    fn start(&mut self, conf: RommConf) {
        if !conf.paired() || !self.set_up(&conf) {
            return;
        }
        if !self.paired {
            return self.unpair();
        }
        self.refresh_wanted = true;
        self.check_conflicts();
    }

    /// Points Grout at the server, and finds whether it holds a key to it.
    fn set_up(&mut self, conf: &RommConf) -> bool {
        if self.conf.as_ref() == Some(conf) {
            return true;
        }
        let host = json!({
            "root_uri": conf.origin(),
            "insecure_skip_verify": conf.self_signed,
        });
        if let Err(e) = self.quick("settings.set_host", host) {
            eprintln!("omega-zero: romm: set host: {e}");
            return false;
        }
        let settings = json!({ "download_art": false, "api_timeout": API_TIMEOUT });
        if let Err(e) = self.quick("settings.update", settings) {
            eprintln!("omega-zero: romm: settings: {e}");
        }
        let settings = match self.quick("settings.get", json!({})) {
            Ok(settings) => settings,
            Err(e) => {
                eprintln!("omega-zero: romm: settings: {e}");
                return false;
            }
        };
        let host = &settings["hosts"][0];
        self.paired = host["has_token"] == true
            && host["device_id"].as_str().is_some_and(|id| !id.is_empty());
        self.conf = Some(conf.clone());
        true
    }

    fn network(&mut self, up: bool) {
        if self.online == up {
            return;
        }
        self.online = up;
        self.server = None;
        match up {
            true => {
                self.watch_at = None;
                self.refresh_at = None;
                self.push_at = None;
                self.cover_at = None;
            }
            false => {
                self.cancel(|c| matches!(c, Call::Watch));
                self.stop_cover();
                self.refuse_resolves(|_| true);
            }
        }
    }

    fn reached(&mut self, up: bool) {
        if self.server.replace(up) != Some(up) {
            self.emit(RommEvent::Server(up));
            if up {
                self.push_at = None;
                self.refresh_at = None;
            }
        }
    }

    fn pair(&mut self, conf: RommConf) {
        if self.leaving {
            self.pair_next = Some(conf);
            return;
        }
        self.cancel(|c| matches!(c, Call::PairStart | Call::PairWait));
        let args = json!({ "device_name": device_name() });
        if !self.set_up(&conf) || !self.spawn(Call::PairStart, "auth.pair_start", args) {
            self.emit(RommEvent::PairFailed(PairFail::Failed));
        }
    }

    fn disconnect(&mut self) {
        self.leaving = true;
        self.pair_next = None;
        self.paired = false;
        self.cancel(|_| true);
        self.leave();
    }

    /// Forgets the key once nothing is using it.
    fn leave(&mut self) {
        if !self.leaving || !self.calls.is_empty() {
            return;
        }
        self.leaving = false;
        if self.engine.is_some() {
            if let Err(e) = self.quick("auth.logout", json!({})) {
                eprintln!("omega-zero: romm: logout: {e}");
            }
        }
        self.unpair();
        if let Some(conf) = self.pair_next.take() {
            self.pair(conf);
        }
    }

    fn unpair(&mut self) {
        self.cancel(|c| matches!(c, Call::Watch));
        self.paired = false;
        self.conf = None;
        self.server = None;
        self.refresh_wanted = false;
        self.unknown.clear();
        self.scanned.clear();
        self.sought.clear();
        self.ids.clear();
        self.issues.clear();
        self.publish();
        self.end_all();
        self.refuse_resolves(|_| true);
        self.emit(RommEvent::Unpaired);
    }

    /// A game opens: nothing that could write a save, or keep the card busy, goes on beside it.
    fn hold(&mut self, game: Game) {
        self.held = Some(game);
        self.cancel(|c| matches!(c, Call::Watch));
        self.stop_cover();
    }

    /// Stops the cover being fetched, for a save that has a call to make: whoever asked for the
    /// picture is told there is none once the call is back.
    fn stop_cover(&mut self) {
        self.cancel(|c| matches!(c, Call::Main(Main::Cover(_))));
    }

    fn skip(&mut self) {
        self.skipped = true;
        let held = self.held.clone();
        self.refuse_resolves(|g| Some(g) == held.as_ref());
        // the scan the game waited for is not to go on beside it: it is owed again after it
        let scan = self.scan_for.is_some();
        for running in &mut self.calls {
            let Call::Main(main) = &running.call else {
                continue;
            };
            let writes = self.held.is_some() && main.writes() == self.held.as_ref();
            if writes || (scan && *main == Main::Refresh) {
                running.stop = true;
            }
        }
    }

    fn ready(&mut self, game: Game, ticket: u64, mut pulled: Pulled) {
        // a state an earlier call could not move is still in the way, whatever this one did
        if pull::settle(&self.root, &game).is_err() {
            pulled = Pulled::New { settled: false };
        }
        if pulled == Pulled::Not(Unsynced::Skipped) {
            self.unsynced(&game, Trouble::NotPulled);
        }
        // one with another pull behind it was chosen since, and goes ahead of that pull
        if self.held.as_ref() == Some(&game) && self.pull.is_none() {
            self.refuse_resolves(|g| *g == game);
        }
        self.emit(RommEvent::Ready {
            game,
            ticket,
            pulled,
        });
    }

    fn sync_all(&mut self, migrate: bool) {
        let carts = scan(&self.root).unwrap_or_default();
        let games: VecDeque<Game> = carts
            .iter()
            .filter_map(|c| Game::new(c.platform, &c.rom))
            .filter(|g| g.runtime(&self.root).is_some())
            .collect();
        self.all = All {
            total: games.len(),
            left: games,
            migrate,
        };
        self.stop_cover();
        // a ROM put on the card by hand since the last scan would otherwise be unknown
        self.refresh_wanted = true;
        self.refresh_at = None;
        if !self.paired || self.all.total == 0 {
            return self.end_all();
        }
        self.progress();
    }

    fn stop_all(&mut self) {
        self.cancel(|c| matches!(c, Call::Main(Main::Both(..))));
        self.end_all();
    }

    fn end_all(&mut self) {
        let total = self.all.total;
        self.all = All::default();
        if total > 0 {
            self.emit(RommEvent::Progress { done: total, total });
        }
    }

    fn progress(&mut self) {
        let total = self.all.total;
        if total > 0 {
            let done = total - self.all.left.len();
            self.emit(RommEvent::Progress { done, total });
        }
    }

    fn watch(&mut self, now: Instant) {
        let may = self.paired && self.online && self.held.is_none() && due(self.watch_at, now);
        if may && self.watching().is_none() {
            self.watch_at = None;
            self.spawn(Call::Watch, "installs.watch", json!({ "mode": "live" }));
        }
    }

    fn advance(&mut self, now: Instant) {
        let writing = self.main().and_then(Main::writes);
        // a call from before may still be writing the save of the game that waits
        if self.pull.as_ref().is_some_and(|(g, _)| writing != Some(g)) {
            let why = match () {
                () if !self.paired => Some(Unsynced::Unpaired),
                () if !self.online => Some(Unsynced::Offline),
                () if self.skipped => Some(Unsynced::Skipped),
                () => None,
            };
            if let Some(why) = why {
                if let Some((game, ticket)) = self.pull.take() {
                    self.ready(game, ticket, Pulled::Not(why));
                }
            }
        }
        // a cover that has had its time gives the turn back
        let late = self.cover.as_mut().is_some_and(|fetching| {
            fetching.late |= now >= fetching.until;
            fetching.late
        });
        if late {
            self.stop_cover();
        }
        // a cover is not worth a wait: whoever asked goes on without it, and asks again at the
        // next sync of labels
        let may = self.paired && self.online && self.held.is_none() && due(self.cover_at, now);
        self.refuse_covers(|ask| !may || now >= ask.until);
        while self.paired && self.online && self.main().is_none() {
            let Some(main) = self.choose(now) else {
                return;
            };
            self.begin(main);
        }
    }

    /// Answers the covers waiting their turn that `which` names: they are not fetched.
    fn refuse_covers(&mut self, which: impl Fn(&CoverAsk) -> bool) {
        let (refused, kept) = std::mem::take(&mut self.covers)
            .into_iter()
            .partition(|ask| which(ask));
        self.covers = kept;
        for ask in refused {
            let _ = ask.told.send(false);
        }
    }

    /// Answers whoever asked for the cover that was being fetched.
    fn cover_told(&mut self, there: bool) {
        if let Some(fetching) = self.cover.take() {
            let _ = fetching.told.send(there);
        }
    }

    fn choose(&mut self, now: Instant) -> Option<Main> {
        if let Some((game, keep)) = self.resolves.pop_front() {
            return Some(Main::Resolve(game, keep));
        }
        // a pull Grout did not know the game of is asked again once the card has been scanned,
        // which no game is open to be disturbed by yet
        let waits = |(game, _): &(Game, u64)| self.scan_for.as_ref() == Some(game);
        if self.pull.as_ref().is_some_and(waits) && self.refresh_wanted && due(self.refresh_at, now)
        {
            return Some(Main::Refresh);
        }
        // the scan is done, or failed and is not to be tried yet, or the game no longer waits:
        // the pull says what it can
        self.scan_for = None;
        if let Some((game, ticket)) = self.pull.take() {
            return Some(Main::Pull(game, ticket));
        }
        if due(self.push_at, now) {
            let push = self.pending.all().into_iter().find(|(g, _)| {
                !self.unknown.contains(g)
                    && !self.going(g, now)
                    && due(self.game_at.get(g).copied(), now)
            });
            if let Some((game, asking)) = push {
                return Some(Main::Push(game, asking));
            }
        }
        if self.held.is_some() {
            return None;
        }
        if self.refresh_wanted && due(self.refresh_at, now) {
            return Some(Main::Refresh);
        }
        // Grout's library is not to be gone by until it is read again: after a change of
        // server it holds the last one's games, by numbers that are other games' on this one
        if self.refresh_wanted {
            return None;
        }
        // before the next game of a sync of every game, which would keep every cover waiting
        // until it is given up: the sync of labels asks for one at a time
        if let Some(ask) = self.covers.pop_front() {
            self.cover = Some(Fetching {
                told: ask.told,
                until: now + COVER_RUN,
                late: false,
            });
            return Some(Main::Cover(ask.game));
        }
        if due(self.push_at, now) {
            // one that is going keeps its turn, for `forget` to take from it
            let next = self.all.left.iter().position(|g| !self.going(g, now))?;
            let game = self.all.left.remove(next)?;
            return Some(Main::Both(game, self.all.migrate));
        }
        None
    }

    /// Starts `main`, or answers for it at once when it cannot be.
    fn begin(&mut self, main: Main) {
        let (method, mut args, game) = match &main {
            Main::Refresh => {
                self.refresh_wanted = false;
                self.scanned = std::mem::take(&mut self.unknown);
                let args = json!({ "full": false, "scan": true });
                if !self.spawn(Call::Main(main), "library.refresh", args) {
                    self.paired = false;
                }
                return;
            }
            Main::Cover(game) => {
                let Some(id) = self.rom_id(game) else {
                    return self.cover_told(false);
                };
                if !self.spawn(Call::Main(main), "fetch.art", json!({ "game_id": id })) {
                    self.paired = false;
                    self.cover_told(false);
                }
                return;
            }
            Main::Pull(g, _) => ("sync.run", json!({ "phase": "pre", "source": "launch" }), g),
            Main::Push(g, _) => (
                "sync.run",
                json!({ "phase": "post", "source": "launch" }),
                g,
            ),
            Main::Both(g, migrate) => (
                "sync.run",
                json!({ "phase": "all", "source": "ui", "migrate": migrate }),
                g,
            ),
            Main::Resolve(g, keep) => {
                let choice = match keep {
                    Keep::Card => "keep_local",
                    Keep::Romm => "keep_server",
                };
                (
                    "sync.resolve",
                    json!({ "choice": choice, "source": "ui" }),
                    g,
                )
            }
        };
        let game = game.clone();
        let Some(runtime) = game.runtime(&self.root) else {
            return self.settled(main, Outcome::Not(Unsynced::Unsupported), None);
        };
        let native = runtime.get("emulator").is_none();
        let ready = pull::name_sav(&self.root, &game, native).and_then(|()| match main.writes() {
            Some(game) => pull::begin(&self.root, game),
            None => Ok(()),
        });
        if let Err(e) = ready {
            eprintln!("omega-zero: romm: {}: {e}", game.key());
            return self.settled(main, Outcome::Not(Unsynced::Failed), None);
        }
        let rom = game.rom(&self.root).to_string_lossy().into_owned();
        args["games"] = json!({ rom.clone(): runtime });
        args["rom_path"] = json!(rom);
        if !self.spawn(Call::Main(main.clone()), method, args) {
            self.paired = false;
            self.settled(main, Outcome::Not(Unsynced::Unpaired), None);
        }
    }

    fn done(&mut self, id: i64, reply: Reply) {
        let Some(at) = self.calls.iter().position(|r| r.id == id) else {
            return;
        };
        let Running { call, dropped, .. } = self.calls.remove(at);
        match call {
            Call::Main(main) => self.main_done(main, reply, dropped),
            _ if dropped => {}
            Call::PairStart => self.pair_started(reply),
            Call::PairWait => self.pair_waited(reply),
            Call::Watch => self.watch_ended(reply),
        }
        self.leave();
    }

    fn main_done(&mut self, main: Main, reply: Reply, dropped: bool) {
        let what = match &main {
            Main::Refresh => return self.refreshed(reply, dropped),
            Main::Cover(game) => return self.covered(&game.clone(), reply),
            Main::Pull(..) => "pull",
            Main::Push(..) => "push",
            Main::Resolve(..) => "resolve",
            Main::Both(..) => "sync",
        };
        if let Main::Pull(game, _)
        | Main::Push(game, _)
        | Main::Resolve(game, _)
        | Main::Both(game, _) = &main
        {
            log_report(what, game, &reply);
        }
        // whatever the call says came of it, the save on the card is what counts
        let replaced = main
            .writes()
            .and_then(|game| match pull::settle(&self.root, game) {
                Ok(changed) => changed.then_some(true),
                Err(e) => {
                    eprintln!("omega-zero: romm: could not move a resume state aside: {e}");
                    Some(false)
                }
            });
        let mut outcome = outcome_of(&reply);
        if let (Outcome::Fine, Ok(report)) = (&outcome, &reply) {
            if self.elsewhere(&main, report) {
                outcome = Outcome::Not(Unsynced::Failed);
            }
        }
        match &outcome {
            Outcome::Unreachable => self.reached(false),
            Outcome::Busy | Outcome::Not(Unsynced::Skipped) => {}
            _ => self.reached(true),
        }
        let lost = matches!(outcome, Outcome::Unauthorized);
        self.settled(main, outcome, replaced);
        if lost && !dropped {
            self.unpair();
        }
    }

    /// Grout read a save kept as the core writes it under another name than omega-zero's, as it
    /// does when another file in the folder makes it think saves are named that way there.
    fn elsewhere(&self, main: &Main, report: &Value) -> bool {
        let game = match main {
            Main::Refresh | Main::Cover(_) => return false,
            Main::Pull(g, _) | Main::Push(g, _) | Main::Resolve(g, _) | Main::Both(g, _) => g,
        };
        let line = &report["lines"][0];
        let path = Path::new(line["save_path"].as_str().unwrap_or(""));
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let wrong = line["format"] == "native"
            && !name.eq_ignore_ascii_case(&format!("{}.sav", game.stem()));
        if wrong {
            eprintln!(
                "omega-zero: romm: Grout looked for {}'s save as {name}",
                game.key()
            );
        }
        wrong
    }

    /// Books what came of `main`, and tells whoever waits for it. `replaced` is there when the
    /// save on the card changed, and says whether the resume state is out of its way.
    fn settled(&mut self, main: Main, outcome: Outcome, replaced: Option<bool>) {
        let now = Instant::now();
        let game = match &main {
            Main::Refresh | Main::Cover(_) => return,
            Main::Pull(g, _) | Main::Push(g, _) | Main::Resolve(g, _) | Main::Both(g, _) => {
                g.clone()
            }
        };
        let unknown = matches!(outcome, Outcome::Not(Unsynced::NotInRomm));
        // the card was scanned just before every game on it is synced
        let scanned = self.scanned.contains(&game) || matches!(main, Main::Both(..));
        let scan_first = unknown && !scanned;
        if scan_first {
            self.unknown.insert(game.clone());
            self.refresh_wanted = true;
        }
        match &outcome {
            Outcome::Fine => self.issue(&game, None),
            Outcome::Not(Unsynced::NotInRomm) if !scan_first => {
                self.issue(&game, Some(Trouble::NotInRomm));
                // it may be added to RomM later on
                self.scanned.remove(&game);
            }
            Outcome::Not(Unsynced::OldSave) => self.issue(&game, Some(Trouble::OldSave)),
            _ => {}
        }
        // a choice that failed may leave the conflict as it was, or find it gone
        if matches!(outcome, Outcome::Fine | Outcome::Conflict(_))
            || matches!(main, Main::Resolve(..))
        {
            self.check_conflicts();
        }
        if matches!(outcome, Outcome::Not(Unsynced::Failed)) {
            self.unsynced(&game, Trouble::SyncFailed);
        }
        match main {
            Main::Refresh | Main::Cover(_) => {}
            // the game waits for the scan that may find it, and its pull is asked again then
            Main::Pull(game, ticket)
                if scan_first
                    && replaced.is_none()
                    && !self.skipped
                    && self.online
                    && self.pull.is_none()
                    && self.held.as_ref() == Some(&game)
                    && due(self.refresh_at, now)
                    && self.sought.insert(game.clone()) =>
            {
                self.scan_for = Some(game.clone());
                self.pull = Some((game, ticket));
            }
            Main::Pull(game, ticket) => {
                let pulled = match (outcome, replaced) {
                    (_, Some(settled)) => Pulled::New { settled },
                    (Outcome::Fine, _) => Pulled::Same,
                    (Outcome::Conflict(why), _) => Pulled::Conflict(why),
                    _ if self.skipped => Pulled::Not(Unsynced::Skipped),
                    (Outcome::Not(why), _) => Pulled::Not(why),
                    (Outcome::Unreachable, _) => Pulled::Not(Unsynced::Offline),
                    (Outcome::Busy, _) => Pulled::Not(Unsynced::Failed),
                    (Outcome::Unauthorized, _) => Pulled::Not(Unsynced::Unpaired),
                };
                self.ready(game, ticket, pulled);
            }
            Main::Push(game, asking) => match outcome {
                Outcome::Fine | Outcome::Conflict(_) => self.pending.sent(&game, asking),
                Outcome::Not(Unsynced::NotInRomm) if scan_first => {}
                // nothing more to be done for these by asking again
                Outcome::Not(Unsynced::NotInRomm | Unsynced::OldSave | Unsynced::Unsupported) => {
                    self.pending.sent(&game, asking);
                }
                Outcome::Not(_) => {
                    self.game_at.insert(game, now + BACK_OFF);
                }
                Outcome::Unreachable => self.push_at = Some(now + RETRY),
                Outcome::Busy => self.push_at = Some(now + BUSY),
                Outcome::Unauthorized => {}
            },
            Main::Resolve(game, _) => {
                let ok = matches!(outcome, Outcome::Fine);
                self.emit(RommEvent::Resolved { game, ok });
            }
            Main::Both(game, _) => {
                let again = match outcome {
                    Outcome::Unreachable => Some(RETRY),
                    Outcome::Busy => Some(BUSY),
                    _ => None,
                };
                if self.all.total == 0 {
                    return;
                }
                match again {
                    // cancelled for a game that opens: its turn comes again after it
                    _ if matches!(outcome, Outcome::Not(Unsynced::Skipped)) => {
                        self.all.left.push_front(game);
                    }
                    Some(wait) => {
                        self.push_at = Some(now + wait);
                        self.all.left.push_front(game);
                    }
                    None if self.all.left.is_empty() => self.end_all(),
                    None => self.progress(),
                }
            }
        }
    }

    fn refreshed(&mut self, reply: Reply, dropped: bool) {
        let now = Instant::now();
        match reply {
            Ok(done) => {
                eprintln!(
                    "omega-zero: romm: refresh: {} games, {} matched on the card",
                    done["refresh"]["games"], done["scan"]["matched"]
                );
                self.reached(true);
                self.server_issue("refresh", None);
                self.ids.clear();
                if self.paired && self.map_platforms() {
                    self.unknown.extend(std::mem::take(&mut self.scanned));
                    self.refresh_wanted = true;
                }
                self.check_conflicts();
            }
            Err(e) => {
                self.unknown.extend(std::mem::take(&mut self.scanned));
                if dropped || !self.paired {
                    return;
                }
                eprintln!("omega-zero: romm: refresh: {e}");
                self.refresh_wanted = true;
                match e.code.as_str() {
                    "unauthorized" | "not_configured" => self.unpair(),
                    "busy" => self.refresh_at = Some(now + BUSY),
                    // stopped for a game that opened: it has its turn once the game is out
                    "cancelled" => {}
                    "server_unreachable" | "rate_limited" => {
                        self.reached(false);
                        self.refresh_at = Some(now + RETRY);
                    }
                    _ => {
                        self.refresh_at = Some(now + BACK_OFF);
                        self.server_issue("refresh", Some(Trouble::RefreshFailed));
                    }
                }
            }
        }
    }

    /// Turns on the systems whose games sync, under the folder names the server gives them, and
    /// says whether any was off: its games are fetched by the next refresh only.
    fn map_platforms(&mut self) -> bool {
        let platforms = match self.quick("library.platforms", json!({ "all": true })) {
            Ok(platforms) => platforms,
            Err(e) => {
                eprintln!("omega-zero: romm: platforms: {e}");
                return false;
            }
        };
        let mut mapped = false;
        for platform in platforms.as_array().into_iter().flatten() {
            let slug = platform["slug"].as_str().unwrap_or("");
            if platform["enabled"] == true || !SLUGS.contains(&slug) {
                continue;
            }
            let mapping = json!({
                "fs_slug": platform["fs_slug"],
                "slug": slug,
                "relative_path": "",
                "enabled": true,
            });
            match self.quick("settings.set_directory_mapping", mapping) {
                Ok(_) => mapped = true,
                Err(e) => {
                    eprintln!("omega-zero: romm: mapping {slug}: {e}");
                    if e.is("busy") {
                        self.refresh_at = Some(Instant::now() + BUSY);
                        mapped = true;
                    }
                }
            }
        }
        mapped
    }

    /// RomM's number for `game`, if Grout's library has the game as one on the card.
    fn rom_id(&mut self, game: &Game) -> Option<i64> {
        if !self.ids.contains_key(game.folder) {
            let ids = self.read_ids(game.folder)?;
            self.ids.insert(game.folder, ids);
        }
        let ids = self.ids.get(game.folder)?;
        ids.get(&game.stem().to_lowercase()).copied()
    }

    /// Reads from Grout's library the games it has found in `folder`, each under the name of its
    /// file there without the ending: the name Grout gives the art it fetches for the game, and
    /// the one a label is kept by. A game with more files than one on the card goes by the
    /// first of them by name, as it does to Grout. Nothing when the library cannot be read.
    fn read_ids(&mut self, folder: &str) -> Option<HashMap<String, i64>> {
        let said = |what: &str, e: GroutError| eprintln!("omega-zero: romm: {what}: {e}");
        let platforms = self
            .quick("library.platforms", json!({ "all": true }))
            .map_err(|e| said("platforms", e))
            .ok()?;
        let here = |platform: &&Value| {
            let dirs = platform["rom_dirs"].as_array().into_iter().flatten();
            let named = |dir: &Value| {
                let name = Path::new(dir.as_str().unwrap_or("")).file_name();
                name.is_some_and(|name| name == folder)
            };
            platform["enabled"] == true && dirs.into_iter().any(named)
        };
        let mut ids = HashMap::new();
        for platform in platforms.as_array().into_iter().flatten().filter(here) {
            let games = self
                .quick("library.games", json!({ "platform_id": platform["id"] }))
                .map_err(|e| said("games", e))
                .ok()?;
            for game in games["games"].as_array().into_iter().flatten() {
                let Some(id) = game["id"].as_i64() else {
                    continue;
                };
                if game["state"] == "not_downloaded" {
                    continue;
                }
                let files = self
                    .quick("library.game_files", json!({ "game_id": id }))
                    .map_err(|e| said("game files", e))
                    .ok()?;
                let first = files
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|file| file["on_card"] == true)
                    .filter_map(|file| file["file_name"].as_str())
                    .min_by_key(|name| name.to_lowercase());
                let stem = first.and_then(|name| Path::new(name).file_stem());
                if let Some(stem) = stem.and_then(|stem| stem.to_str()) {
                    ids.entry(stem.to_lowercase()).or_insert(id);
                }
            }
        }
        Some(ids)
    }

    /// What came of fetching `game`'s box art: whoever asked is told whether its label is there.
    fn covered(&mut self, game: &Game, reply: Reply) {
        let label = label_path(&self.root, game.platform(), game.stem());
        let now = Instant::now();
        let mut ours = false;
        match &reply {
            Ok(done) => {
                for file in done["written"].as_array().into_iter().flatten() {
                    let path = file["path"].as_str().unwrap_or("");
                    if same_path(Path::new(path), &label) {
                        ours = true;
                    } else {
                        eprintln!("omega-zero: romm: cover of {} went to {path}", game.key());
                    }
                }
                let failed = done["failed"].as_array().is_some_and(|f| !f.is_empty());
                if failed {
                    eprintln!("omega-zero: romm: cover of {} did not come", game.key());
                }
            }
            Err(e) => {
                eprintln!("omega-zero: romm: cover of {}: {e}", game.key());
                if matches!(e.code.as_str(), "server_unreachable" | "rate_limited") {
                    self.cover_at = Some(now + RETRY);
                }
            }
        }
        // the next cart's would as likely be as slow, and each holds up all that waits its turn
        if self.cover.as_ref().is_some_and(|fetching| fetching.late) {
            self.cover_at = Some(now + RETRY);
        }
        // whatever the call says: one told to stop may have written the picture just before
        let there = std::fs::read(&label).is_ok_and(|png| is_png(&png));
        // what Grout wrote this moment and the shelf cannot draw would stay in the way of a
        // label for good
        if ours && !there {
            eprintln!("omega-zero: romm: cover of {} is no picture", game.key());
            let _ = std::fs::remove_file(&label);
        }
        self.cover_told(there);
    }

    fn pair_started(&mut self, reply: Reply) {
        match reply {
            Ok(started) => {
                self.emit(RommEvent::PairShow {
                    url: started["verification_url"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    code: started["user_code"].as_str().unwrap_or("").to_string(),
                });
                self.spawn(Call::PairWait, "auth.pair_wait", json!({}));
            }
            Err(e) => {
                eprintln!("omega-zero: romm: pair: {e}");
                self.emit(RommEvent::PairFailed(pair_fail(&e)));
            }
        }
    }

    fn pair_waited(&mut self, reply: Reply) {
        let failed = match reply {
            Ok(waited) => match waited["outcome"].as_str() {
                Some("approved") => {
                    self.paired = true;
                    self.refresh_wanted = true;
                    let device_id = waited["device_id"].as_str().unwrap_or("").to_string();
                    // the same server the app will ask to start on, with the name it was given
                    if let Some(conf) = &mut self.conf {
                        conf.device_id = Some(device_id.clone());
                    }
                    return self.emit(RommEvent::Paired { device_id });
                }
                Some("denied") => PairFail::Denied,
                _ => PairFail::Expired,
            },
            Err(e) => {
                eprintln!("omega-zero: romm: pair: {e}");
                pair_fail(&e)
            }
        };
        self.emit(RommEvent::PairFailed(failed));
    }

    fn watch_ended(&mut self, reply: Reply) {
        let now = Instant::now();
        let Err(e) = reply else {
            self.watch_at = Some(now + RETRY);
            return;
        };
        eprintln!("omega-zero: romm: installs: {e}");
        let refused = match e.code.as_str() {
            "unauthorized" | "not_configured" => return self.unpair(),
            "installs_disabled" => Trouble::InstallsOff,
            "forbidden" => Trouble::NoPermission,
            "cancelled" | "busy" => {
                self.watch_at = Some(now + BUSY);
                return;
            }
            _ => {
                self.watch_at = Some(now + RETRY);
                return;
            }
        };
        self.watch_at = Some(now + BACK_OFF);
        self.server_issue("installs", Some(refused));
    }

    fn event(&mut self, id: i64, event: &Value) {
        if self.watching() != Some(id) {
            return;
        }
        match event["type"].as_str() {
            Some("installs_online") => {
                let up = event["online"] == true;
                self.reached(up);
                if up {
                    self.server_issue("installs", None);
                }
            }
            Some("install") => self.install(event),
            _ => {}
        }
    }

    fn install(&mut self, event: &Value) {
        let name = event["name"].as_str().unwrap_or("?");
        let key = format!("install:{name}");
        match event["state"].as_str() {
            Some("done" | "already_installed") => {
                // Grout's library has a game more on the card
                self.ids.clear();
                self.set_issue(key, None)
            }
            Some("failed") => {
                let why = event["reason"].as_str().unwrap_or("");
                eprintln!("omega-zero: romm: {name} did not install: {why}");
                let issue = Issue {
                    name: name.to_string(),
                    game: None,
                    trouble: Trouble::InstallFailed,
                };
                return self.set_issue(key, Some(issue));
            }
            _ => return,
        }
        let Some(rom) = event["launch_path"].as_str() else {
            return;
        };
        match Game::at(&self.root, Path::new(rom)) {
            Some(game) => self.emit(RommEvent::Installed {
                platform: game.platform(),
                stem: game.stem().to_string(),
            }),
            None => eprintln!("omega-zero: romm: {rom} is on no shelf"),
        }
    }

    /// Takes up the conflicts Grout has on its books, which outlive a boot.
    fn check_conflicts(&mut self) {
        let open = match self.quick("sync.conflicts", json!({})) {
            Ok(open) => open,
            Err(e) => return eprintln!("omega-zero: romm: conflicts: {e}"),
        };
        self.issues
            .retain(|_, i| !matches!(i.trouble, Trouble::Conflict(_)));
        for conflict in open.as_array().into_iter().flatten() {
            let rom = conflict["rom_path"].as_str().unwrap_or("");
            let Some(game) = Game::at(&self.root, Path::new(rom)) else {
                continue;
            };
            let why = conflict["reason"].as_str().unwrap_or("").to_string();
            self.issues.insert(
                game.key(),
                Issue {
                    name: game.stem().to_string(),
                    game: Some(game),
                    trouble: Trouble::Conflict(why),
                },
            );
        }
        self.publish();
    }

    /// Notes that `game` did not sync, but for one whose conflict still stands: that is why, and
    /// what the player can do something about.
    fn unsynced(&mut self, game: &Game, trouble: Trouble) {
        let known = self.issues.get(&game.key());
        if !known.is_some_and(|i| matches!(i.trouble, Trouble::Conflict(_))) {
            self.issue(game, Some(trouble));
        }
    }

    fn issue(&mut self, game: &Game, trouble: Option<Trouble>) {
        let issue = trouble.map(|trouble| Issue {
            name: game.stem().to_string(),
            game: Some(game.clone()),
            trouble,
        });
        self.set_issue(game.key(), issue);
    }

    fn server_issue(&mut self, key: &str, trouble: Option<Trouble>) {
        let issue = trouble.map(|trouble| Issue {
            name: String::new(),
            game: None,
            trouble,
        });
        self.set_issue(key.to_string(), issue);
    }

    fn set_issue(&mut self, key: String, issue: Option<Issue>) {
        match issue {
            Some(issue) => self.issues.insert(key, issue),
            None => self.issues.remove(&key),
        };
        self.publish();
    }

    fn publish(&mut self) {
        let now: Vec<Issue> = self.issues.values().cloned().collect();
        if now != self.shown {
            self.shown.clone_from(&now);
            self.emit(RommEvent::Issues(now));
        }
    }
}

/// Whether two paths name one file, but for a `.` in them: Grout tidies the paths it gives back.
fn same_path(a: &Path, b: &Path) -> bool {
    let plain = |path: &Path| -> PathBuf {
        let parts = path.components();
        parts.filter(|part| *part != Component::CurDir).collect()
    };
    plain(a) == plain(b)
}

/// Asks the worker for a cover, and waits for its answer.
struct RommCovers {
    root: PathBuf,
    jobs: Sender<Work>,
}

impl Covers for RommCovers {
    fn cover(&mut self, want: &Want, stop: &AtomicBool) -> bool {
        // RomM's art is of the game, not of the one disc, and no PlayStation game syncs
        if want.platform == Platform::Ps1 {
            return false;
        }
        let Some(game) = Game::new(want.platform, &want.rom) else {
            return false;
        };
        // Grout names the picture after the ROM, which is where the shelf must look for it
        let label = label_path(&self.root, want.platform, game.stem());
        if want.label_paths(&self.root) != [label] {
            return false;
        }
        let (told, answer) = channel();
        if self.jobs.send(Work::Cover(game, told)).is_err() {
            return false;
        }
        loop {
            match answer.recv_timeout(STOPPING) {
                Ok(there) => return there,
                Err(RecvTimeoutError::Timeout) if !stop.load(Ordering::Relaxed) => {}
                // The player stopped the sync, or the worker fell over. A picture that still
                // comes is on its cart at the next boot.
                Err(_) => return false,
            }
        }
    }
}

struct Worker {
    root: PathBuf,
    pending: Arc<Pending>,
    jobs: Sender<Work>,
    news: Receiver<RommEvent>,
    /// The `Pull` not answered yet.
    asked: Option<(Game, u64)>,
    /// How many calls that may write a save are under way.
    out: Arc<AtomicUsize>,
}

impl RommJobs for Worker {
    fn ask(&mut self, job: RommJob) {
        // on the card before this returns: the player may be about to switch the console off
        if let RommJob::Push(game) = &job {
            self.pending.add(game);
        }
        if let RommJob::Pull(game, ticket) = &job {
            self.asked = Some((game.clone(), *ticket));
        }
        let _ = self.jobs.send(Work::Job(job));
    }

    fn news(&mut self) -> Vec<RommEvent> {
        let mut news = Vec::new();
        loop {
            match self.news.try_recv() {
                Ok(event) => {
                    if let (RommEvent::Ready { ticket, .. }, Some((_, asked))) =
                        (&event, &self.asked)
                    {
                        if ticket == asked {
                            self.asked = None;
                        }
                    }
                    news.push(event);
                }
                Err(TryRecvError::Empty) => return news,
                // the worker fell over: no game must wait for it, but for a call it left behind
                Err(TryRecvError::Disconnected) => {
                    if self.out.load(Ordering::SeqCst) > 0 {
                        return news;
                    }
                    if let Some((game, ticket)) = self.asked.take() {
                        news.push(RommEvent::Ready {
                            game,
                            ticket,
                            pulled: Pulled::Not(Unsynced::Failed),
                        });
                    }
                    return news;
                }
            }
        }
    }

    fn covers(&self) -> Box<dyn Covers> {
        Box::new(RommCovers {
            root: self.root.clone(),
            jobs: self.jobs.clone(),
        })
    }
}

pub fn spawn(root: PathBuf, opener: Opener) -> Box<dyn RommJobs> {
    let (jobs, rx) = channel::<Work>();
    let (tx, news) = channel::<RommEvent>();
    let pending = Arc::new(Pending::load(&root));
    let mut runner = Runner::new(root.clone(), pending.clone(), opener, jobs.clone(), tx);
    let out = runner.out.clone();
    std::thread::spawn(move || loop {
        let work = match runner.wait() {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match work {
            Ok(work) => runner.work(work),
            Err(RecvTimeoutError::Timeout) => runner.tick(Instant::now()),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    });
    Box::new(Worker {
        root,
        pending,
        jobs,
        news,
        asked: None,
        out,
    })
}

pub fn romm_jobs(root: &Path) -> Box<dyn RommJobs> {
    let card = root.to_path_buf();
    let opener: Opener = Box::new(move |events| {
        super::grout::open(&card, events).map(|lib| Arc::new(lib) as Arc<dyn Engine>)
    });
    spawn(root.to_path_buf(), opener)
}

fn pair_fail(e: &GroutError) -> PairFail {
    match e.code.as_str() {
        "server_too_old" => PairFail::TooOld,
        "server_unreachable" => PairFail::Offline,
        "unauthorized" | "forbidden" => PairFail::Denied,
        _ => PairFail::Failed,
    }
}
