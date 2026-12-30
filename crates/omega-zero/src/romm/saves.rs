//! The app's side of the save sync: which game waits for its save before its core opens, and
//! what the worker is told of the game open and the network.

use std::path::Path;

use omega_store::Platform;
use omega_ui::Millis;

use super::conf::RommConf;
use super::game::Game;
use super::jobs::{
    Issue, Keep, Needed, NoRomm, PairFail, Pulled, RommEvent, RommJob, RommJobs, Trouble,
};
use super::pending::Pending;
use crate::label_sync::Covers;

/// How long a game waits for its save before it goes on with the one on the card.
pub const PULL_WAIT_MS: Millis = 5_000;
/// How long when RomM did not answer the last time it was asked.
pub const PULL_WAIT_DOWN_MS: Millis = 1_500;
/// How long until a game whose save may still be written is put back on the shelf. Grout gives
/// one request ten seconds, so a call told to stop has long been back by then.
pub const PULL_GIVE_UP_MS: Millis = 30_000;

/// How a pairing under way stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Pairing {
    #[default]
    Idle,
    Asking,
    /// To be approved in RomM: its page for it, and the code to type there.
    Show {
        url: String,
        code: String,
    },
    Failed(PairFail),
}

struct Wait {
    game: Game,
    since: Millis,
    skipped: bool,
}

pub struct Saves {
    jobs: Box<dyn RommJobs>,
    conf: RommConf,
    /// There is a worker, which may be writing a save even once it is paired no more.
    live: bool,
    started: bool,
    online: bool,
    server: Option<bool>,
    /// The worker has been told of a game that is open, or about to be.
    held: bool,
    wait: Option<Wait>,
    ticket: u64,
    /// The save of the game about to open was replaced, and the resume state it had is still
    /// there.
    old_state: bool,
    issues: Vec<Issue>,
    pairing: Pairing,
    progress: Option<(usize, usize)>,
    /// How many conflicts chosen for are not settled yet.
    settling: usize,
    /// The game whose last choice of save did not go through.
    failed: Option<Game>,
    no_library: bool,
    /// The server was changed and is not on the card yet.
    unsaved: bool,
    /// The game that was about to open when its save turned out to have changed on both sides.
    conflict: Option<Game>,
    /// One that opens with the save on the card for all that.
    as_is: Option<Game>,
    installed: Vec<(Platform, String)>,
    /// How many times the worker was asked whether a game may leave the card.
    removes: u64,
    /// Its last answer to that, with the number of the asking it is for.
    removable: Option<(u64, Option<Needed>)>,
}

impl Saves {
    /// No worker, and so nothing to wait for.
    pub fn none() -> Saves {
        Saves {
            live: false,
            ..Saves::new(RommConf::default(), Box::new(NoRomm::default()))
        }
    }

    /// No worker, with the server typed before, to pair with.
    pub fn unpaired(conf: RommConf) -> Saves {
        Saves {
            conf,
            ..Saves::none()
        }
    }

    pub fn new(conf: RommConf, jobs: Box<dyn RommJobs>) -> Saves {
        Saves {
            jobs,
            conf,
            live: true,
            started: false,
            online: false,
            server: None,
            held: false,
            wait: None,
            ticket: 0,
            old_state: false,
            issues: Vec::new(),
            pairing: Pairing::Idle,
            progress: None,
            settling: 0,
            failed: None,
            no_library: false,
            unsaved: false,
            conflict: None,
            as_is: None,
            installed: Vec::new(),
            removes: 0,
            removable: None,
        }
    }

    pub fn paired(&self) -> bool {
        self.conf.paired()
    }

    /// A way to ask RomM for a game's box art as its label, for a sync of labels to keep.
    pub fn covers(&self) -> Box<dyn Covers> {
        self.jobs.covers()
    }

    /// Whether a game that opens has to ask first.
    pub(crate) fn live(&self) -> bool {
        self.live
    }

    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    pub fn conf(&self) -> &RommConf {
        &self.conf
    }

    pub fn pairing(&self) -> &Pairing {
        &self.pairing
    }

