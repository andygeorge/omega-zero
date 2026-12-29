use crate::common;

use std::sync::atomic::Ordering;

use common::{
    app_playing_in, app_playing_with_charge, app_playing_with_led, app_playing_with_led_hold,
    led_code, power_with_led_hold, tmp_root_with_carts,
};
use omega_input::{Action, Btn};
use omega_power::LedState;
use omega_ui::PowerChoice;
use omega_zero::app::Phase;

#[test]
fn the_fast_tick_actually_reaches_the_platforms_set_led() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent, led, _writes) = app_playing_with_led(d.path(), "Emerald");
    charge.store(2, Ordering::Relaxed);
    percent.store(50, Ordering::Relaxed);
    a.tick_ms(5_000);
    assert_eq!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Charging),
        "led_state computed a value the platform never heard about"
    );
}

#[test]
fn a_full_battery_reads_charged_not_running() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent) = app_playing_with_charge(d.path(), "Emerald");
    charge.store(3, Ordering::Relaxed);
    percent.store(100, Ordering::Relaxed);
    a.tick_ms(10_000);
    assert_eq!(a.led_state(), LedState::Charged);
}

#[test]
fn a_flat_battery_that_is_not_charging_reads_low() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent) = app_playing_with_charge(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);
    percent.store(10, Ordering::Relaxed);
    a.tick_ms(10_000);
    assert_eq!(a.led_state(), LedState::Low);
}

#[test]
fn the_low_threshold_is_twenty_percent_not_just_a_number_comfortably_below_it() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent) = app_playing_with_charge(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);

    percent.store(20, Ordering::Relaxed);
    a.tick_ms(10_000);
    assert_eq!(
        a.led_state(),
        LedState::Low,
        "20% is still at the threshold"
    );

    percent.store(21, Ordering::Relaxed);
    a.tick_ms(20_000);
    assert_eq!(
        a.led_state(),
        LedState::Running,
        "21% is one point above the threshold"
    );
}

#[test]
fn no_reading_yet_reads_running_not_off() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let a = app_playing_in(d.path(), "Emerald");
    assert_eq!(a.led_state(), LedState::Running);
}

#[test]
fn the_led_is_written_once_per_change_not_once_per_tick() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent, _led, writes) = app_playing_with_led(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);
    percent.store(50, Ordering::Relaxed);
    a.tick_ms(2_000);
    let after_first = writes.load(Ordering::Relaxed);
    assert!(
        after_first > 0,
        "the very first tick never reached the platform at all"
    );
    for extra_s in 1..=10 {
        a.tick_ms(2_000 + extra_s * 1_000);
    }
    assert_eq!(
        writes.load(Ordering::Relaxed),
        after_first,
        "an unchanged LED state kept writing to the platform anyway"
    );
}

#[test]
fn power_off_leaves_the_led_off_rather_than_lit_through_shutdown() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent, led, _writes) = app_playing_with_led(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);
    percent.store(50, Ordering::Relaxed);
    a.tick_ms(2_000);
    assert_ne!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the rig should start lit, or this test proves nothing"
    );
    a.apply(Action::PowerHold);
    assert_ne!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the menu is a question, not a shutdown"
    );

    for _ in 0..PowerChoice::PowerOff.index() {
        a.apply(Action::GbaDown(Btn::Down));
    }
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the LED was still reporting a running state after power_off"
    );
}

#[test]
fn a_doze_timeout_also_leaves_the_led_off_rather_than_lit_through_shutdown() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent, led, _writes) = app_playing_with_led(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);
    percent.store(50, Ordering::Relaxed);
    a.tick_ms(2_000);
    assert_ne!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the rig should start lit, or this test proves nothing"
    );
    a.apply(Action::LidClose);
    a.on_doze_timeout();
    assert_eq!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the LED was still reporting a running state after the doze timeout"
    );
}

#[test]
fn the_slow_tick_actually_runs_the_power_off_policy_on_what_it_reads() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent) = app_playing_with_charge(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);
    percent.store(3, Ordering::Relaxed);
    a.tick_ms(10_000);
    assert!(
        a.powering_off(),
        "the slow tick read a critical battery but never ran the power-off policy on it"
    );
}

#[test]
fn the_fast_tick_does_not_relight_the_case_through_a_shutdown() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, charge, percent, led, _writes) = app_playing_with_led(d.path(), "Emerald");
    charge.store(1, Ordering::Relaxed);
    percent.store(50, Ordering::Relaxed);
    a.tick_ms(2_000);

    a.apply(Action::PowerHold);
    a.apply(Action::GbaDown(Btn::Down));
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the choice darkens the case, or this test proves nothing"
    );

    a.tick_ms(3_000);
    assert_eq!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Off),
        "the fast tick re-lit the case light on a device that is shutting down"
    );
}

