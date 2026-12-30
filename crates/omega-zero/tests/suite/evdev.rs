use std::fs;
use std::path::Path;

use omega_input::{Btn, RawEvent};
use omega_zero::input::evdev::{decode, has_bit, pick_devices, to_raw, EVENT_BYTES};

fn packet(kind: u16, code: u16, value: i32) -> [u8; EVENT_BYTES] {
    let mut b = [0x11u8; EVENT_BYTES];
    b[16] = kind as u8;
    b[17] = (kind >> 8) as u8;
    b[18] = code as u8;
    b[19] = (code >> 8) as u8;
    b[20..24].copy_from_slice(&value.to_le_bytes());
    b
}

const EV_KEY: u16 = 0x01;
const EV_SW: u16 = 0x05;
const EV_SYN: u16 = 0x00;
const CODE_R1: u16 = 0x135;
const KEY_VOLUMEUP: u16 = 115;
const SW_LID: u16 = 0x00;

#[test]
fn a_key_press_decodes_from_the_evdev_byte_layout() {
    let down = decode(&packet(EV_KEY, CODE_R1, 1)).and_then(to_raw);
    assert_eq!(down, Some(RawEvent::Down(Btn::R1)));
    let up = decode(&packet(EV_KEY, CODE_R1, 0)).and_then(to_raw);
    assert_eq!(up, Some(RawEvent::Up(Btn::R1)));
    let vol = decode(&packet(EV_KEY, KEY_VOLUMEUP, 1)).and_then(to_raw);
    assert_eq!(vol, Some(RawEvent::Down(Btn::VolUp)));
}

#[test]
fn autorepeat_is_not_a_press() {
    assert_eq!(decode(&packet(EV_KEY, CODE_R1, 2)).and_then(to_raw), None);
}

#[test]
fn the_lid_arrives_as_a_switch_rather_than_a_key() {
    let shut = decode(&packet(EV_SW, SW_LID, 1)).and_then(to_raw);
    assert_eq!(shut, Some(RawEvent::Down(Btn::Lid)));
    let open = decode(&packet(EV_SW, SW_LID, 0)).and_then(to_raw);
    assert_eq!(open, Some(RawEvent::Up(Btn::Lid)));
    assert_ne!(
        decode(&packet(EV_KEY, SW_LID, 1)).and_then(to_raw),
        Some(RawEvent::Down(Btn::Lid))
    );
}

#[test]
fn frame_markers_and_unmapped_codes_are_dropped() {
    assert_eq!(decode(&packet(EV_SYN, 0, 0)).and_then(to_raw), None);
    assert_eq!(decode(&packet(EV_KEY, 0x2ff, 1)).and_then(to_raw), None);
}

#[test]
fn a_short_read_decodes_to_nothing_rather_than_panicking() {
    assert!(decode(&[0u8; EVENT_BYTES - 1]).is_none());
    assert!(decode(&[]).is_none());
}

#[test]
fn a_capability_bitmask_is_indexed_from_the_last_word() {
    assert!(has_bit("10 0", 68));
    assert!(!has_bit("10 0", 4));
    assert!(has_bit("8", 3));
    assert!(!has_bit("", 0));
    assert!(!has_bit("0 0 0", 300));
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

fn input_tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    for node in ["event0", "event1", "event2", "mice"] {
        write(&dev.join(node), "");
    }
    write(&sys.join("event0/device/name"), "axp2202-pek\n");
    write(&sys.join("event0/device/capabilities/key"), "0\n");
    write(&sys.join("event1/device/name"), "gpio-keys\n");
    write(
        &sys.join("event1/device/capabilities/key"),
        "1000000000000 0 0 0 0\n",
    );
    write(&sys.join("event2/device/name"), "gpio-keys-lid\n");
    write(&sys.join("event2/device/capabilities/key"), "0\n");
    write(&sys.join("event2/device/capabilities/sw"), "1\n");
    d
}

#[test]
fn devices_are_picked_by_capability_and_never_by_position() {
    let d = input_tree();
    let picked = pick_devices(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
    );
    let names: Vec<_> = picked
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["event1", "event2"]);
}

#[test]
fn an_input_node_with_no_sysfs_entry_is_skipped_rather_than_opened() {
    let d = tempfile::tempdir().unwrap();
    write(&d.path().join("dev/input/event0"), "");
    let picked = pick_devices(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
    );
    assert!(picked.is_empty(), "{picked:?}");
}

