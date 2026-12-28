//! Taking a game off the card, opened with Y on the shelf and titled DELETE: a lone panel as the
//! POWER menu is, KEEP over DELETE with the cursor on KEEP, and under them the game's name and
//! what becomes of its save. Up and Down move the cursor; A does what it is on and B goes back
//! to the shelf, so a game goes only with Y, a move of the cursor and A, never with one press
//! that was meant to play it.
//!
//! Only the game's ROM is deleted. Its save, its save states and its label stay on the card, so a
//! game put back, by hand or sent again from RomM, goes on from where it was.
//!
//! Where saves sync with RomM the worker is asked first, since only it knows what is owed: a save
//! that has yet to reach RomM, a conflict nobody has chosen in, or a call under way keeps the ROM
//! on the card, and the panel says which. So does a sync that is not running on a paired console,
//! or one that gives no answer in `ANSWER_MS`, as what is owed cannot then be told. Grout reads
//! the ROM to tell what a save holds, so one sent after its ROM had gone could go up without all
//! of it. Only a save the sync has on its list is known to be owed: one RomM was never sent, made
//! before the console was paired or before its system synced, is as safe on the card as it was.
//! B gives the asking up; once the ROM has gone the worker is told, and drops what it kept about
//! the game.
//!
//! Two of those reasons may be put aside, or a save that RomM will not take, or a sync that will
//! not start, could keep a game on the card for good: under a save yet to be sent, and under a
//! sync that is not running, the DELETE row reads DELETE ANYWAY and the cursor goes back to KEEP,
//! so the game goes with a move of the cursor and A once more. The worker is asked again, and
//! told the reason put aside: it lets the game go if that is the reason still, or there is none
//! by now, and starts no call of its own about the game while the ROM goes; another reason is
//! shown in its turn. The save stays on the card as it is and no longer waits to be sent: it
//! goes up once the game, put back, has been played. Under a sync that is not running, a
//! conflict or a save yet to be sent cannot be told, and goes unseen with the game. A conflict
//! that is known is not put aside, as it is the player's to choose in, in Settings; nor is a
//! call under way, which ends by itself.
//!
//! A console with no pairing keeps its last two games: one game alone goes straight in at every
//! boot and does not come out, so the shelf and Settings would be out of reach. A paired one may
//! be left with one game, or none, for RomM to send it more; should its pairing then go, that one
//! game is as alone as any.
//!
//! A PlayStation game may be a set of files, a `.cue` and its `.bin`s or several discs, and Y on
//! its shelf is refused.

use std::path::{Path, PathBuf};

use omega_input::{Action, Btn, Millis};
use omega_store::{Cart, Platform};
use omega_ui::kit::palette::Palette;
use omega_ui::kit::panel::panel_face;
use omega_ui::kit::row::panel_height;
use omega_ui::{Draw, TexId, UndoFace};

use crate::app::{App, Phase};
use crate::list_view::{RowLabel, ViewRow};
use crate::nav::Dir;
use crate::romm::{Game, Needed};
use crate::screens::lone::{hold, notes, notes_height, rows_height, Lone, NOTE_GAP};

/// How wide the panel is, in art pixels.
pub const WIDTH: u32 = 240;

/// The panel's title.
pub const TITLE: &str = "DELETE";

/// How long the worker has to say whether the ROM is needed. It answers from what it has on its
/// books, with no call to the server, so one that has not by now has fallen over, or is held up
/// loading Grout. An answer is not acted on once it is older: the worker keeps its own calls off
/// a game it has let go for much longer than this, but not for good.
pub const ANSWER_MS: Millis = 2_000;

/// How long no A is taken after one that may be pressed twice: on the shelf once a game is
/// deleted, where the second press would start the game after it, and on DELETE once its cursor
/// is put back on KEEP, where it would shut the panel.
pub const SETTLE_MS: Millis = 700;

/// What becomes of the rest of the game, said until a try to delete it has failed.
pub const STAYS: &str = "Its save and save states stay.";

/// What the DELETE row reads once the panel gives a reason that may be put aside.
pub const ANYWAY: &str = "DELETE ANYWAY";

