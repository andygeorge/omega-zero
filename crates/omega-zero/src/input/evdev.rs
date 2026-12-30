use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use omega_input::{Btn, RawEvent};
use omega_store::Sticks;

pub const EVENT_BYTES: usize = 24;

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_SW: u16 = 0x05;
pub const SW_LID: u16 = 0x00;

pub const EV_ABS: u16 = 0x03;
pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;
pub const ABS_HAT0X: u16 = 0x10;
pub const ABS_HAT0Y: u16 = 0x11;

/// The sticks' axes, as the H700 handhelds' pad (`ANBERNIC-keys`) sends them: the left stick
/// across and down, then the right one.
pub const ABS_LEFT_X: u16 = 0x02;
pub const ABS_LEFT_Y: u16 = 0x03;
pub const ABS_RIGHT_X: u16 = 0x04;
pub const ABS_RIGHT_Y: u16 = 0x05;

/// How far a stick must lean to press its direction, and how far back it must come to let go.
/// The pad gives each axis as -4096 to 4096 with 0 at rest, so a press is half the throw. The gap
/// between the two keeps a thumb that rests near the edge from pressing again and again.
pub const STICK_PRESS: i32 = 2048;
pub const STICK_RELEASE: i32 = 1536;

/// Which sticks stand in for the d-pad, as Settings has it now: a [`Sticks`] by its index, which
/// the app writes and each thread that reads a pad looks at.
pub type SticksCell = Arc<AtomicU8>;

/// A cell that says `sticks`.
pub fn sticks_cell(sticks: Sticks) -> SticksCell {
    Arc::new(AtomicU8::new(sticks.index()))
}

/// The four directions, from the d-pad (a hat) and from the sticks that stand in for it. Each
/// axis keeps what the d-pad and each stick say, as -1, 0 or 1, and presses one direction for
/// all of them: the d-pad's when it is held, else the left stick's, else the right stick's, of
/// the sticks Settings has on. So no two of them press Left and Right at one time, and one let
/// go while another still holds presses nothing new.
///
/// A stick that is off is still followed, so one that leans when it is turned on presses, and
/// one that is held when it is turned off lets go, each with the pad's next move.
///
/// The default reads the d-pad alone. The sticks are read only for a node `has_sticks` knows.
#[derive(Default)]
pub struct Dpad {
    sticks: Option<SticksCell>,
    hat: [i32; 2],
    left: [i32; 2],
    right: [i32; 2],
    held: [i32; 2],
}

impl Dpad {
    /// A pad with sticks, of which those `sticks` says stand in for the d-pad.
    pub fn with_sticks(sticks: SticksCell) -> Self {
        Dpad {
            sticks: Some(sticks),
            ..Dpad::default()
        }
    }

    pub fn feed(&mut self, ev: Ev) -> Vec<RawEvent> {
        let has_sticks = self.sticks.is_some();
        match ev.code {
            ABS_HAT0X => self.hat[0] = ev.value.signum(),
            ABS_HAT0Y => self.hat[1] = ev.value.signum(),
            ABS_LEFT_X if has_sticks => self.left[0] = lean(self.left[0], ev.value),
            ABS_LEFT_Y if has_sticks => self.left[1] = lean(self.left[1], ev.value),
            ABS_RIGHT_X if has_sticks => self.right[0] = lean(self.right[0], ev.value),
            ABS_RIGHT_Y if has_sticks => self.right[1] = lean(self.right[1], ev.value),
            _ => return Vec::new(),
        }
        let on = self.sticks.as_ref().map_or(Sticks::Off, |cell| {
            Sticks::from_index(cell.load(Ordering::Relaxed))
        });
        let mut out = Vec::new();
        for (axis, ends) in [[Btn::Left, Btn::Right], [Btn::Up, Btn::Down]]
            .into_iter()
            .enumerate()
        {
            let (was, now) = (self.held[axis], self.pressed(axis, on));
            if now == was {
                continue;
            }
            self.held[axis] = now;
            let btn = |v: i32| ends[usize::from(v > 0)];
            if was != 0 {
                out.push(RawEvent::Up(btn(was)));
            }
            if now != 0 {
                out.push(RawEvent::Down(btn(now)));
            }
        }
        out
    }