#[test]
fn the_survey_reports_the_nodes_that_were_not_opened_too() {
    let d = input_tree();
    let lines = omega_zero::input::trace::survey(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
    );
    let line = |node: &str| {
        lines
            .iter()
            .find(|l| l.contains(node))
            .unwrap_or_else(|| panic!("{node} was left out of the survey: {lines:?}"))
            .clone()
    };
    assert!(line("event0").contains("skipped"), "{}", line("event0"));
    assert!(
        line("event0").contains("axp2202-pek"),
        "the survey did not name the node: {}",
        line("event0")
    );
    assert!(line("event1").contains("opened"), "{}", line("event1"));
    assert!(line("event2").contains("opened"), "{}", line("event2"));
}

#[test]
fn an_unmapped_code_is_traced_by_number_rather_than_dropped() {
    let ev = |code| omega_zero::input::evdev::Ev {
        kind: EV_KEY,
        code,
        value: 1,
    };
    let mapped = omega_zero::input::trace::event_line("event1", 12, ev(CODE_R1));
    assert!(mapped.contains("R1"), "{mapped}");
    let unmapped = omega_zero::input::trace::event_line("event1", 13, ev(0x2ff));
    assert!(unmapped.contains("0x2ff"), "{unmapped}");
    assert!(
        unmapped.contains("unmapped"),
        "an unknown code has to say so, or it looks like nothing arrived: {unmapped}"
    );
}

#[test]
fn a_trace_writes_the_survey_to_the_card() {
    let d = input_tree();
    let card = tempfile::tempdir().unwrap();
    let input = omega_zero::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
        card.path(),
        true,
    );
    drop(input);
    let log = std::fs::read_to_string(card.path().join("input-trace.log"))
        .expect("no trace file reached the card");
    assert!(log.contains("event0 skipped"), "{log}");
    assert!(log.contains("event1 opened"), "{log}");
    assert!(log.contains("gpio-keys-lid"), "{log}");
}

#[test]
fn no_trace_file_is_written_unless_one_was_asked_for() {
    let d = input_tree();
    let card = tempfile::tempdir().unwrap();
    let input = omega_zero::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
        card.path(),
        false,
    );
    drop(input);
    assert!(!card.path().join("input-trace.log").exists());
}

#[test]
fn the_pad_is_polled_as_fast_as_the_kernel_tick_allows() {
    let d = input_tree();
    let sys = d.path().join("sys/class/input");
    write(&sys.join("event1/device/poll"), "20\n");
    write(&sys.join("event0/device/poll"), "20\n");
    let card = tempfile::tempdir().unwrap();
    let input = omega_zero::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &sys,
        card.path(),
        false,
    );
    drop(input);
    let poll = |node: &str| std::fs::read_to_string(sys.join(node).join("device/poll")).unwrap();
    assert_eq!(
        poll("event1").trim(),
        "10",
        "the pad is still polled at 20 ms"
    );
    assert_eq!(
        poll("event0").trim(),
        "20",
        "a node omega-zero does not read was changed"
    );
}

#[test]
fn a_pad_already_polled_faster_is_left_alone() {
    let d = input_tree();
    let sys = d.path().join("sys/class/input");
    write(&sys.join("event1/device/poll"), "5\n");
    let card = tempfile::tempdir().unwrap();
    drop(omega_zero::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &sys,
        card.path(),
        false,
    ));
    let poll = std::fs::read_to_string(sys.join("event1/device/poll")).unwrap();
    assert_eq!(poll.trim(), "5");
}

#[test]
fn the_pad_maps_by_the_codes_the_device_sends() {
    let expected = [
        (0x130, Btn::A),
        (0x131, Btn::B),
        (0x132, Btn::Y),
        (0x133, Btn::X),
        (0x134, Btn::L1),
        (0x135, Btn::R1),
        (0x136, Btn::Select),
        (0x137, Btn::Start),
        (0x138, Btn::Menu),
        (0x13a, Btn::L2),
        (0x13b, Btn::R2),
        (115, Btn::VolUp),
        (114, Btn::VolDown),
        (116, Btn::Power),
    ];
    for (code, want) in expected {
        assert_eq!(
            omega_zero::input::evdev::code_to_btn(code),
            Some(want),
            "code {code:#x}"
        );
    }
}

