//! Which thumbstick stands in for the d-pad, as Settings > Pad > Sticks picks.

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Sticks {
    /// The left stick moves as the d-pad does, and the right one does nothing.
    #[default]
    Left,
    /// The right stick moves as the d-pad does, and the left one does nothing.
    Right,
    /// Either stick moves as the d-pad does.
    Both,
    /// Neither stick does anything.
    Off,
}

impl Sticks {
    /// The choices in the order the row steps through them.
    pub const ALL: [Sticks; 4] = [Sticks::Left, Sticks::Right, Sticks::Both, Sticks::Off];

    pub fn key(self) -> &'static str {
        match self {
            Sticks::Left => "left",
            Sticks::Right => "right",
            Sticks::Both => "both",
            Sticks::Off => "off",
        }
    }

    pub fn from_key(key: &str) -> Option<Sticks> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    /// The choice as its row prints it.
    pub fn label(self) -> &'static str {
        match self {
            Sticks::Left => "Left",
            Sticks::Right => "Right",
            Sticks::Both => "Both",
            Sticks::Off => "Off",
        }
    }

    /// The left stick is read.
    pub fn left(self) -> bool {
        matches!(self, Sticks::Left | Sticks::Both)
    }

    /// The right stick is read.
    pub fn right(self) -> bool {
        matches!(self, Sticks::Right | Sticks::Both)
    }

    /// The choice as one byte, for the threads that read the pad.
    pub fn index(self) -> u8 {
        self as u8
    }

    /// The choice `index` gave; a byte that is none of them reads as the default.
    pub fn from_index(index: u8) -> Sticks {
        Self::ALL
            .into_iter()
            .find(|s| s.index() == index)
            .unwrap_or_default()
    }
}
