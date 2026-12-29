// SPDX-License-Identifier: BUSL-1.1
//! What a person, or a script, does with a keyboard and a pointer.

/// A place on a display, in its pixels from the top left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    /// The display's name.
    pub display: String,
    pub x: u64,
    pub y: u64,
}

/// A pointer's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Button {
    const ALL: [Self; 5] = [
        Self::Left,
        Self::Right,
        Self::Middle,
        Self::Back,
        Self::Forward,
    ];

    pub(crate) fn number(self) -> u64 {
        self as u64
    }

    pub(crate) fn numbered(number: u64) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|button| button.number() == number)
    }
}

/// One thing done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// A key pressed or released: the one in this place on a keyboard, whatever is printed on it, by its
    /// USB HID usage on the keyboard page.
    Key { code: u64, down: bool },
    /// A key pressed and let go at once. It is how to send a key that repeats while it is held, each time it
    /// does: the repeats then stop when the connection is lost, before anyone has noticed that it is.
    Tap { code: u64 },
    /// Text typed, whatever keyboard either computer has.
    Text(String),
    /// The pointer moved.
    Move(Point),
    /// A button pressed or released. It says where, so that it lands there when others move the pointer
    /// too.
    Button {
        at: Point,
        button: Button,
        down: bool,
    },
    /// The wheel turned, in 120ths of a notch: across is positive to the right, and along downwards.
    Scroll { at: Point, across: i64, along: i64 },
}

/// A key or a button that can be held down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Held {
    Key(u64),
    Button(Button),
}

impl Input {
    /// The key or button this presses or releases, and whether it presses it.
    pub(crate) fn holds(&self) -> Option<(Held, bool)> {
        match *self {
            Self::Key { code, down } => Some((Held::Key(code), down)),
            Self::Button { button, down, .. } => Some((Held::Button(button), down)),
            _ => None,
        }
    }

    /// Where the pointer is after this, if this says.
    pub(crate) fn at(&self) -> Option<&Point> {
        match self {
            Self::Move(at) | Self::Button { at, .. } | Self::Scroll { at, .. } => Some(at),
            Self::Key { .. } | Self::Tap { .. } | Self::Text(_) => None,
        }
    }
}

impl Held {
    /// Whether several users can hold it: Shift, Control, Alt or Super, which change what each of them does.
    pub(crate) fn is_shared(self) -> bool {
        matches!(self, Self::Key(0xe0..=0xe7))
    }

    /// What releases this, with the pointer last at `at`. A button is only held once the pointer has
    /// been somewhere.
    pub(crate) fn release(self, at: Option<&Point>) -> Option<Input> {
        match self {
            Self::Key(code) => Some(Input::Key { code, down: false }),
            Self::Button(button) => at.map(|at| Input::Button {
                at: at.clone(),
                button,
                down: false,
            }),
        }
    }
}