#[test]
fn the_menu_buttons_second_code_is_swallowed() {
    assert_eq!(omega_zero::input::evdev::code_to_btn(0x162), None);
}

#[test]
fn the_d_pad_arrives_as_a_hat_rather_than_as_keys() {
    let mut hat = omega_zero::input::evdev::Dpad::default();
    let ev = |code, value| omega_zero::input::evdev::Ev {
        kind: omega_zero::input::evdev::EV_ABS,
        code,
        value,
    };
    assert_eq!(hat.feed(ev(0x11, -1)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(hat.feed(ev(0x11, 0)), vec![RawEvent::Up(Btn::Up)]);
    assert_eq!(hat.feed(ev(0x11, 1)), vec![RawEvent::Down(Btn::Down)]);
    assert_eq!(hat.feed(ev(0x11, 0)), vec![RawEvent::Up(Btn::Down)]);
    assert_eq!(hat.feed(ev(0x10, -1)), vec![RawEvent::Down(Btn::Left)]);
    assert_eq!(hat.feed(ev(0x10, 0)), vec![RawEvent::Up(Btn::Left)]);
    assert_eq!(hat.feed(ev(0x10, 1)), vec![RawEvent::Down(Btn::Right)]);
    assert_eq!(hat.feed(ev(0x10, 0)), vec![RawEvent::Up(Btn::Right)]);
}

#[test]
fn a_hat_swung_end_to_end_releases_before_it_presses() {
    let mut hat = omega_zero::input::evdev::Dpad::default();
    let ev = |code, value| omega_zero::input::evdev::Ev {
        kind: omega_zero::input::evdev::EV_ABS,
        code,
        value,
    };
    assert_eq!(hat.feed(ev(0x10, -1)), vec![RawEvent::Down(Btn::Left)]);
    assert_eq!(
        hat.feed(ev(0x10, 1)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)]
    );
    assert!(hat.feed(ev(0x10, 1)).is_empty());
}

#[test]
fn the_node_carrying_only_the_power_key_is_opened() {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    write(&dev.join("event0"), "");
    write(&sys.join("event0/device/name"), "axp2202-pek\n");
    write(
        &sys.join("event0/device/capabilities/key"),
        "10000000000000 0\n",
    );
    assert_eq!(
        pick_devices(&dev, &sys).len(),
        1,
        "the power node was skipped"
    );
}

#[test]
fn a_hat_axis_is_traced_as_the_axis_it_is() {
    let line = omega_zero::input::trace::event_line(
        "event1",
        9,
        omega_zero::input::evdev::Ev {
            kind: omega_zero::input::evdev::EV_ABS,
            code: 0x11,
            value: -1,
        },
    );
    assert!(line.contains("hat0y"), "{line}");
    assert!(!line.contains("ignored"), "{line}");
}

const STICK_X: u16 = 0x02;
const STICK_Y: u16 = 0x03;
const RIGHT_X: u16 = 0x04;
const RIGHT_Y: u16 = 0x05;

use omega_store::Sticks;
use omega_zero::input::evdev::{sticks_cell, Dpad};

/// A pad with sticks, of which `sticks` stand in for the d-pad.
fn pad_reading(sticks: Sticks) -> Dpad {
    Dpad::with_sticks(sticks_cell(sticks))
}

fn abs(code: u16, value: i32) -> omega_zero::input::evdev::Ev {
    omega_zero::input::evdev::Ev {
        kind: omega_zero::input::evdev::EV_ABS,
        code,
        value,
    }
}

#[test]
fn the_left_stick_pushed_past_half_way_is_the_d_pad() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(pad.feed(abs(STICK_Y, -4096)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(pad.feed(abs(STICK_Y, 0)), vec![RawEvent::Up(Btn::Up)]);
    assert_eq!(
        pad.feed(abs(STICK_Y, 4096)),
        vec![RawEvent::Down(Btn::Down)]
    );
    assert_eq!(pad.feed(abs(STICK_Y, 0)), vec![RawEvent::Up(Btn::Down)]);
    assert_eq!(
        pad.feed(abs(STICK_X, -2048)),
        vec![RawEvent::Down(Btn::Left)]
    );
    assert_eq!(pad.feed(abs(STICK_X, 0)), vec![RawEvent::Up(Btn::Left)]);
    assert_eq!(
        pad.feed(abs(STICK_X, 2048)),
        vec![RawEvent::Down(Btn::Right)]
    );
    assert_eq!(pad.feed(abs(STICK_X, 0)), vec![RawEvent::Up(Btn::Right)]);
}

#[test]
fn a_stick_that_leans_less_than_half_way_presses_nothing() {
    let mut pad = pad_reading(Sticks::Left);
    for value in [0, 33, -33, 1000, -1000, 2047, -2047] {
        assert!(pad.feed(abs(STICK_X, value)).is_empty(), "x at {value}");
        assert!(pad.feed(abs(STICK_Y, value)).is_empty(), "y at {value}");
    }
}

#[test]
fn a_stick_that_wavers_at_the_edge_of_a_press_presses_one_time() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_X, 2048)),
        vec![RawEvent::Down(Btn::Right)]
    );
    for value in [2047, 2060, 1900, 2048, 1536, 4096, 1536] {
        assert!(pad.feed(abs(STICK_X, value)).is_empty(), "at {value}");
    }
    assert_eq!(pad.feed(abs(STICK_X, 1535)), vec![RawEvent::Up(Btn::Right)]);
    assert!(
        pad.feed(abs(STICK_X, 1900)).is_empty(),
        "a stick let go has to pass half way again to press"
    );
    assert_eq!(
        pad.feed(abs(STICK_X, -2048)),
        vec![RawEvent::Down(Btn::Left)]
    );
    for value in [-2047, -1536, -4096] {
        assert!(pad.feed(abs(STICK_X, value)).is_empty(), "at {value}");
    }
    assert_eq!(pad.feed(abs(STICK_X, -1535)), vec![RawEvent::Up(Btn::Left)]);
}

