use crate::common;

use common::{app_booting_at, tmp_root_with_carts, CLOCK_IS_SET};
use omega_input::{Action, Btn};
use omega_store::{read_app_state, write_app_state, AppState, Sticks};
use omega_ui::SettingsRow;
use omega_zero::app::{App, Phase};
use omega_zero::list_view::{LegendHint, RowLabel, RowValue};
use omega_zero::pad_screen::{Outcome, PadScreen, Sel};
use tempfile::TempDir;

struct Rig {
    d: TempDir,
    a: App,
}

impl Rig {
    fn with(state: AppState) -> Rig {
        let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
        write_app_state(
            d.path(),
            &AppState {
                clock_set: true,
                ..state
            },
        )
        .unwrap();
        let (a, _) = app_booting_at(d.path(), CLOCK_IS_SET);
        Rig { d, a }
    }

    fn new() -> Rig {
        Rig::with(AppState::default())
    }

    fn press(&mut self, btn: Btn) {
        self.a.apply(Action::GbaDown(btn));
        self.a.apply(Action::GbaUp(btn));
    }

    fn open(&mut self) {
        self.press(Btn::Start);
        assert!(self.a.settings_row().is_some(), "START opened no Settings");
        while self.a.settings_row() != Some(SettingsRow::Pad) {
            self.press(Btn::Down);
        }
        self.press(Btn::A);
        assert!(
            matches!(self.a.phase(), Phase::Pad(_)),
            "A on Pad did not open it"
        );
    }

    fn sel(&self) -> Sel {
        match self.a.phase() {
            Phase::Pad(s) => s.sel,
            other => panic!("not on the PAD screen: {other:?}"),
        }
    }

    fn card(&self) -> AppState {
        read_app_state(self.d.path())
    }

    fn values(&self) -> Vec<(RowLabel, Option<RowValue>, bool)> {
        self.a
            .pad_view()
            .expect("the list is showing")
            .rows
            .into_iter()
            .map(|r| (r.label, r.value, r.dim))
            .collect()
    }
}

#[test]
fn a_first_boot_reads_the_left_stick_as_the_d_pad() {
    let r = Rig::new();
    assert_eq!(r.a.sticks(), Sticks::Left);
    assert_eq!(AppState::default().sticks, Sticks::Left);
}

#[test]
fn pad_opens_from_settings_and_b_comes_back_to_its_row() {
    let mut r = Rig::new();
    r.open();
    assert_eq!(r.sel(), Sel::Rumble);
    assert_eq!(
        r.values(),
        [
            (
                RowLabel::Setting("Rumble"),
                Some(RowValue::Setting(true)),
                false
            ),
            (
                RowLabel::Setting("Sticks"),
                Some(RowValue::Choice("Left")),
                false
            ),
        ]
    );
    let view = r.a.pad_view().unwrap();
    assert_eq!(view.lit, Some(0));
    assert_eq!(view.legend, [LegendHint::Back, LegendHint::Change]);
    r.press(Btn::B);
    assert_eq!(r.a.settings_row(), Some(SettingsRow::Pad));
    assert_eq!(r.a.pad_view(), None, "the list outlived its screen");
}

#[test]
fn rumble_flips_on_either_arrow_and_on_a_and_saves() {
    let mut r = Rig::new();
    r.open();
    for (btn, want) in [
        (Btn::Right, false),
        (Btn::Left, true),
        (Btn::Left, false),
        (Btn::A, true),
    ] {
        r.press(btn);
        assert_eq!(r.a.rumble_enabled(), want, "{btn:?}");
        assert_eq!(r.card().rumble, want, "{btn:?}: not on the card");
        assert_eq!(r.values()[0].1, Some(RowValue::Setting(want)));
    }
    assert_eq!(r.card().sticks, Sticks::Left, "RUMBLE changed the sticks");
}

#[test]
fn sticks_steps_left_right_both_off_round_and_round_and_saves_each() {
    let mut r = Rig::new();
    r.open();
    r.press(Btn::Down);
    assert_eq!(r.sel(), Sel::Sticks);
    for (btn, want, says) in [
        (Btn::Right, Sticks::Right, "Right"),
        (Btn::Right, Sticks::Both, "Both"),
        (Btn::Right, Sticks::Off, "Off"),
        (Btn::Right, Sticks::Left, "Left"),
        (Btn::Left, Sticks::Off, "Off"),
        (Btn::Left, Sticks::Both, "Both"),
        (Btn::A, Sticks::Off, "Off"),
    ] {
        r.press(btn);
        assert_eq!(r.a.sticks(), want, "{btn:?}");
        assert_eq!(r.card().sticks, want, "{btn:?}: not on the card");
        assert_eq!(r.values()[1].1, Some(RowValue::Choice(says)));
    }
    assert!(r.card().rumble, "STICKS changed the motor");
}

#[test]
fn the_sticks_a_card_has_set_are_the_ones_read_after_a_boot() {
    for sticks in Sticks::ALL {
        let r = Rig::with(AppState {
            sticks,
            ..AppState::default()
        });
        assert_eq!(r.a.sticks(), sticks);
    }
}

#[test]
fn the_cursor_wraps_over_the_two_rows() {
    let mut r = Rig::new();
    r.open();
    r.press(Btn::Up);
    assert_eq!(r.sel(), Sel::Sticks);
    r.press(Btn::Down);
    assert_eq!(r.sel(), Sel::Rumble);
}

#[test]
fn on_a_handheld_with_no_sticks_the_row_is_faint_and_the_cursor_passes_it() {
    let mut r = Rig::new();
    r.a.set_has_sticks(false);
    r.open();
    let rows = r.values();
    assert_eq!(rows.len(), 2, "the panel changed its size");
    assert!(!rows[0].2, "RUMBLE is faint");
    assert!(rows[1].2, "STICKS is not faint");
    for btn in [Btn::Down, Btn::Up] {
        r.press(btn);
        assert_eq!(r.sel(), Sel::Rumble, "{btn:?} went to STICKS");
    }
    r.press(Btn::Right);
    assert_eq!(r.card().sticks, Sticks::Left, "a faint row was changed");
    assert!(!r.card().rumble, "RUMBLE did not change");
}

#[test]
fn a_cursor_left_on_sticks_goes_back_to_rumble_when_there_are_none() {
    let mut screen = PadScreen { sel: Sel::Sticks };
    let out = screen.input(true, Sticks::Left, false, Action::GbaDown(Btn::Right));
    assert_eq!(out, Outcome::Rumble(false));
    assert_eq!(screen.sel, Sel::Rumble);
}

#[test]
fn other_buttons_change_nothing() {
    let mut r = Rig::new();
    r.open();
    let before = r.card();
    for btn in [Btn::X, Btn::Y, Btn::L1, Btn::R1, Btn::Select] {
        r.press(btn);
    }
    assert_eq!(r.card(), before);
    assert!(matches!(r.a.phase(), Phase::Pad(_)));
}

#[test]
fn the_pad_screen_has_the_bar_every_menu_has() {
    let mut r = Rig::new();
    r.open();
    r.a.finish_slide();
    assert_eq!(
        omega_zero::screens::bar::actions_on(r.a.phase()),
        Some(omega_zero::screens::bar::Actions::Menu)
    );
}