    /// How far a sync of every game has got, while one goes on.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.progress
    }

    /// Whether RomM answered the last time, once it has been asked.
    pub fn server(&self) -> Option<bool> {
        self.server
    }

    pub fn no_library(&self) -> bool {
        self.no_library
    }

    pub fn settling(&self) -> bool {
        self.settling > 0
    }

    /// Whether the last choice between `game`'s saves came to nothing.
    pub fn failed(&self, game: &Game) -> bool {
        self.failed.as_ref() == Some(game)
    }

    /// The games whose saves changed on both sides, by name.
    pub fn conflicts(&self) -> impl Iterator<Item = (&str, &Game)> {
        self.issues.iter().filter_map(|i| match &i.trouble {
            Trouble::Conflict(_) => Some((i.name.as_str(), i.game.as_ref()?)),
            _ => None,
        })
    }

    pub fn set_server(&mut self, mut conf: RommConf) {
        // only the card can say this of a server, so typing the same one again keeps it
        let same = conf.origin().eq_ignore_ascii_case(&self.conf.origin());
        conf.self_signed = same && self.conf.self_signed;
        self.conf = conf;
        self.unsaved = true;
    }

    /// Asks the server for a code, with a worker of `jobs`' making if there is none yet.
    pub fn pair(&mut self, jobs: impl FnOnce() -> Box<dyn RommJobs>) {
        if !self.live {
            self.jobs = jobs();
            self.live = true;
        }
        self.no_library = false;
        self.pairing = Pairing::Asking;
        self.jobs.ask(RommJob::Pair(self.conf.clone()));
    }

    pub fn cancel_pair(&mut self) {
        self.pairing = Pairing::Idle;
        self.jobs.ask(RommJob::CancelPair);
    }

    pub fn disconnect(&mut self) {
        self.jobs.ask(RommJob::Disconnect);
    }

    /// Saves RomM holds from before its channels are taken up too: nothing else on the console
    /// does, and one that differs from the card's is a conflict like any other.
    pub fn sync_all(&mut self) {
        self.jobs.ask(RommJob::SyncAll { migrate: true });
    }

    pub fn stop_all(&mut self) {
        self.jobs.ask(RommJob::StopAll);
    }

    pub fn resolve(&mut self, game: Game, keep: Keep) {
        self.settling += 1;
        self.failed = None;
        self.jobs.ask(RommJob::Resolve(game, keep));
    }

    /// The next opening of `game` does not stop at its conflict.
    pub(crate) fn open_as_is(&mut self, game: Game) {
        self.as_is = Some(game);
    }

    /// The game open is on its way out.
    pub(crate) fn closing(&mut self) {
        self.as_is = None;
    }

    /// The game that must not open before its conflict is looked at. Said once.
    pub(crate) fn take_conflict(&mut self) -> Option<Game> {
        self.conflict.take()
    }

    pub(crate) fn take_installed(&mut self) -> Vec<(Platform, String)> {
        std::mem::take(&mut self.installed)
    }

    /// Asks the worker whether `game`'s ROM may leave the card, and gives the ticket
    /// `take_removable` answers to; None where there is no worker, and so nothing that needs it.
    /// A worker is asked paired or not: a pairing lost a moment ago can leave a call under way.
    /// `aside` is the reason the player was given and chose to delete the game over, if any.
    pub(crate) fn ask_remove(&mut self, game: Game, aside: Option<Needed>) -> Option<u64> {
        if !self.live {
            return None;
        }
        self.removes += 1;
        self.removable = None;
        self.jobs.ask(RommJob::Remove {
            game,
            ticket: self.removes,
            paired: self.paired(),
            aside,
        });
        Some(self.removes)
    }

    /// What the worker said to the asking `ticket`, once it has: why the ROM is needed still, or
    /// that it is not. Said once.
    pub(crate) fn take_removable(&mut self, ticket: u64) -> Option<Option<Needed>> {
        let (_, needed) = self.removable.take_if(|(asked, _)| *asked == ticket)?;
        Some(needed)
    }

    /// `game`'s ROM has left the card: it comes off the list of saves to send, so that no save
    /// is sent whose ROM Grout cannot read. The list is the worker's to change where there is
    /// one; with none it is changed on the card, for a worker a later pairing makes.
    pub(crate) fn removed(&mut self, root: &Path, game: &Game) {
        match self.live {
            true => self.jobs.ask(RommJob::Removed(game.clone())),
            false => Pending::load(root).sent(game, 0),
        }
    }

    /// Writes a server just typed to the card.
    pub(crate) fn keep_conf(&mut self, root: Option<&Path>) {
        if std::mem::take(&mut self.unsaved) {
            self.keep(root);
        }
    }

    /// A game waits for its save, which may be written at any time until it no longer does.
    pub fn waiting(&self) -> bool {
        self.wait.is_some()
    }

    /// Sets the worker going, after it has been told of a game the boot opens.
    pub(crate) fn start(&mut self) {
        if self.paired() && !self.started {
            self.started = true;
            self.jobs.ask(RommJob::Start(self.conf.clone()));
        }
    }

    /// `game` opens with the save on the card.
    pub(crate) fn hold(&mut self, game: Game) {
        self.held = true;
        self.jobs.ask(RommJob::Hold(game));
    }

    /// `game` is to open once its save has come.
    pub(crate) fn pull(&mut self, game: Game, now: Millis) {
        self.old_state = false;
        self.failed = None;
        // asked paired or not: a pairing lost a moment ago can leave a call that still writes
        if !self.live {
            return;
        }
        self.held = true;
        self.ticket += 1;
        self.jobs.ask(RommJob::Pull(game.clone(), self.ticket));
        self.wait = Some(Wait {
            game,
            since: now,
            skipped: false,
        });
    }

    /// `game`'s save was written.
    pub(crate) fn push(&mut self, game: Game) {
        if self.paired() {
            self.jobs.ask(RommJob::Push(game));
        }
    }

    /// Whether the game about to open must leave its resume state alone. Said once.
    pub(crate) fn take_old_state(&mut self) -> bool {
        std::mem::take(&mut self.old_state)
    }

    /// Takes what the worker has said and tells it what has changed. `open` is whether a game
    /// is in the slot. True when the game that waits must go back to the shelf: whether its save
    /// is still to be written cannot be told.
    pub(crate) fn tick(
        &mut self,
        root: Option<&Path>,
        online: bool,
        open: bool,
        now: Millis,
    ) -> bool {
        for event in self.jobs.news() {
            self.take(event, root);
        }
        if !open {
            self.wait = None;
            self.old_state = false;
            self.as_is = None;
            if std::mem::take(&mut self.held) {
                self.jobs.ask(RommJob::Free);
            }
        }
        if self.paired() && online != self.online {
            self.online = online;
            self.server = None;
            self.jobs.ask(RommJob::Online(online));
        }
        let patience = match self.server {
            Some(false) => PULL_WAIT_DOWN_MS,
            _ => PULL_WAIT_MS,
        };
        let Some(wait) = &mut self.wait else {
            return false;
        };
        let waited = now.saturating_sub(wait.since);
        if waited >= patience && !wait.skipped {
            wait.skipped = true;
            eprintln!(
                "omega-zero: romm: not waiting for the save of {}",
                wait.game.key()
            );
            self.jobs.ask(RommJob::Skip);
        }
        if waited < PULL_GIVE_UP_MS {
            return false;
        }
        eprintln!(
            "omega-zero: romm: the save of {} may still be written, so it does not open",
            wait.game.key()
        );
        self.wait = None;
        true
    }

    fn take(&mut self, event: RommEvent, root: Option<&Path>) {
        match event {
            RommEvent::Ready {
                game,
                ticket,
                pulled,
            } => {
                if self.wait.is_some() && ticket == self.ticket {
                    self.wait = None;
                    let as_is = self.as_is.take().as_ref() == Some(&game);
                    if matches!(pulled, Pulled::Conflict(_)) && !as_is {
                        self.conflict = Some(game);
                    }
                    self.old_state = pulled == Pulled::New { settled: false };
                }
            }
            RommEvent::Server(up) => self.server = Some(up),
            RommEvent::Issues(issues) => self.issues = issues,
            RommEvent::Paired { device_id } => {
                self.pairing = Pairing::Idle;
                self.conf.device_id = Some(device_id);
                self.keep(root);
                self.started = false;
                self.start();
            }
            RommEvent::Unpaired => {
                self.conf.unpair();
                self.issues.clear();
                self.progress = None;
                self.keep(root);
                self.started = false;
                // the next server is told of the network anew
                self.online = false;
                self.jobs.ask(RommJob::Online(false));
            }
            RommEvent::NoLibrary => {
                self.no_library = true;
                eprintln!("omega-zero: romm: no save sync without Grout");
            }
            // a code that comes once the pairing was given up is for nobody
            RommEvent::PairShow { url, code } if self.pairing == Pairing::Asking => {
                self.pairing = Pairing::Show { url, code };
            }
            RommEvent::PairFailed(why) if self.pairing != Pairing::Idle => {
                self.pairing = Pairing::Failed(why);
            }
            RommEvent::PairShow { .. } | RommEvent::PairFailed(_) => {}
            RommEvent::Resolved { game, ok } => {
                self.settling = self.settling.saturating_sub(1);
                if !ok {
                    eprintln!("omega-zero: romm: the conflict of {} stands", game.key());
                    // not the save that was chosen: the game must not open on it unasked
                    if self.wait.as_ref().is_some_and(|w| w.game == game) {
                        self.wait = None;
                        self.conflict = Some(game.clone());
                    }
                    self.failed = Some(game);
                }
            }
            RommEvent::Progress { done, total } => {
                self.progress = (done < total).then_some((done, total));
            }
            RommEvent::Installed { platform, stem } => self.installed.push((platform, stem)),
            RommEvent::Removable { ticket, needed, .. } => self.removable = Some((ticket, needed)),
        }
    }

    fn keep(&self, root: Option<&Path>) {
        if let Some(Err(e)) = root.map(|root| self.conf.save(root)) {
            eprintln!("omega-zero: romm: could not keep the server: {e}");
        }
    }
}