#[test]
fn a_stick_flicked_end_to_end_releases_before_it_presses() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_X, -4096)),
        vec![RawEvent::Down(Btn::Left)]
    );
    assert_eq!(
        pad.feed(abs(STICK_X, 4096)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)]
    );
}

#[test]
fn a_stick_pushed_to_a_corner_presses_both_of_its_directions() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_X, 2900)),
        vec![RawEvent::Down(Btn::Right)]
    );
    assert_eq!(pad.feed(abs(STICK_Y, -2900)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(pad.feed(abs(STICK_X, 0)), vec![RawEvent::Up(Btn::Right)]);
    assert_eq!(pad.feed(abs(STICK_Y, 0)), vec![RawEvent::Up(Btn::Up)]);
}

#[test]
fn the_stick_and_the_d_pad_held_the_same_way_are_one_press() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_X, -4096)),
        vec![RawEvent::Down(Btn::Left)]
    );
    assert!(pad.feed(abs(0x10, -1)).is_empty());
    assert!(
        pad.feed(abs(STICK_X, 0)).is_empty(),
        "the d-pad still holds Left"
    );
    assert_eq!(pad.feed(abs(0x10, 0)), vec![RawEvent::Up(Btn::Left)]);

    assert_eq!(pad.feed(abs(0x10, -1)), vec![RawEvent::Down(Btn::Left)]);
    assert!(pad.feed(abs(STICK_X, -4096)).is_empty());
    assert!(
        pad.feed(abs(0x10, 0)).is_empty(),
        "the stick still holds Left"
    );
    assert_eq!(pad.feed(abs(STICK_X, 0)), vec![RawEvent::Up(Btn::Left)]);
}

#[test]
fn the_d_pad_wins_over_a_stick_that_leans_the_other_way() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_X, 4096)),
        vec![RawEvent::Down(Btn::Right)]
    );
    assert_eq!(
        pad.feed(abs(0x10, -1)),
        vec![RawEvent::Up(Btn::Right), RawEvent::Down(Btn::Left)],
        "Left and Right were held at one time"
    );
    assert_eq!(
        pad.feed(abs(0x10, 0)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)],
        "the stick still leans right"
    );
    assert_eq!(pad.feed(abs(0x10, -1)).len(), 2);
    assert!(
        pad.feed(abs(STICK_X, 0)).is_empty(),
        "the d-pad holds Left, and the stick let go of Right, which was not pressed"
    );
    assert_eq!(pad.feed(abs(0x10, 0)), vec![RawEvent::Up(Btn::Left)]);
}