/// The panel's rows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DeleteRow {
    Keep,
    Delete,
}

impl DeleteRow {
    pub const ALL: [DeleteRow; 2] = [DeleteRow::Keep, DeleteRow::Delete];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn text(self) -> &'static str {
        match self {
            DeleteRow::Keep => "KEEP",
            DeleteRow::Delete => "DELETE",
        }
    }

    fn other(self) -> DeleteRow {
        match self {
            DeleteRow::Keep => DeleteRow::Delete,
            DeleteRow::Delete => DeleteRow::Keep,
        }
    }
}

/// Why the game is still on the card after A on DELETE.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The save sync needs its ROM, or cannot tell whether it does.
    Needed(Needed),
    /// The worker did not say in time whether it does.
    NoAnswer,
    /// The console has no pairing, and would be left with one game.
    LastTwo,
    /// The file would not go.
    Failed,
}

impl Kept {
    pub fn text(self) -> &'static str {
        match self {
            Kept::Needed(Needed::Unsent) => "Its save has yet to reach RomM.",
            Kept::Needed(Needed::Conflict) => "Its saves here and in RomM differ.",
            Kept::Needed(Needed::Busy) => "RomM is at work on it. Try again.",
            Kept::Needed(Needed::Unknown) => "RomM may not have its save.",
            Kept::NoAnswer => "The save sync did not answer.",
            Kept::LastTwo => "The last two games stay.",
            Kept::Failed => "It could not be deleted.",
        }
    }

    /// Whether DELETE ANYWAY is offered over it: over those of the worker's reasons it says
    /// may be put aside, and no other.
    pub fn anyway(self) -> bool {
        matches!(self, Kept::Needed(needed) if needed.anyway())
    }
}

/// The DELETE screen: the game it is about, where its cursor is, and how the last try went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteScreen {
    pub platform: Platform,
    /// The file that goes: the cart is told by it, as two of a system may share a name.
    pub rom: PathBuf,
    /// The game's name as its cart's, or its file's where another cart of the shelf has the
    /// same name.
    pub name: String,
    pub row: DeleteRow,
    /// The ticket of an asking the worker has yet to answer, and when it was asked.
    asked: Option<(u64, Millis)>,
    pub kept: Option<Kept>,
    /// When a reason that may be put aside sent the cursor back to KEEP.
    put_back: Option<Millis>,
}

impl DeleteScreen {
    /// DELETE for `cart`; `twin` where another cart of its shelf has its name.
    pub fn new(cart: &Cart, twin: bool) -> Self {
        let file = cart.rom.file_name().filter(|_| twin);
        DeleteScreen {
            platform: cart.platform,
            rom: cart.rom.clone(),
            name: file.map_or(cart.stem.clone(), |f| f.to_string_lossy().into_owned()),
            row: DeleteRow::Keep,
            asked: None,
            kept: None,
            put_back: None,
        }
    }

    /// What the rows read: the second is DELETE ANYWAY under a reason that may be put aside.
    pub fn rows(&self) -> [&'static str; DeleteRow::ALL.len()] {
        let delete = match self.kept.is_some_and(Kept::anyway) {
            true => ANYWAY,
            false => DeleteRow::Delete.text(),
        };
        [DeleteRow::Keep.text(), delete]
    }

    /// The worker has been asked whether the ROM is needed, and has yet to say.
    pub fn asking(&self) -> bool {
        self.asked.is_some()
    }
}

/// What the DELETE panel says, word for word as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteView {
    pub title: &'static str,
    pub rows: [&'static str; DeleteRow::ALL.len()],
    /// The row under the cursor.
    pub lit: usize,
    /// The game's name, then what becomes of its save or why the game is still there.
    pub notes: [String; 2],
}

impl DeleteView {
    pub fn of(screen: &DeleteScreen) -> Self {
        DeleteView {
            title: TITLE,
            rows: screen.rows(),
            lit: screen.row.index(),
            notes: [
                screen.name.clone(),
                screen.kept.map_or(STAYS, Kept::text).to_string(),
            ],
        }
    }
}

