//! The RomM screen, opened with X in Settings: the server, pairing with it, how the save sync
//! stands, and which save to keep where this console's and RomM's both changed.

use omega_input::{Action, Btn};
use omega_store::Platform;
use omega_ui::{Keyboard, SettingsRow};

use crate::list_view::{LegendHint, ListView, RowLabel, RowValue, TypingView, ViewRow};
use crate::romm::saves::Pairing;
use crate::romm::{Game, Keep, PairFail, RommConf, Saves, Trouble};

/// The conflicts listed at once, as many as the panel has rows for.
pub const SHOWN: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Server,
    Pair,
    Sync,
    Conflicts,
    Disconnect,
}

const NOT_DONE: &str = "The last choice did not go through.";

/// The three ways out of a conflict, in the order they are listed.
const WAYS: [Option<Keep>; 3] = [Some(Keep::Card), Some(Keep::Romm), None];

/// Which save of `game` to keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub game: Game,
    pub at: usize,
    /// A was pressed on a save once: pressed again, it goes ahead.
    pub sure: bool,
    /// The game was about to open, clean or not, and opens once this is settled.
    pub opens: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    /// The server's address being typed, and whether what was typed was refused.
    Typing(Keyboard, bool),
    Pairing,
    Conflicts(usize),
    Choose(Choice),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RommScreen {
    pub page: Page,
    pub row: Row,
    /// A was pressed on Disconnect once.
    pub sure: bool,
    /// The row Settings goes back to.
    pub from: SettingsRow,
}

/// What the screen's owner is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Close,
    Pair,
    /// Back to the shelf, leaving the conflict of a game that was about to open.
    Shelf,
    /// Open the game that was about to, clean or not; `true` with the save on the card as it is.
    Open {
        clean: bool,
        as_is: bool,
    },
}

impl RommScreen {
    pub fn new(from: SettingsRow) -> RommScreen {
        RommScreen {
            page: Page::Main,
            row: Row::Server,
            sure: false,
            from,
        }
    }

    /// Asks which save of `game` to keep before it opens.
    pub fn asking(game: Game, clean: bool) -> RommScreen {
        RommScreen {
            page: Page::Choose(Choice {
                game,
                // a press meant for the game that opens chooses no save
                at: WAYS.len() - 1,
                sure: false,
                opens: Some(clean),
            }),
            ..RommScreen::new(SettingsRow::ALL[0])
        }
    }

