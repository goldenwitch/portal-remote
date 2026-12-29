// SPDX-License-Identifier: BUSL-1.1
//! What a pointer does on the text console, by the kernel's own means: it selects and pastes text, or is told to
//! a program that asks for the mouse.
//!
//! A virtual pointer wouldn't do. What serves the mouse on a console, `gpm`, takes only how far one has moved, so a
//! place would be lost.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use crate::Button;

/// How long after a click another in the same place is one more of the same, as for a word and then a line.
const AGAIN: Duration = Duration::from_millis(500);

/// A character's place, across and down, from 1.
type Cell = (u16, u16);

/// What the pointer is doing on the console.
#[derive(Default)]
pub struct Mouse {
    /// Where the left button went down, while it is.
    from: Option<Cell>,
    /// The last press of it: when, where, and how many there have been there one after another.
    last: Option<(Instant, Cell, u16)>,
}

impl Mouse {
    /// The pointer is at the pixel `x`, `y`.
    pub fn moved(&self, (x, y): (u64, u64)) -> Result<(), String> {
        let Some(from) = self.from else {
            return Ok(());
        };
        let console = Console::open()?;
        console.select(from, console.cell(x, y)?, CHARACTERS)
    }

    /// `button` goes down or up at the pixel `x`, `y`. The left one selects text and the others paste it.
    pub fn pressed(
        &mut self,
        (x, y): (u64, u64),
        button: Button,
        down: bool,
    ) -> Result<(), String> {
        let console = Console::open()?;
        let at = console.cell(x, y)?;
        if console.is_told() {
            self.from = None;
            return console.tell(at, button, down);
        }
        match (button, down) {
            (Button::Left, true) => {
                let now = Instant::now();
                let times = match self.last {
                    Some((when, there, times)) if there == at && now - when < AGAIN => times + 1,
                    _ => 0,
                };
                self.last = Some((now, at, times));
                self.from = Some(at);
                match times % 3 {
                    0 => console.unselect(),
                    more => console.select(at, at, more),
                }
            }
            (Button::Left, false) => match self.from.take() {
                Some(from) if from != at => console.select(from, at, CHARACTERS),
                _ => Ok(()),
            },
            (Button::Middle | Button::Right, true) => console.paste(),
            (Button::Middle | Button::Right, false) => Ok(()),
            (Button::Back | Button::Forward, _) => {
                Err("the console has no use for this button".to_owned())
            }
        }
    }
}

/// `TIOCLINUX`, what it is asked, and how it selects, from the kernel's `linux/tiocl.h`.
const ASK: libc::Ioctl = 0x541c;
const SELECT: u8 = 2;
const PASTE: u8 = 3;
const IS_TOLD: u8 = 7;
const CHARACTERS: u16 = 0;
const UNSELECT: u16 = 4;
const TELL: u16 = 16;

/// The console that is shown.
struct Console(File);

impl Console {
    fn open() -> Result<Self, String> {
        let console = File::open("/dev/tty0");
        console
            .map(Self)
            .map_err(|_| "this computer has no console".to_owned())
    }

    /// The character at a pixel. The kernel takes one past the last for the last.
    fn cell(&self, x: u64, y: u64) -> Result<Cell, String> {
        /// `KDFONTOP`, and its `KD_FONT_OP_GET`, from the kernel's `linux/kd.h`.
        const FONT: libc::Ioctl = 0x4b72;
        const GET: u32 = 1;
        /// `console_font_op`.
        #[repr(C)]
        struct Font {
            what: u32,
            flags: u32,
            /// The largest taken, and then what it is.
            width: u32,
            height: u32,
            count: u32,
            data: *mut u8,
        }
        let mut font = Font {
            what: GET,
            flags: 0,
            width: 64,
            height: 64,
            count: 0,
            data: std::ptr::null_mut(),
        };
        // SAFETY: the kernel reads and writes one `console_font_op`, which `Font` is laid out as, and which outlives
        // the call. With no data asked for, it writes nothing else.
        #[allow(unsafe_code)]
        let asked = unsafe { libc::ioctl(self.0.as_raw_fd(), FONT, &raw mut font) };
        if asked != 0 || font.width == 0 || font.height == 0 {
            return Err(
                "this computer doesn't say how large its console's characters are".to_owned(),
            );
        }
        let cell = |at: u64, of: u32| u16::try_from(at / u64::from(of) + 1).unwrap_or(u16::MAX);
        Ok((cell(x, font.width), cell(y, font.height)))
    }

    /// Whether a program on it asks to be told of the mouse.
    fn is_told(&self) -> bool {
        let mut asked = [IS_TOLD];
        self.ask(&mut asked).is_ok() && asked[0] != 0
    }

    /// Tells the program on it of a button, as terminals do: which went down, or that one went up.
    fn tell(&self, at: Cell, button: Button, down: bool) -> Result<(), String> {
        let number = match button {
            _ if !down => 3,
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
            Button::Back | Button::Forward => {
                return Err("the console has no use for this button".to_owned());
            }
        };
        self.select(at, at, TELL | number)
    }

    fn unselect(&self) -> Result<(), String> {
        self.select((1, 1), (1, 1), UNSELECT)
    }

    /// Selects from one character to another, in either order, `how` the kernel is told to.
    fn select(&self, from: Cell, to: Cell, how: u16) -> Result<(), String> {
        // What is asked, and right after it a `tiocl_selection`, which is five numbers.
        let mut asked = [SELECT; 11];
        let numbers = [from.0, from.1, to.0, to.1, how];
        for (into, number) in asked[1..].as_chunks_mut().0.iter_mut().zip(numbers) {
            *into = number.to_ne_bytes();
        }
        self.ask(&mut asked)
    }

    fn paste(&self) -> Result<(), String> {
        self.ask(&mut [PASTE])
    }

    fn ask(&self, asked: &mut [u8]) -> Result<(), String> {
        // SAFETY: the kernel reads what is asked, whose length it knows by the first byte, and writes at most that
        // byte. It outlives the call.
        #[allow(unsafe_code)]
        let done = unsafe { libc::ioctl(self.0.as_raw_fd(), ASK, asked.as_mut_ptr()) };
        if done < 0 {
            let why = std::io::Error::last_os_error();
            return Err(format!("the console did not take it: {why}"));
        }
        Ok(())
    }
}
