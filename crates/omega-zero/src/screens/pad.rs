//! The PAD screen, opened from Settings: a lone panel, as flow.html's `#screen=pad`, its rows
//! RUMBLE and STICKS. A new choice of sticks is the pad's from the next frame.

use omega_input::Action;
use omega_ui::kit::palette::Palette;
use omega_ui::kit::panel::panel_face;
use omega_ui::kit::row::panel_height;
use omega_ui::{Draw, SettingsRow, UndoFace};

use crate::app::{App, Phase};
use crate::list_view::ListView;
use crate::nav::Dir;
use crate::pad_screen::Outcome as PadOutcome;
use crate::screens::lone::{hold, rows_height, Lone};

/// How wide the panel is, in art pixels: flow.css's .lone.small.
pub const WIDTH: u32 = 200;

/// The panel's title.
pub const TITLE: &str = "PAD";

/// The PAD panel holding `view`'s rows, in `pal`.
pub fn pad_face(view: &ListView, pal: &Palette) -> UndoFace {
    let content = rows_height(view.rows.len());
    let mut panel = panel_face(WIDTH, panel_height(content), TITLE, true, pal);
    hold(&mut panel, &view.rows, view.lit, pal);
    panel.face
}

impl App {
    pub(crate) fn pad_input(&mut self, action: Action) {
        let (rumble, sticks, has_sticks) = (self.state.rumble, self.state.sticks, self.has_sticks);
        let Phase::Pad(screen) = &mut self.phase else {
            return;
        };
        match screen.input(rumble, sticks, has_sticks, action) {
            PadOutcome::Close => self.go(
                Phase::Settings {
                    row: SettingsRow::Pad,
                },
                Dir::Back,
            ),
            PadOutcome::Rumble(on) => {
                self.state.rumble = on;
                self.persist();
            }
            PadOutcome::Sticks(sticks) => {
                self.state.sticks = sticks;
                self.persist();
            }
            PadOutcome::Stay => {}
        }
    }

    /// The PAD screen's list, while it is open.
    pub fn pad_view(&self) -> Option<ListView> {
        match &self.phase {
            Phase::Pad(screen) => {
                Some(screen.view(self.state.rumble, self.state.sticks, self.has_sticks))
            }
            _ => None,
        }
    }

    pub fn set_pad_panel(&mut self, panel: Lone) {
        self.pad_panel = Some(panel);
    }

    /// The panel, over the background drawn under every screen, with nothing between.
    pub(crate) fn draw_pad_screen(&self, out: &mut Vec<Draw>) {
        if let Some(panel) = &self.pad_panel {
            panel.draw(out);
        }
    }
}