    pub fn typing(&self) -> Option<TypingView<'_>> {
        let Page::Typing(keys, refused) = &self.page else {
            return None;
        };
        Some(TypingView {
            prompt: match refused {
                true => "Not an address, such as romm.example.com".to_string(),
                false => "Address of the RomM server".to_string(),
            },
            keys,
            refused: *refused,
        })
    }

    pub fn rows(saves: &Saves) -> Vec<Row> {
        match saves.paired() {
            true => vec![Row::Server, Row::Sync, Row::Conflicts, Row::Disconnect],
            false => vec![Row::Server, Row::Pair],
        }
    }

    /// The row the cursor is on: the first, once the one it was on has gone.
    fn at(&self, rows: &[Row]) -> usize {
        rows.iter().position(|r| *r == self.row).unwrap_or(0)
    }

    pub fn input(&mut self, saves: &mut Saves, action: Action, online: bool) -> Outcome {
        if action == Action::QuickMenu {
            return match &self.page {
                Page::Choose(c) if c.opens.is_some() => Outcome::Shelf,
                Page::Pairing => {
                    saves.cancel_pair();
                    Outcome::Close
                }
                _ => Outcome::Close,
            };
        }
        let Action::GbaDown(btn) = action else {
            return Outcome::Stay;
        };
        match &self.page {
            Page::Main => self.main_input(saves, btn, online),
            Page::Typing(..) => {
                self.type_input(saves, btn);
                Outcome::Stay
            }
            Page::Pairing => self.pairing_input(saves, btn),
            Page::Conflicts(_) => {
                self.conflicts_input(saves, btn);
                Outcome::Stay
            }
            Page::Choose(_) => self.choose_input(saves, btn, online),
        }
    }

    fn main_input(&mut self, saves: &mut Saves, btn: Btn, online: bool) -> Outcome {
        let rows = Self::rows(saves);
        let at = self.at(&rows);
        let sure = std::mem::take(&mut self.sure);
        match btn {
            Btn::Up => self.row = rows[(at + rows.len() - 1) % rows.len()],
            Btn::Down => self.row = rows[(at + 1) % rows.len()],
            Btn::B => return Outcome::Close,
            Btn::A => match rows[at] {
                // another server's saves are another set: this one is left first
                Row::Server if !saves.paired() => {
                    let keys = Keyboard {
                        text: address(saves.conf()),
                        ..Keyboard::default()
                    };
                    self.page = Page::Typing(keys, false);
                }
                Row::Pair if !saves.conf().host().is_empty() && online => {
                    self.page = Page::Pairing;
                    return Outcome::Pair;
                }
                Row::Sync if saves.progress().is_some() => saves.stop_all(),
                Row::Sync if online => saves.sync_all(),
                Row::Conflicts if saves.conflicts().next().is_some() => {
                    self.page = Page::Conflicts(0)
                }
                Row::Disconnect if sure => saves.disconnect(),
                Row::Disconnect => self.sure = true,
                _ => {}
            },
            _ => {}
        }
        Outcome::Stay
    }

    fn type_input(&mut self, saves: &mut Saves, btn: Btn) {
        let Page::Typing(keys, refused) = &mut self.page else {
            return;
        };
        *refused = false;
        let submit = match btn {
            Btn::Up => return keys.up(),
            Btn::Down => return keys.down(),
            Btn::Left => return keys.left(),
            Btn::Right => return keys.right(),
            Btn::X => return keys.shift(),
            Btn::L1 | Btn::R1 => return keys.symbols(),
            Btn::B if !keys.text.is_empty() => return keys.delete(),
            Btn::B => {
                self.page = Page::Main;
                return;
            }
            Btn::A => keys.press(),
            Btn::Start => true,
            _ => false,
        };
        if !submit {
            return;
        }
        match RommConf::typed(&keys.text) {
            Some(conf) => {
                saves.set_server(conf);
                self.page = Page::Main;
                self.row = Row::Pair;
            }
            None => *refused = true,
        }
    }

    fn pairing_input(&mut self, saves: &mut Saves, btn: Btn) -> Outcome {
        let failed = matches!(saves.pairing(), Pairing::Failed(_));
        match btn {
            Btn::B => {
                saves.cancel_pair();
                self.page = Page::Main;
            }
            Btn::A if failed => return Outcome::Pair,
            Btn::A if saves.paired() => self.page = Page::Main,
            _ => {}
        }
        Outcome::Stay
    }

    fn conflicts_input(&mut self, saves: &Saves, btn: Btn) {
        let Page::Conflicts(at) = &mut self.page else {
            return;
        };
        let n = saves.conflicts().count();
        if n == 0 || btn == Btn::B {
            self.page = Page::Main;
            return;
        }
        *at = (*at).min(n - 1);
        match btn {
            Btn::Up => *at = (*at + n - 1) % n,
            Btn::Down => *at = (*at + 1) % n,
            Btn::A => {
                if let Some((_, game)) = saves.conflicts().nth(*at) {
                    self.page = Page::Choose(Choice {
                        game: game.clone(),
                        at: 0,
                        sure: false,
                        opens: None,
                    });
                }
            }
            _ => {}
        }
    }

    fn choose_input(&mut self, saves: &mut Saves, btn: Btn, online: bool) -> Outcome {
        let Page::Choose(choice) = &mut self.page else {
            return Outcome::Stay;
        };
        let sure = std::mem::take(&mut choice.sure);
        let opens = choice.opens;
        match btn {
            Btn::Up => choice.at = (choice.at + WAYS.len() - 1) % WAYS.len(),
            Btn::Down => choice.at = (choice.at + 1) % WAYS.len(),
            // B takes back a first press before it leaves
            Btn::B if sure => {}
            Btn::B => {
                if opens.is_some() {
                    return Outcome::Shelf;
                }
                self.page = Page::Conflicts(0);
            }
            Btn::A => {
                match WAYS[choice.at] {
                    Some(_) if !online => return Outcome::Stay,
                    Some(_) if !sure => {
                        choice.sure = true;
                        return Outcome::Stay;
                    }
                    Some(keep) => saves.resolve(choice.game.clone(), keep),
                    None => {}
                }
                let as_is = WAYS[choice.at].is_none();
                if let Some(clean) = opens {
                    return Outcome::Open { clean, as_is };
                }
                self.page = Page::Conflicts(0);
            }
            _ => {}
        }
        Outcome::Stay
    }

    /// Leaves a page whose reason has gone.
    pub fn tick(&mut self, saves: &Saves) {
        match &self.page {
            Page::Pairing if saves.paired() => {
                self.page = Page::Main;
                self.row = Row::Sync;
            }
            Page::Conflicts(_) if saves.conflicts().next().is_none() && !saves.settling() => {
                self.page = Page::Main
            }
            _ => {}
        }
    }

    pub fn title(&self) -> &'static str {
        match self.page {
            Page::Main | Page::Typing(..) => "ROMM",
            Page::Pairing => "PAIR",
            Page::Conflicts(_) => "CONFLICTS",
            Page::Choose(_) => "WHICH SAVE",
        }
    }

    /// The list on show; the pairing page has none, only its notes and the code.
    pub fn view(&self, saves: &Saves, online: bool) -> ListView {
        match &self.page {
            Page::Main | Page::Typing(..) => self.main_view(saves, online),
            Page::Pairing => ListView {
                rows: Vec::new(),
                lit: None,
                status: pairing_lines(saves),
                legend: vec![LegendHint::Back],
            },
            Page::Conflicts(at) => conflicts_view(saves, *at),
            Page::Choose(choice) => choose_view(saves, choice, online),
        }
    }

    fn main_view(&self, saves: &Saves, online: bool) -> ListView {
        let kept = Self::rows(saves);
        let row = |row: &Row| {
            let (label, value) = match row {
                Row::Server => (
                    "Server",
                    Some(match address(saves.conf()) {
                        a if a.is_empty() => RowValue::Said("Not set"),
                        a => RowValue::Name(a),
                    }),
                ),
                Row::Pair => ("Pair", None),
                Row::Sync => (
                    "Sync Every Game",
                    saves
                        .progress()
                        .map(|(done, total)| RowValue::Name(format!("{done} / {total}"))),
                ),
                Row::Conflicts => (
                    "Conflicts",
                    Some(match saves.conflicts().count() {
                        0 => RowValue::Said("None"),
                        n => RowValue::Name(n.to_string()),
                    }),
                ),
                Row::Disconnect => ("Disconnect", None),
            };
            ViewRow {
                label: RowLabel::Setting(label),
                value,
                dim: *row == Row::Pair && saves.conf().host().is_empty(),
            }
        };
        ListView {
            rows: kept.iter().map(row).collect(),
            lit: Some(self.at(&kept)),
            status: match self.sure {
                true => said(
                    "Saves stay here and in RomM.",
                    "Press A again to disconnect.",
                ),
                false => status_lines(saves, online),
            },
            legend: vec![LegendHint::Back],
        }
    }
}