/// The DELETE panel in `pal`: its rows, the cursor on one, and its two notes under them. A name
/// too long for the panel is cut short.
pub fn delete_face(view: &DeleteView, pal: &Palette) -> UndoFace {
    let rows: Vec<ViewRow> = view
        .rows
        .iter()
        .map(|text| ViewRow {
            label: RowLabel::Setting(text),
            value: None,
            dim: false,
        })
        .collect();
    let listed = rows_height(rows.len());
    let content = listed + notes_height(view.notes.len());
    let mut panel = panel_face(WIDTH, panel_height(content), view.title, true, pal);
    hold(&mut panel, &rows, Some(view.lit), pal);
    notes(&mut panel, &view.notes, listed + NOTE_GAP, pal);
    panel.face
}

impl App {
    /// Y on the shelf: DELETE, for the cart the shelf is on. An empty shelf has none; a
    /// PlayStation game is refused, and the carts shake.
    pub(crate) fn open_delete(&mut self) {
        if self.root.is_none() {
            return;
        }
        let shelf = self.shelf();
        let Some(cart) = shelf.carts.get(shelf.index) else {
            return;
        };
        if cart.platform == Platform::Ps1 {
            return self.refuse();
        }
        let twin = shelf.carts.iter().filter(|c| c.stem == cart.stem).count() > 1;
        let screen = DeleteScreen::new(cart, twin);
        // A held to play must not run out, and start the game, under the panel
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.go(Phase::Delete(screen), Dir::Deeper);
    }

    /// What a press does on DELETE: Up and Down move the cursor between its two rows; A on KEEP
    /// and B go back to the shelf, and A on DELETE asks the worker whether the game may go, as
    /// `delete_tick` then has it. While it has yet to say, only B is taken: the game stays,
    /// whatever the worker says after. Just after the cursor was put back on KEEP no A is taken:
    /// a second press of the one that asked would shut the panel before its reason was read.
    pub(crate) fn delete_input(&mut self, action: Action) {
        let now = self.now();
        let Phase::Delete(screen) = &mut self.phase else {
            return;
        };
        if screen.asking() && action != Action::GbaDown(Btn::B) {
            return;
        }
        let since = |at| now.saturating_sub(at) < SETTLE_MS;
        if screen.put_back.is_some_and(since) && action == Action::GbaDown(Btn::A) {
            return;
        }
        match (action, screen.row) {
            (Action::GbaDown(Btn::Up | Btn::Down), row) => screen.row = row.other(),
            (Action::GbaDown(Btn::B), _) | (Action::GbaDown(Btn::A), DeleteRow::Keep) => {
                self.go(Phase::Shelf, Dir::Back)
            }
            (Action::GbaDown(Btn::A), DeleteRow::Delete) => self.ask_to_delete(),
            _ => {}
        }
    }

    /// Asks the worker whether the game's ROM is needed, or with no worker deletes it at once.
    /// The worker is told the reason DELETE ANYWAY was chosen over, where it was.
    fn ask_to_delete(&mut self) {
        let now = self.now();
        let Phase::Delete(screen) = &self.phase else {
            return;
        };
        // as `eject` has it: one game alone on a console with no pairing does not come out. Each
        // cart's ROM is looked for, as the shelf may still show a game taken off the card by
        // hand, and one that has gone already leaves no fewer games behind it
        let left = |c: &&Cart| c.rom != screen.rom && c.rom.exists();
        let last_two =
            !self.romm.paired() && screen.rom.exists() && self.carts().filter(left).count() == 1;
        let Phase::Delete(screen) = &mut self.phase else {
            return;
        };
        if last_two {
            screen.kept = Some(Kept::LastTwo);
            return;
        }
        let Some(game) = Game::new(screen.platform, &screen.rom) else {
            screen.kept = Some(Kept::Failed);
            return;
        };
        // the row A was on read DELETE ANYWAY if the panel gave such a reason
        let aside = match screen.kept {
            Some(Kept::Needed(needed)) if needed.anyway() => Some(needed),
            _ => None,
        };
        match self.romm.ask_remove(game, aside) {
            Some(ticket) => screen.asked = Some((ticket, now)),
            None => self.delete_game(),
        }
    }

