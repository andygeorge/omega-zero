//! The games whose saves have yet to reach RomM, one `<system>/<file>` to a line. A game is on
//! the card's list before its save is sent and off it once RomM has it, so a save made away from
//! the network, or cut off by the power switch, goes up later. A game deleted from the card
//! comes off it too: Grout cannot read a save whose ROM has gone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use omega_store::atomic_write;

use super::game::Game;

pub const PENDING: &str = "Config/grout-pending";

pub struct Pending {
    path: PathBuf,
    list: Mutex<List>,
}

#[derive(Default)]
struct List {
    /// Each game with the number of its latest asking, so that a send begun before the game was
    /// played again does not take the later one off.
    games: BTreeMap<String, u64>,
    next: u64,
}

impl Pending {
    pub fn load(root: &Path) -> Pending {
        let path = root.join(PENDING);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let games = text
            .lines()
            .filter_map(Game::parse)
            .map(|g| (g.key(), 0))
            .collect();
        Pending {
            path,
            list: Mutex::new(List { games, next: 1 }),
        }
    }

    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, game: &Game) {
        let mut list = self.list();
        let asking = list.next;
        list.next += 1;
        if list.games.insert(game.key(), asking).is_none() {
            self.write(&list);
        }
    }

    /// Takes `game` off, unless it was added again after `asking`.
    pub fn sent(&self, game: &Game, asking: u64) {
        let mut list = self.list();
        if list.games.get(&game.key()) == Some(&asking) {
            list.games.remove(&game.key());
            self.write(&list);
        }
    }

    /// Every game on the list with the number of its latest asking.
    pub fn all(&self) -> Vec<(Game, u64)> {
        self.list()
            .games
            .iter()
            .filter_map(|(key, asking)| Some((Game::parse(key)?, *asking)))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.list().games.is_empty()
    }

    fn write(&self, list: &List) {
        let text: String = list.games.keys().map(|k| format!("{k}\n")).collect();
        if let Err(e) = atomic_write(&self.path, text.as_bytes()) {
            eprintln!("omega-zero: romm: could not keep the list of saves to send: {e}");
        }
    }
}