#[test]
fn the_d_pad_wins_over_a_stick_that_leans_the_other_way_up_and_down_too() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_Y, 4096)),
        vec![RawEvent::Down(Btn::Down)]
    );
    assert_eq!(
        pad.feed(abs(0x11, -1)),
        vec![RawEvent::Up(Btn::Down), RawEvent::Down(Btn::Up)]
    );
    assert_eq!(
        pad.feed(abs(STICK_Y, -4096)),
        vec![],
        "the stick came over to the side the d-pad holds"
    );
    assert!(pad.feed(abs(0x11, 0)).is_empty(), "the stick holds Up now");
    assert_eq!(pad.feed(abs(STICK_Y, 0)), vec![RawEvent::Up(Btn::Up)]);
}

#[test]
fn the_d_pad_one_way_and_the_stick_another_are_two_presses() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(pad.feed(abs(0x10, -1)), vec![RawEvent::Down(Btn::Left)]);
    assert_eq!(pad.feed(abs(STICK_Y, -4096)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(pad.feed(abs(0x10, 0)), vec![RawEvent::Up(Btn::Left)]);
    assert_eq!(pad.feed(abs(STICK_Y, 0)), vec![RawEvent::Up(Btn::Up)]);
}

#[test]
fn a_stick_value_far_out_of_range_is_a_press_and_not_a_panic() {
    let mut pad = pad_reading(Sticks::Left);
    assert_eq!(
        pad.feed(abs(STICK_X, i32::MIN)),
        vec![RawEvent::Down(Btn::Left)]
    );
    assert_eq!(
        pad.feed(abs(STICK_X, i32::MAX)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)]
    );
}

fn stick_tree(abs_caps: &str, packets: &[[u8; EVENT_BYTES]]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
    fs::create_dir_all(&dev).unwrap();
    fs::write(dev.join("event1"), packets.concat()).unwrap();
    write(&sys.join("event1/device/name"), "ANBERNIC-keys\n");
    write(
        &sys.join("event1/device/capabilities/key"),
        "1000000000000 0 0 0 0\n",
    );
    write(&sys.join("event1/device/capabilities/abs"), abs_caps);
    d
}