fn said(first: &str, second: &str) -> Vec<String> {
    vec![first.to_string(), second.to_string()]
}

/// The server as it was typed, but for `https://`, which goes without saying.
fn address(conf: &RommConf) -> String {
    let origin = conf.origin();
    match conf.host().is_empty() {
        true => String::new(),
        false => origin
            .strip_prefix("https://")
            .unwrap_or(&origin)
            .to_string(),
    }
}

fn pairing_lines(saves: &Saves) -> Vec<String> {
    if saves.no_library() {
        return said("Grout's library did not load.", "");
    }
    match saves.pairing() {
        Pairing::Failed(why) => said(
            match why {
                PairFail::Offline => "RomM did not answer.",
                PairFail::Failed => "The pairing did not work.",
                PairFail::TooOld => "This RomM is too old to pair with.",
                PairFail::Denied => "RomM turned this console away.",
                PairFail::Expired => "The code ran out.",
            },
            "Press A to try again.",
        ),
        Pairing::Show { .. } => said("Scan with a phone, or type", "the code into RomM."),
        Pairing::Idle | Pairing::Asking => said("Asking RomM for a code…", ""),
    }
}

fn status_lines(saves: &Saves, online: bool) -> Vec<String> {
    if saves.no_library() {
        return said("Grout's library did not load.", "Saves are not synced.");
    }
    if saves.conf().host().is_empty() {
        return said(
            "Keeps saves in step with your RomM.",
            "Set its address first.",
        );
    }
    if !online {
        return match saves.paired() {
            true => said("No Wi-Fi network.", "Saves are sent once there is one."),
            false => said("Join a Wi-Fi network to pair.", ""),
        };
    }
    if !saves.paired() {
        return said("Pair, then approve this console in RomM.", "");
    }
    if saves.progress().is_some() && saves.server() == Some(false) {
        return said("RomM is not answering.", "Sync Every Game stops the sync.");
    }
    if saves.progress().is_some() {
        return said("Syncing every game.", "Sync Every Game stops the sync.");
    }
    if saves.server() == Some(false) {
        return said("RomM is not answering.", "Saves are sent once it does.");
    }
    if saves.settling() {
        return said("Settling a conflict…", "");
    }
    let conflicts = saves.conflicts().count();
    if conflicts > 0 {
        let first = match conflicts {
            1 => "1 game has two different saves.".to_string(),
            n => format!("{n} games have two different saves."),
        };
        return said(&first, "Choose which to keep in Conflicts.");
    }
    trouble_lines(saves).unwrap_or_else(|| {
        said(
            "Saves sync as games open and close.",
            "Games sent from RomM go on the shelf.",
        )
    })
}