    /// Which way `axis` is pressed with the sticks `on` standing in.
    fn pressed(&self, axis: usize, on: Sticks) -> i32 {
        let left = if on.left() { self.left[axis] } else { 0 };
        let right = if on.right() { self.right[axis] } else { 0 };
        [self.hat[axis], left, right]
            .into_iter()
            .find(|v| *v != 0)
            .unwrap_or(0)
    }
}

/// Which way a stick axis presses at `value`, given which way it pressed before.
fn lean(was: i32, value: i32) -> i32 {
    let limit = |side: i32| {
        if was == side {
            STICK_RELEASE
        } else {
            STICK_PRESS
        }
    };
    if value >= limit(1) {
        1
    } else if value <= -limit(-1) {
        -1
    } else {
        0
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Ev {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

pub fn decode(bytes: &[u8]) -> Option<Ev> {
    let packet: &[u8; EVENT_BYTES] = bytes.get(..EVENT_BYTES)?.try_into().ok()?;
    Some(Ev {
        kind: u16::from_le_bytes([packet[16], packet[17]]),
        code: u16::from_le_bytes([packet[18], packet[19]]),
        value: i32::from_le_bytes([packet[20], packet[21], packet[22], packet[23]]),
    })
}

pub fn to_raw(ev: Ev) -> Option<RawEvent> {
    let btn = match ev.kind {
        EV_KEY => code_to_btn(ev.code)?,
        EV_SW if ev.code == SW_LID => Btn::Lid,
        _ => return None,
    };
    match ev.value {
        0 => Some(RawEvent::Up(btn)),
        1 => Some(RawEvent::Down(btn)),
        _ => None,
    }
}

pub fn code_to_btn(code: u16) -> Option<Btn> {
    Some(match code {
        0x130 => Btn::A,
        0x131 => Btn::B,
        0x132 => Btn::Y,
        0x133 => Btn::X,
        0x134 => Btn::L1,
        0x135 => Btn::R1,
        0x136 => Btn::Select,
        0x137 => Btn::Start,
        0x138 => Btn::Menu,
        0x13a => Btn::L2,
        0x13b => Btn::R2,
        115 => Btn::VolUp,
        114 => Btn::VolDown,
        116 => Btn::Power,
        _ => return None,
    })
}

const WANTED: [u16; 15] = [
    0x130, 0x131, 0x132, 0x133, 0x134, 0x135, 0x136, 0x137, 0x138, 0x13a, 0x13b, 0x162, 115, 114,
    116,
];

pub use omega_power::has_bit;

pub fn pick_devices(dev: &Path, sys: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dev) else {
        return Vec::new();
    };
    let mut nodes: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("event"))
        })
        .collect();
    nodes.sort();
    nodes.retain(|node| {
        let Some(name) = node.file_name() else {
            return false;
        };
        wanted_node(&sys.join(name).join("device"))
    });
    nodes
}

fn wanted_node(device: &Path) -> bool {
    let cap = |file: &str| std::fs::read_to_string(device.join("capabilities").join(file));
    let keys = cap("key").unwrap_or_default();
    let lid = cap("sw").is_ok_and(|sw| has_bit(&sw, SW_LID));
    lid || WANTED.iter().any(|bit| has_bit(&keys, *bit))
}

/// Whether a node's axes 2 to 5 are the two sticks of an H700 pad. That pad has nothing on
/// `ABS_X` and `ABS_Y`. A gamepad of another make has its left stick on `ABS_X` and `ABS_Y`, and
/// its axes 2 to 5 are triggers and the right stick, often with a rest value that is not 0: read
/// as a stick, such an axis would hold a direction down for good.
pub fn has_sticks(sys: &Path, node: &Path) -> bool {
    let Some(name) = node.file_name() else {
        return false;
    };
    let Ok(abs) = std::fs::read_to_string(sys.join(name).join("device/capabilities/abs")) else {
        return false;
    };
    let has = |code: u16| has_bit(&abs, code);
    [ABS_LEFT_X, ABS_LEFT_Y, ABS_RIGHT_X, ABS_RIGHT_Y]
        .into_iter()
        .all(has)
        && !has(ABS_X)
        && !has(ABS_Y)
}

pub fn device_name(sys: &Path, node: &Path) -> String {
    node.file_name()
        .and_then(|n| std::fs::read_to_string(sys.join(n).join("device/name")).ok())
        .map(|n| n.trim().to_string())
        .unwrap_or_else(|| node.display().to_string())
}