fn polled(d: &tempfile::TempDir, want: usize) -> Vec<RawEvent> {
    use omega_input::InputSource;
    let mut input = omega_zero::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
        d.path(),
        false,
    );
    let mut got = Vec::new();
    for _ in 0..200 {
        got.extend(input.poll(0));
        if got.len() >= want {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    got.retain(|e| !matches!(e, RawEvent::Down(Btn::Lid) | RawEvent::Up(Btn::Lid)));
    got
}

const EV_ABS: u16 = 0x03;

#[test]
fn the_pad_of_an_h700_handheld_has_its_left_stick_read_until_settings_says_otherwise() {
    // The mask the RG34XX SP's pad gives: axes 2 to 5 and the hat.
    let d = stick_tree(
        "3003c\n",
        &[
            packet(EV_ABS, STICK_X, -4096),
            packet(EV_SYN, 0, 0),
            packet(EV_ABS, STICK_X, 0),
            packet(EV_ABS, 0x11, 1),
        ],
    );
    assert_eq!(
        polled(&d, 3),
        vec![
            RawEvent::Down(Btn::Left),
            RawEvent::Up(Btn::Left),
            RawEvent::Down(Btn::Down)
        ]
    );
}

#[test]
fn a_pad_with_its_left_stick_on_other_axes_has_axes_2_to_5_left_alone() {
    // A gamepad of another make: ABS_X and ABS_Y too, and a trigger on axis 2 that rests high.
    let d = stick_tree(
        "3003f\n",
        &[
            packet(EV_ABS, STICK_X, 32768),
            packet(EV_ABS, STICK_Y, 32768),
            packet(EV_KEY, CODE_R1, 1),
        ],
    );
    assert_eq!(polled(&d, 1), vec![RawEvent::Down(Btn::R1)]);
}

#[test]
fn a_node_with_no_axes_named_has_no_stick() {
    let d = stick_tree("0\n", &[]);
    let node = d.path().join("dev/input/event1");
    let sys = d.path().join("sys/class/input");
    assert!(!omega_zero::input::evdev::has_sticks(&sys, &node));
    fs::remove_file(sys.join("event1/device/capabilities/abs")).unwrap();
    assert!(!omega_zero::input::evdev::has_sticks(&sys, &node));
    assert!(!omega_zero::input::evdev::has_sticks(
        &sys,
        &d.path().join("dev/input/event9")
    ));
}

#[test]
fn a_pad_with_no_sticks_keeps_its_d_pad() {
    let mut pad = Dpad::default();
    assert!(pad.feed(abs(STICK_X, 4096)).is_empty());
    assert_eq!(pad.feed(abs(0x10, 1)), vec![RawEvent::Down(Btn::Right)]);
}

#[test]
fn with_the_left_stick_picked_the_right_one_presses_nothing() {
    let mut pad = pad_reading(Sticks::Left);
    for code in [RIGHT_X, RIGHT_Y] {
        for value in [-4096, 4096, 0] {
            assert!(
                pad.feed(abs(code, value)).is_empty(),
                "{code:#x} at {value}"
            );
        }
    }
    assert_eq!(
        pad.feed(abs(STICK_X, 4096)),
        vec![RawEvent::Down(Btn::Right)]
    );
}

#[test]
fn with_the_right_stick_picked_it_is_the_d_pad_and_the_left_one_presses_nothing() {
    let mut pad = pad_reading(Sticks::Right);
    for code in [STICK_X, STICK_Y] {
        for value in [-4096, 4096, 0] {
            assert!(
                pad.feed(abs(code, value)).is_empty(),
                "{code:#x} at {value}"
            );
        }
    }
    assert_eq!(pad.feed(abs(RIGHT_Y, -4096)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(pad.feed(abs(RIGHT_Y, 0)), vec![RawEvent::Up(Btn::Up)]);
    assert_eq!(
        pad.feed(abs(RIGHT_Y, 2048)),
        vec![RawEvent::Down(Btn::Down)]
    );
    assert_eq!(pad.feed(abs(RIGHT_Y, 1535)), vec![RawEvent::Up(Btn::Down)]);
    assert_eq!(
        pad.feed(abs(RIGHT_X, -2048)),
        vec![RawEvent::Down(Btn::Left)]
    );
    assert_eq!(
        pad.feed(abs(RIGHT_X, 4096)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)]
    );
    assert_eq!(pad.feed(abs(RIGHT_X, 0)), vec![RawEvent::Up(Btn::Right)]);
}

#[test]
fn the_right_stick_wavering_at_the_edge_of_a_press_presses_one_time() {
    let mut pad = pad_reading(Sticks::Right);
    for (code, on, off) in [
        (RIGHT_X, Btn::Right, Btn::Left),
        (RIGHT_Y, Btn::Down, Btn::Up),
    ] {
        assert_eq!(pad.feed(abs(code, 2048)), vec![RawEvent::Down(on)]);
        for value in [2047, 1536, 4096, 1536] {
            assert!(
                pad.feed(abs(code, value)).is_empty(),
                "{code:#x} at {value}"
            );
        }
        assert_eq!(pad.feed(abs(code, 1535)), vec![RawEvent::Up(on)]);
        assert!(pad.feed(abs(code, 2047)).is_empty(), "{code:#x}");
        assert_eq!(pad.feed(abs(code, -2048)), vec![RawEvent::Down(off)]);
        assert!(pad.feed(abs(code, -1536)).is_empty(), "{code:#x}");
        assert_eq!(pad.feed(abs(code, 0)), vec![RawEvent::Up(off)]);
    }
}

#[test]
fn a_stick_the_card_has_off_presses_nothing_from_the_first_event_read() {
    use omega_input::InputSource;
    let d = stick_tree(
        "3003c\n",
        &[
            packet(EV_ABS, STICK_X, 4096),
            packet(EV_ABS, RIGHT_Y, -4096),
            packet(EV_KEY, CODE_R1, 1),
        ],
    );
    let open = |sticks| {
        let mut input = omega_zero::input::DeviceInput::open_with(
            &d.path().join("dev/input"),
            &d.path().join("sys/class/input"),
            d.path(),
            false,
            sticks,
        );
        let mut got = Vec::new();
        for _ in 0..200 {
            got.extend(input.poll(0));
            if got.contains(&RawEvent::Down(Btn::R1)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        got.retain(|e| !matches!(e, RawEvent::Down(Btn::Lid) | RawEvent::Up(Btn::Lid)));
        got
    };
    assert_eq!(open(Sticks::Off), vec![RawEvent::Down(Btn::R1)]);
    assert_eq!(
        open(Sticks::Right),
        vec![RawEvent::Down(Btn::Up), RawEvent::Down(Btn::R1)]
    );
    assert_eq!(
        open(Sticks::Both),
        vec![
            RawEvent::Down(Btn::Right),
            RawEvent::Down(Btn::Up),
            RawEvent::Down(Btn::R1)
        ]
    );
}

#[test]
fn a_pad_with_abs_x_or_abs_y_is_not_read_as_having_sticks() {
    for mask in ["3003d\n", "3003e\n", "3003f\n"] {
        let d = stick_tree(mask, &[]);
        let (dev, sys) = (d.path().join("dev/input"), d.path().join("sys/class/input"));
        assert!(
            !omega_zero::input::evdev::has_sticks(&sys, &dev.join("event1")),
            "{mask:?}"
        );
        let input = omega_zero::input::DeviceInput::open_in(&dev, &sys, d.path(), false);
        assert!(!input.has_sticks(), "{mask:?}");
    }
}

#[test]
fn with_both_sticks_picked_either_is_the_d_pad_and_the_two_are_one_press() {
    let mut pad = pad_reading(Sticks::Both);
    assert_eq!(
        pad.feed(abs(STICK_X, -4096)),
        vec![RawEvent::Down(Btn::Left)]
    );
    assert!(pad.feed(abs(RIGHT_X, -4096)).is_empty());
    assert!(
        pad.feed(abs(STICK_X, 0)).is_empty(),
        "the right stick still holds Left"
    );
    assert_eq!(pad.feed(abs(RIGHT_X, 0)), vec![RawEvent::Up(Btn::Left)]);
    assert_eq!(
        pad.feed(abs(RIGHT_Y, 4096)),
        vec![RawEvent::Down(Btn::Down)]
    );
    assert_eq!(
        pad.feed(abs(STICK_X, 4096)),
        vec![RawEvent::Down(Btn::Right)]
    );
    assert_eq!(pad.feed(abs(RIGHT_Y, 0)), vec![RawEvent::Up(Btn::Down)]);
    assert_eq!(pad.feed(abs(STICK_X, 0)), vec![RawEvent::Up(Btn::Right)]);
}

#[test]
fn two_sticks_that_lean_opposite_ways_press_the_left_sticks_way_alone() {
    let mut pad = pad_reading(Sticks::Both);
    assert_eq!(
        pad.feed(abs(RIGHT_X, 4096)),
        vec![RawEvent::Down(Btn::Right)]
    );
    assert_eq!(
        pad.feed(abs(STICK_X, -4096)),
        vec![RawEvent::Up(Btn::Right), RawEvent::Down(Btn::Left)],
        "Left and Right were held at one time"
    );
    assert_eq!(
        pad.feed(abs(STICK_X, 0)),
        vec![RawEvent::Up(Btn::Left), RawEvent::Down(Btn::Right)],
        "the right stick still leans right"
    );
    assert_eq!(
        pad.feed(abs(0x10, -1)),
        vec![RawEvent::Up(Btn::Right), RawEvent::Down(Btn::Left)],
        "the d-pad did not win over a stick"
    );
}

#[test]
fn with_the_sticks_off_neither_presses_and_the_d_pad_still_does() {
    let mut pad = pad_reading(Sticks::Off);
    for code in [STICK_X, STICK_Y, RIGHT_X, RIGHT_Y] {
        for value in [-4096, 4096, 0] {
            assert!(
                pad.feed(abs(code, value)).is_empty(),
                "{code:#x} at {value}"
            );
        }
    }
    assert_eq!(pad.feed(abs(0x11, -1)), vec![RawEvent::Down(Btn::Up)]);
    assert_eq!(pad.feed(abs(0x11, 0)), vec![RawEvent::Up(Btn::Up)]);
}

#[test]
fn a_stick_held_when_it_is_turned_off_lets_go_with_the_pads_next_move() {
    let cell = sticks_cell(Sticks::Left);
    let mut pad = Dpad::with_sticks(cell.clone());
    assert_eq!(
        pad.feed(abs(STICK_X, 4096)),
        vec![RawEvent::Down(Btn::Right)]
    );
    cell.store(Sticks::Off.index(), std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        pad.feed(abs(STICK_X, 3000)),
        vec![RawEvent::Up(Btn::Right)],
        "Right stayed held by a stick that is off"
    );
    assert!(
        pad.feed(abs(STICK_X, 0)).is_empty(),
        "Right was let go twice"
    );
    assert!(pad.feed(abs(STICK_X, 4096)).is_empty());
}

#[test]
fn a_stick_that_leans_when_it_is_turned_on_presses_with_the_pads_next_move() {
    let cell = sticks_cell(Sticks::Left);
    let mut pad = Dpad::with_sticks(cell.clone());
    assert!(pad.feed(abs(RIGHT_Y, -4096)).is_empty());
    assert_eq!(
        pad.feed(abs(STICK_X, 4096)),
        vec![RawEvent::Down(Btn::Right)]
    );
    cell.store(Sticks::Right.index(), std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        pad.feed(abs(0x10, 0)),
        vec![RawEvent::Up(Btn::Right), RawEvent::Down(Btn::Up)],
        "a d-pad report did not bring the new choice in"
    );
    cell.store(Sticks::Both.index(), std::sync::atomic::Ordering::Relaxed);
    assert_eq!(pad.feed(abs(RIGHT_X, 0)), vec![RawEvent::Down(Btn::Right)]);
}

#[test]
fn the_choice_of_sticks_reaches_a_pad_that_is_open() {
    use omega_input::InputSource;
    // A FIFO stands in for the node, so the reader stays on it as on a real pad.
    let d = stick_tree("3003c\n", &[]);
    let node = d.path().join("dev/input/event1");
    fs::remove_file(&node).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&node).status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("skipping: no mkfifo on this host");
        return;
    }
    let mut input = omega_zero::input::DeviceInput::open_in(
        &d.path().join("dev/input"),
        &d.path().join("sys/class/input"),
        d.path(),
        false,
    );
    assert!(input.has_sticks());
    let mut pipe = fs::OpenOptions::new().write(true).open(&node).unwrap();
    let mut send =
        |input: &mut omega_zero::input::DeviceInput, packets: &[[u8; EVENT_BYTES]], want: usize| {
            use std::io::Write;
            pipe.write_all(&packets.concat()).unwrap();
            pipe.flush().unwrap();
            let mut got = Vec::new();
            for _ in 0..200 {
                got.extend(input.poll(0));
                got.retain(|e| !matches!(e, RawEvent::Down(Btn::Lid) | RawEvent::Up(Btn::Lid)));
                if got.len() >= want {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            got
        };
    assert_eq!(
        send(&mut input, &[packet(EV_ABS, STICK_X, 4096)], 1),
        vec![RawEvent::Down(Btn::Right)],
        "a pad just opened does not read the left stick"
    );
    assert_eq!(
        send(&mut input, &[packet(EV_ABS, STICK_X, 0)], 1),
        vec![RawEvent::Up(Btn::Right)]
    );
    input.set_sticks(Sticks::Right);
    assert_eq!(
        send(
            &mut input,
            &[
                packet(EV_ABS, STICK_X, 4096),
                packet(EV_ABS, STICK_X, 0),
                packet(EV_ABS, RIGHT_X, -4096),
            ],
            1
        ),
        vec![RawEvent::Down(Btn::Left)],
        "the pad did not take the new choice"
    );
}

#[test]
fn a_pad_with_only_one_stick_on_axes_2_and_3_is_not_read_as_having_sticks() {
    let d = stick_tree("3000c\n", &[]);
    assert!(!omega_zero::input::evdev::has_sticks(
        &d.path().join("sys/class/input"),
        &d.path().join("dev/input/event1")
    ));
}

#[test]
fn a_stick_axis_is_traced_as_the_axis_it_is() {
    let line = |code| omega_zero::input::trace::event_line("event1", 9, abs(code, -4096));
    assert!(line(STICK_X).contains("left stick x"), "{}", line(STICK_X));
    assert!(line(STICK_Y).contains("left stick y"), "{}", line(STICK_Y));
    assert!(line(RIGHT_X).contains("right stick x"), "{}", line(RIGHT_X));
    assert!(line(RIGHT_Y).contains("right stick y"), "{}", line(RIGHT_Y));
    assert!(line(0x00).contains("ignored"), "{}", line(0x00));
}
