//! The RomM screen's panel, one at a time in the middle of the page as LABELS is: a list with
//! two notes under it, or while the console is being paired a QR code beside the code to type.

use omega_input::Action;
use omega_ui::kit::bar::Hint;
use omega_ui::kit::palette::Palette;
use omega_ui::kit::panel::panel_face;
use omega_ui::kit::pixel::LINE;
use omega_ui::kit::row::panel_height;
use omega_ui::kit::text::text_face;
use omega_ui::{Draw, SettingsRow, UndoFace};
use qrcode::{Color, EcLevel, QrCode};

use crate::app::{App, Phase};
use crate::list_view::ListView;
use crate::nav::Dir;
use crate::romm::romm_jobs;
use crate::romm::saves::Pairing;
use crate::romm_screen::{Outcome, Page, RommScreen};
use crate::screens::lone::{hold, notes, notes_height, over, rows_height, Lone, NOTE_GAP, NOTE_X};

pub const WIDTH: u32 = 280;
pub const NOTE_LINES: usize = 2;
/// Art pixels to a square of the QR code, and the squares left white round it, as its standard
/// asks.
const DOT: u32 = 2;
const QUIET: u32 = 4;

/// Everything the panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RommView {
    pub title: &'static str,
    pub list: ListView,
    /// The address to scan and the code to type.
    pub code: Option<(String, String)>,
}

/// X in Settings, where there is a library to sync with.
pub const OPEN: Hint<'static> = Hint {
    key: "X",
    word: "ROMM",
};

/// `text` as a QR code, dark on light whatever the palette: a phone reads no other way round.
pub fn qr_face(text: &str) -> Option<UndoFace> {
    let code = QrCode::with_error_correction_level(text, EcLevel::L).ok()?;
    let n = code.width() as u32;
    let side = (n + 2 * QUIET) * DOT;
    let mut rgba = vec![0xff; (side * side * 4) as usize];
    for (i, dot) in code.to_colors().into_iter().enumerate() {
        if dot == Color::Light {
            continue;
        }
        let (x, y) = (i as u32 % n + QUIET, i as u32 / n + QUIET);
        for (dx, dy) in (0..DOT * DOT).map(|d| (d % DOT, d / DOT)) {
            let at = (((y * DOT + dy) * side + x * DOT + dx) * 4) as usize;
            rgba[at..at + 3].fill(0);
        }
    }
    Some(UndoFace {
        rgba,
        w: side,
        h: side,
    })
}

/// How wide the notes beside a QR code `qr` wide are in a well `well` wide.
pub fn code_room(well: u32, qr: u32) -> u32 {
    well.saturating_sub(qr + 2 * NOTE_GAP)
}

pub fn romm_face(view: &RommView, pal: &Palette) -> UndoFace {
    let rows = rows_height(view.list.rows.len());
    let qr = view.code.as_ref().and_then(|(url, _)| qr_face(url));
    let content = match &qr {
        Some(qr) => qr.h + 2 * NOTE_GAP,
        None => rows + notes_height(NOTE_LINES),
    };
    let mut panel = panel_face(WIDTH, panel_height(content), view.title, true, pal);
    hold(&mut panel, &view.list.rows, view.list.lit, pal);
    let Some((qr, (_, code))) = qr.zip(view.code.as_ref()) else {
        notes(&mut panel, &view.list.status, rows + NOTE_GAP, pal);
        return panel.face;
    };
    let [x, y, w, _] = panel.well;
    over(&mut panel.face, &qr, x + w - qr.w - NOTE_GAP, y + NOTE_GAP);
    let lines = [("CODE", pal.dim), (code.as_str(), pal.frame_hi)];
    for (i, (text, colour)) in lines.into_iter().enumerate() {
        let face = text_face(text, colour);
        over(
            &mut panel.face,
            &face,
            x + NOTE_X,
            y + NOTE_GAP + i as u32 * LINE,
        );
    }
    let room = code_room(w, qr.w);
    for (i, line) in view.list.status.iter().enumerate() {
        let face = text_face(&crate::screens::lone::fitted(line, room), pal.dim);
        over(
            &mut panel.face,
            &face,
            x + NOTE_X,
            y + NOTE_GAP + (i as u32 + 3) * LINE,
        );
    }
    panel.face
}

impl App {
    /// Whether this card can sync with RomM at all.
    pub fn romm_offered(&self) -> bool {
        self.romm.live()
            || self
                .root
                .as_ref()
                .is_some_and(|root| root.join("System/libgrout.so").is_file())
    }

    pub(crate) fn open_romm(&mut self, from: SettingsRow) {
        if self.romm_offered() {
            self.go(Phase::Romm(RommScreen::new(from)), Dir::Deeper);
        }
    }

    pub(crate) fn romm_input(&mut self, action: Action) {
        let online = self.online();
        let Phase::Romm(screen) = &mut self.phase else {
            return;
        };
        let before = screen.clone();
        let outcome = screen.input(&mut self.romm, action, online);
        let typing = |s: &RommScreen| matches!(s.page, Page::Typing(..));
        match (typing(&before), typing(screen)) {
            (false, true) => self.slide_from(Phase::Romm(before.clone()), Dir::Deeper),
            (true, false) => self.slide_from(Phase::Romm(before.clone()), Dir::Back),
            _ => {}
        }
        match outcome {
            Outcome::Stay => {}
            Outcome::Close => self.go(Phase::Settings { row: before.from }, Dir::Back),
            Outcome::Shelf => self.go(Phase::Shelf, Dir::Back),
            Outcome::Pair => {
                if let Some(root) = &self.root {
                    self.romm.pair(|| romm_jobs(root));
                }
            }
            Outcome::Open { clean, as_is } => {
                self.phase = Phase::Shelf;
                self.open_after_conflict(clean, as_is);
            }
        }
        self.romm.keep_conf(self.root.as_deref());
    }

    /// The panel's words, while it is open and not taking an address.
    pub fn romm_view(&self) -> Option<RommView> {
        let Phase::Romm(screen) = &self.phase else {
            return None;
        };
        let code = match (&screen.page, self.romm.pairing()) {
            (Page::Typing(..), _) => return None,
            (Page::Pairing, Pairing::Show { url, code }) => Some((url.clone(), code.clone())),
            _ => None,
        };
        Some(RommView {
            title: screen.title(),
            list: screen.view(&self.romm, self.online()),
            code,
        })
    }

    pub fn set_romm_panel(&mut self, panel: Lone) {
        self.romm_panel = Some(panel);
    }

    pub(crate) fn draw_romm(&self, out: &mut Vec<Draw>) {
        if let Some(panel) = &self.romm_panel {
            panel.draw(out);
        }
    }
}