    /// Takes the worker's answer once it has come: the game goes, or the panel says why not. A
    /// reason that may be put aside is shown with the cursor back on KEEP, and is the worker's
    /// to put aside when it is asked again. An answer that comes too late is none.
    pub(crate) fn delete_tick(&mut self) {
        let now = self.now();
        let Phase::Delete(screen) = &mut self.phase else {
            return;
        };
        let Some((ticket, since)) = screen.asked else {
            return;
        };
        let late = now.saturating_sub(since) >= ANSWER_MS;
        let kept = match self.romm.take_removable(ticket) {
            _ if late => Kept::NoAnswer,
            Some(None) => {
                screen.asked = None;
                return self.delete_game();
            }
            Some(Some(needed)) => Kept::Needed(needed),
            None => return,
        };
        screen.asked = None;
        if kept.anyway() {
            (screen.row, screen.put_back) = (DeleteRow::Keep, Some(now));
        }
        screen.kept = Some(kept);
    }

    /// Deletes the ROM of the game DELETE is about, takes its cart off the shelf and goes back
    /// there; a ROM that will not go leaves everything as it was, and the panel says so.
    fn delete_game(&mut self) {
        let (Phase::Delete(screen), Some(root)) = (&mut self.phase, &self.root) else {
            return;
        };
        if let Err(e) = omega_store::remove_rom(root, screen.platform, &screen.rom) {
            eprintln!("omega-zero: delete: {e}");
            screen.kept = Some(Kept::Failed);
            return;
        }
        eprintln!("omega-zero: deleted {}", screen.rom.display());
        let (platform, rom) = (screen.platform, screen.rom.clone());
        if let Some(game) = Game::new(platform, &rom) {
            self.romm.removed(root, &game);
        }
        self.unshelve(platform, &rom);
        self.deleted_at = Some(self.now());
        self.go(Phase::Shelf, Dir::Back);
    }

    /// Whether a game was deleted too short a time ago for an A to be meant for the shelf.
    pub(crate) fn just_deleted(&self) -> bool {
        let since = |at| self.now().saturating_sub(at) < SETTLE_MS;
        matches!(self.phase, Phase::Shelf) && self.deleted_at.is_some_and(since)
    }

    /// Takes the cart of `rom` off its system's shelf, which stays on the cart it was on, or on
    /// the next when that is the one taken. A shelf left empty gives way to the next that has a
    /// cart, if one has.
    fn unshelve(&mut self, platform: Platform, rom: &Path) {
        let Some(at) = self.shelves.iter().position(|(p, _)| *p == platform) else {
            return;
        };
        let shelf = &mut self.shelves[at].1;
        let Some(i) = shelf.carts.iter().position(|c| c.rom == rom) else {
            return;
        };
        let Some((cart, face)) = shelf.remove(i) else {
            return;
        };
        self.dropped_faces.extend(face);
        // a label is drawn on the first cart of its name, which the one left may only now be
        if shelf.carts.iter().any(|c| c.stem == cart.stem) {
            self.stale_faces.push((platform, cart.stem));
        }
        if at == self.shelf_at && self.shelf().carts.is_empty() {
            self.switch_shelf(1);
        }
    }

    /// The faces of carts taken off the shelf since this was last asked, for their textures to
    /// be let go.
    pub fn take_dropped_faces(&mut self) -> Vec<TexId> {
        std::mem::take(&mut self.dropped_faces)
    }

    /// What DELETE says, while it is open.
    pub fn delete_view(&self) -> Option<DeleteView> {
        match &self.phase {
            Phase::Delete(screen) => Some(DeleteView::of(screen)),
            _ => None,
        }
    }

    pub fn set_delete_panel(&mut self, panel: Lone) {
        self.delete_panel = Some(panel);
    }

    pub(crate) fn draw_delete(&self, out: &mut Vec<Draw>) {
        if let Some(panel) = &self.delete_panel {
            panel.draw(out);
        }
    }
}
