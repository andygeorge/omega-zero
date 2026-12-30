//! The PAD screen, opened from Settings: whether the motor rumbles, and which thumbstick
//! stands in for the d-pad.

use omega_input::{Action, Btn};
use omega_store::Sticks;

use crate::list_view::{LegendHint, ListView, RowLabel, RowValue, ViewRow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sel {
    Rumble,
    Sticks,
}

impl Sel {
    /// The panel's rows, top to bottom.
    pub const ALL: [Sel; 2] = [Sel::Rumble, Sel::Sticks];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadScreen {
    pub sel: Sel,
}

impl Default for PadScreen {
    fn default() -> Self {
        PadScreen { sel: Sel::Rumble }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Close,
    Rumble(bool),
    Sticks(Sticks),
}

fn step<T: PartialEq + Copy>(items: &[T], at: T, forward: bool) -> T {
    let n = items.len();
    let i = items.iter().position(|x| *x == at).unwrap_or(0);
    items[if forward {
        (i + 1) % n
    } else {
        (i + n - 1) % n
    }]
}

impl PadScreen {
    /// The rows the cursor can stand on: STICKS only on a handheld that has sticks. On one
    /// without, the row stays on the panel, faint, so the panel keeps its size.
    fn rows(has_sticks: bool) -> Vec<Sel> {
        Sel::ALL
            .into_iter()
            .filter(|sel| *sel != Sel::Sticks || has_sticks)
            .collect()
    }

    pub fn input(
        &mut self,
        rumble: bool,
        sticks: Sticks,
        has_sticks: bool,
        action: Action,
    ) -> Outcome {
        let rows = Self::rows(has_sticks);
        if !rows.contains(&self.sel) {
            self.sel = Sel::Rumble;
        }
        let forward = match action {
            Action::GbaDown(Btn::B) | Action::QuickMenu => return Outcome::Close,
            Action::GbaDown(Btn::Up) => {
                self.sel = step(&rows, self.sel, false);
                return Outcome::Stay;
            }
            Action::GbaDown(Btn::Down) => {
                self.sel = step(&rows, self.sel, true);
                return Outcome::Stay;
            }
            Action::GbaDown(Btn::Left) => false,
            Action::GbaDown(Btn::Right | Btn::A) => true,
            _ => return Outcome::Stay,
        };
        match self.sel {
            Sel::Rumble => Outcome::Rumble(!rumble),
            Sel::Sticks => Outcome::Sticks(step(&Sticks::ALL, sticks, forward)),
        }
    }

    pub fn view(&self, rumble: bool, sticks: Sticks, has_sticks: bool) -> ListView {
        let at = Sel::ALL.iter().position(|r| *r == self.sel).unwrap_or(0);
        let row = |sel: &Sel| match sel {
            Sel::Rumble => ViewRow {
                label: RowLabel::Setting("Rumble"),
                value: Some(RowValue::Setting(rumble)),
                dim: false,
            },
            Sel::Sticks => ViewRow {
                label: RowLabel::Setting("Sticks"),
                value: Some(RowValue::Choice(sticks.label())),
                dim: !has_sticks,
            },
        };
        ListView {
            rows: Sel::ALL.iter().map(row).collect(),
            lit: Some(at),
            status: Vec::new(),
            legend: vec![LegendHint::Back, LegendHint::Change],
        }
    }
}