#[test]
fn a_game_in_play_holds_the_power_light_dark() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    assert!(a.led_held());
    a.tick_ms(100);
    assert_eq!(
        *holds.lock().unwrap(),
        [true],
        "the platform never heard that a game is in play"
    );
}

#[test]
fn the_hold_is_told_once_per_change_not_once_per_tick() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    for s in 1..=10 {
        a.tick_ms(s * 1_000);
    }
    assert_eq!(*holds.lock().unwrap(), [true]);
}

#[test]
fn the_light_is_back_when_the_game_is_no_longer_in_play() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::Eject);
    a.tick_ms(200);
    assert_eq!(
        *holds.lock().unwrap(),
        [true, false],
        "the cart is on its way out and the light is still dark"
    );
}

#[test]
fn the_save_states_screen_shows_the_light_and_the_game_takes_it_back() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::SaveState);
    a.apply(Action::Polaroids);
    assert!(matches!(a.phase(), Phase::Polaroids { .. }));
    a.tick_ms(200);
    assert_eq!(*holds.lock().unwrap(), [true, false]);
    a.apply(Action::Polaroids);
    a.tick_ms(300);
    assert_eq!(*holds.lock().unwrap(), [true, false, true]);
}

#[test]
fn a_console_on_its_way_to_power_off_shows_its_light() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::PowerHold);
    for _ in 0..PowerChoice::PowerOff.index() {
        a.apply(Action::GbaDown(Btn::Down));
    }
    a.apply(Action::GbaDown(Btn::A));
    assert!(a.powering_off());
    a.tick_ms(200);
    assert_eq!(
        *holds.lock().unwrap(),
        [true, false],
        "dark to the end, a console that still writes its card looks off"
    );
}

#[test]
fn a_console_asleep_on_a_game_shows_its_light() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::LidClose);
    a.tick_ms(200);
    assert_eq!(
        *holds.lock().unwrap(),
        [true, false],
        "asleep, the light is the one sign that the console is on"
    );
    a.apply(Action::LidOpen);
    a.tick_ms(300);
    assert_eq!(
        *holds.lock().unwrap(),
        [true, false, true],
        "awake in the game again, the light stayed lit"
    );
}

#[test]
fn the_power_menu_over_a_game_leaves_the_light_dark() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::PowerHold);
    a.tick_ms(200);
    assert_eq!(*holds.lock().unwrap(), [true]);
}

#[test]
fn a_player_who_wants_the_light_in_play_keeps_it() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", true, 50);
    assert!(!a.led_held());
    a.tick_ms(100);
    a.tick_ms(200);
    assert_eq!(
        *holds.lock().unwrap(),
        [false],
        "a fresh platform is told once that there is no hold, and no more"
    );
}

#[test]
fn a_low_battery_is_still_told_to_the_light_under_a_hold() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, led) = app_playing_with_led_hold(d.path(), "Emerald", false, 10);
    a.tick_ms(100);
    assert_eq!(*holds.lock().unwrap(), [true]);
    assert_eq!(
        led.load(Ordering::Relaxed),
        led_code(LedState::Low),
        "the hold took the low battery's warning with it"
    );
}

#[test]
fn the_light_goes_dark_only_once_the_cart_is_in() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::Eject);
    for _ in 0..240 {
        a.update(1.0 / 60.0);
    }
    assert!(matches!(a.phase(), Phase::Shelf));
    assert!(!a.led_held(), "the shelf is dark");
    a.apply(Action::Insert);
    assert!(matches!(a.phase(), Phase::Inserting { .. }));
    assert!(!a.led_held(), "the cart is still on its way in");
    a.on_core_ready();
    for _ in 0..240 {
        a.update(1.0 / 60.0);
    }
    assert!(matches!(a.phase(), Phase::Playing { .. }));
    assert_eq!(*holds.lock().unwrap(), [true, false, true]);
}

#[test]
fn the_link_menu_over_a_game_leaves_the_light_dark() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::GameMenu);
    assert!(a.game_menu().is_some(), "no menu opened");
    a.tick_ms(200);
    assert_eq!(*holds.lock().unwrap(), [true]);
}

#[test]
fn a_new_platform_is_told_the_hold_again() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, _holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    let (power, holds, _led) = power_with_led_hold(d.path(), 50);
    a.set_power(power);
    a.tick_ms(200);
    assert_eq!(*holds.lock().unwrap(), [true]);
}

#[test]
fn a_console_on_its_way_to_restart_shows_its_light() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (mut a, holds, _led) = app_playing_with_led_hold(d.path(), "Emerald", false, 50);
    a.tick_ms(100);
    a.apply(Action::PowerHold);
    a.apply(Action::GbaDown(Btn::A));
    assert!(a.restarting());
    a.tick_ms(200);
    assert_eq!(*holds.lock().unwrap(), [true, false]);
}