/// The first trouble that is no conflict, and how many more there are.
fn trouble_lines(saves: &Saves) -> Option<Vec<String>> {
    let mut rest = saves
        .issues()
        .iter()
        .filter(|i| !matches!(i.trouble, Trouble::Conflict(_)));
    let issue = rest.next()?;
    let why = match issue.trouble {
        Trouble::Conflict(_) => return None,
        Trouble::NotInRomm => "Not in RomM",
        Trouble::OldSave => "RomM has only an old save",
        Trouble::NotPulled => "Opened before its save came",
        Trouble::SyncFailed => "Did not sync",
        Trouble::InstallFailed => "Did not install",
        Trouble::InstallsOff => "RomM does not send games",
        Trouble::NoPermission => "This user may not get games",
        Trouble::RefreshFailed => "RomM's games were not read",
    };
    let first = match issue.name.is_empty() {
        true => format!("{why}."),
        false => format!("{why}: {}", issue.name),
    };
    let more = match rest.count() {
        0 => String::new(),
        n => format!("And {n} more."),
    };
    Some(said(&first, &more))
}

fn conflicts_view(saves: &Saves, at: usize) -> ListView {
    let all: Vec<(&str, Platform)> = saves
        .conflicts()
        .map(|(name, game)| (name, game.platform()))
        .collect();
    let at = at.min(all.len().saturating_sub(1));
    // the list moves under the cursor once it is past the last row there is room for
    let top = (at + 1).saturating_sub(SHOWN);
    ListView {
        rows: all
            .iter()
            .skip(top)
            .take(SHOWN)
            .map(|(name, platform)| ViewRow {
                label: RowLabel::Name(crate::screens::lone::fitted(name, 200)),
                value: Some(RowValue::Said(platform.dir_name())),
                dim: false,
            })
            .collect(),
        lit: (!all.is_empty()).then_some(at - top),
        status: match () {
            () if saves.settling() || all.is_empty() => said("Settling a conflict…", ""),
            () if saves.conflicts().any(|(_, game)| saves.failed(game)) => {
                said(NOT_DONE, "Choose which save to keep.")
            }
            () => said(
                "The saves here and in RomM differ.",
                "Choose which save to keep.",
            ),
        },
        legend: vec![LegendHint::Back],
    }
}

fn choose_view(saves: &Saves, choice: &Choice, online: bool) -> ListView {
    let later = match choice.opens {
        Some(_) => "Play, Decide Later",
        None => "Decide Later",
    };
    let row = |label| ViewRow {
        label: RowLabel::Setting(label),
        value: None,
        dim: false,
    };
    let mut rows = vec![row("Keep This Console's"), row("Keep RomM's"), row(later)];
    if !online {
        rows[0].dim = true;
        rows[1].dim = true;
    }
    let status = match (WAYS[choice.at], choice.sure) {
        (Some(_), _) if !online => said(choice.game.stem(), "No Wi-Fi network."),
        (Some(Keep::Card), true) => {
            said("RomM gets this console's save.", "Press A again to go on.")
        }
        (Some(Keep::Romm), true) => said(
            "This console's save is replaced.",
            "Press A again to go on.",
        ),
        _ if saves.failed(&choice.game) => said(choice.game.stem(), NOT_DONE),
        _ => said(choice.game.stem(), "Its saves here and in RomM differ."),
    };
    ListView {
        rows,
        lit: Some(choice.at),
        status,
        legend: vec![LegendHint::Back],
    }
}
