// SPDX-License-Identifier: BUSL-1.1
//! What a pointer does on the text console, by the kernel's own means: it selects and pastes text, or is told to
//! a program that asks for the mouse.
//!
//! A virtual pointer wouldn't do. What serves the mouse on a console, `gpm`, takes only how far one has moved, so a
//! place would be lost.

use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{Interest, unix::AsyncFd};

use crate::{Button, NotDone};

/// How long after a click another in the same place is one more of the same, as for a word and then a line.
const AGAIN: Duration = Duration::from_millis(500);

/// How long a program on the console has to take what is pasted.
const PATIENCE: Duration = Duration::from_secs(1);

/// A character's place, across and down, from 1.
type Cell = (u16, u16);

/// Where a pointer is, in the pixels of a display, and how large that is.
#[derive(Clone, Copy)]
pub struct Place {
    pub at: (u64, u64),
    pub size: (u64, u64),
}

/// What the pointer is doing on the console.
#[derive(Default)]
pub struct Mouse {
    /// What the left button selects, while it is down.
    drag: Option<Drag>,
    /// The last press of it: when, where, and how many there have been there one after another.
    last: Option<(Instant, Cell, u16)>,
    /// Whether something is still being pasted, though it was given up on.
    pasting: Arc<AtomicBool>,
}

struct Drag {
    from: Cell,
    /// Where it was last.
    to: Cell,
    /// By characters, words or lines.
    by: u16,
    /// The number of the console it is on, of those that can be switched between.
    on: i32,
}

impl Mouse {
    /// Selects nothing more, as where the button is let go of or a program has taken the console over.
    pub fn let_go(&mut self) {
        self.drag = None;
    }

    pub fn moved(&mut self, place: Place) -> Result<(), String> {
        let Some(drag) = &mut self.drag else {
            return Ok(());
        };
        let console = Console::open()?;
        if console.number() != drag.on {
            self.drag = None;
            return Ok(());
        }
        let at = console.cell(place)?;
        // A hand moves a little as it clicks.
        if at == drag.to {
            return Ok(());
        }
        drag.to = at;
        console.select(drag.from, at, drag.by)
    }

    /// `button` goes down. The left one selects text and the others paste it.
    pub async fn pressed(&mut self, place: Place, button: Button) -> Result<(), NotDone> {
        let this = NotDone::This;
        let console = Console::open().map_err(this)?;
        let at = console.cell(place).map_err(this)?;
        if matches!(button, Button::Back | Button::Forward) {
            return Err(this("the console has no use for this button".to_owned()));
        }
        if console.is_told() {
            return console.tell(at, Some(button)).map_err(this);
        }
        if button != Button::Left {
            return console.paste(&self.pasting).await;
        }
        let now = Instant::now();
        let times = match self.last {
            Some((when, there, times)) if there == at && now - when < AGAIN => (times + 1) % 3,
            _ => 0,
        };
        self.last = Some((now, at, times));
        self.drag = Some(Drag {
            from: at,
            to: at,
            by: times,
            on: console.number(),
        });
        // A click alone selects nothing, and leaves what is selected.
        if times == 0 {
            return Ok(());
        }
        console.select(at, at, times).map_err(this)
    }

    /// `button` goes up. Nothing on the console stays down, so there is nothing that can go wrong.
    pub fn released(&mut self, place: Place, button: Button) {
        if button == Button::Left {
            let _ = self.moved(place);
            self.drag = None;
        }
        if !matches!(button, Button::Back | Button::Forward)
            && let Ok(console) = Console::open()
            && console.is_told()
            && let Ok(at) = console.cell(place)
        {
            let _ = console.tell(at, None);
        }
    }
}

/// `TIOCLINUX`, what it is asked, and how it selects, from the kernel's `linux/tiocl.h`. By characters is 0, by words 1
/// and by lines 2.
const ASK: libc::Ioctl = 0x541c;
const SELECT: u8 = 2;
const PASTE: u8 = 3;
const IS_TOLD: u8 = 7;
const NUMBER: u8 = 12;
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

    /// The character at a place. The kernel takes one past the last for the last.
    fn cell(&self, place: Place) -> Result<Cell, String> {
        let (width, height) = self.font()?;
        // The kernel turns the console on a panel that is built in sideways, or where it is told to: once for each
        // quarter clockwise. The point is turned back, so that it is across and down as the text is.
        let turned = fs::read_to_string("/sys/class/graphics/fbcon/rotate").unwrap_or_default();
        let ((x, y), (wide, high)) = (place.at, place.size);
        let from_right = wide.saturating_sub(x + 1);
        let from_bottom = high.saturating_sub(y + 1);
        let (across, down) = match turned.trim() {
            "1" => (y, from_right),
            "2" => (from_right, from_bottom),
            "3" => (from_bottom, x),
            _ => (x, y),
        };
        let cell = |at: u64, of: u32| u16::try_from(at / u64::from(of) + 1).unwrap_or(u16::MAX);
        Ok((cell(across, width), cell(down, height)))
    }

    /// How wide and high its characters are, in pixels.
    fn font(&self) -> Result<(u32, u32), String> {
        /// `KDFONTOP`, and its `KD_FONT_OP_GET_TALL`, which newer kernels have, and `KD_FONT_OP_GET`, from the
        /// kernel's `linux/kd.h`.
        const FONT: libc::Ioctl = 0x4b72;
        const GET: [u32; 2] = [5, 1];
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
        for what in GET {
            let mut font = Font {
                what,
                flags: 0,
                width: 64,
                height: 128,
                count: 0,
                data: std::ptr::null_mut(),
            };
            // SAFETY: the kernel reads and writes one `console_font_op`, which `Font` is laid out as, and which
            // outlives the call. With no data asked for, it writes nothing else.
            #[allow(unsafe_code)]
            let asked = unsafe { libc::ioctl(self.0.as_raw_fd(), FONT, &raw mut font) };
            if asked == 0 && font.width > 0 && font.height > 0 {
                return Ok((font.width, font.height));
            }
        }
        Err("this computer doesn't say how large its console's characters are".to_owned())
    }

    /// Whether a program on it asks to be told of the mouse.
    fn is_told(&self) -> bool {
        let mut asked = [IS_TOLD];
        self.ask(&mut asked).is_ok() && asked[0] != 0
    }

    /// Which of the consoles that can be switched between it is.
    fn number(&self) -> i32 {
        self.ask(&mut [NUMBER]).unwrap_or(-1)
    }

    /// Tells the program on it that a button went down, or that one went up, as terminals do.
    fn tell(&self, (across, down): Cell, button: Option<Button>) -> Result<(), String> {
        /// The furthest that can be told: a place is one byte, and past this it would be another key's.
        const FAR: u16 = 223;
        let number = match button {
            Some(_) if across > FAR || down > FAR => {
                return Err("the program on the console can't be told of a place so far".to_owned());
            }
            Some(Button::Left) => 0,
            Some(Button::Middle) => 1,
            Some(_) => 2,
            None => 3,
        };
        let at = (across.min(FAR), down.min(FAR));
        self.select(at, at, TELL | number)
    }

    /// Selects from one character to another, in either order, `how` the kernel is told to.
    fn select(&self, from: Cell, to: Cell, how: u16) -> Result<(), String> {
        // What is asked, and right after it a `tiocl_selection`, which is five numbers.
        let mut asked = [SELECT; 11];
        let numbers = [from.0, from.1, to.0, to.1, how];
        for (into, number) in asked[1..].as_chunks_mut().0.iter_mut().zip(numbers) {
            *into = number.to_ne_bytes();
        }
        self.ask(&mut asked).map(drop)
    }

    /// Pastes what is selected.
    async fn paste(&self, goes_on: &Arc<AtomicBool>) -> Result<(), NotDone> {
        if goes_on.swap(true, Ordering::SeqCst) {
            let why = "the program on the console isn't reading what was pasted before";
            return Err(NotDone::This(why.to_owned()));
        }
        // The kernel waits for a program that doesn't read, for as long as it doesn't, and keeps the keyboard from it
        // meanwhile. So another process asks, which can be ended.
        let mut pasting = Pasting::start(&self.0, goes_on.clone())
            .map_err(|error| NotDone::This(format!("nothing could be pasted: {error}")))?;
        let done = tokio::time::timeout(PATIENCE, async {
            while pasting.goes_on() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        });
        // Some of it may have been pasted, so it can't be said that none was.
        done.await.map_err(|_| {
            let why = "the program on the console isn't reading what is pasted";
            NotDone::All(why.to_owned())
        })
    }

    fn ask(&self, asked: &mut [u8]) -> Result<i32, String> {
        // SAFETY: the kernel reads what is asked, whose length it knows by the first byte, and writes at most that
        // byte. It outlives the call.
        #[allow(unsafe_code)]
        let done = unsafe { libc::ioctl(self.0.as_raw_fd(), ASK, asked.as_mut_ptr()) };
        if done < 0 {
            let why = std::io::Error::last_os_error();
            return Err(format!("the console did not take it: {why}"));
        }
        Ok(done)
    }
}

/// A process that pastes, which is ended when this is dropped.
struct Pasting {
    /// None once it has ended.
    process: Option<libc::pid_t>,
    goes_on: Arc<AtomicBool>,
}

impl Pasting {
    fn start(console: &File, goes_on: Arc<AtomicBool>) -> std::io::Result<Self> {
        let (console, asked) = (console.as_raw_fd(), [PASTE]);
        // SAFETY: the new process does nothing but three calls into the kernel, which is all that one made from a
        // program of several threads may do. What the second reads is in its own copy of the memory. By the first it
        // ends with this program.
        #[allow(unsafe_code)]
        let process = unsafe {
            let process = libc::fork();
            if process == 0 {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                libc::ioctl(console, ASK, asked.as_ptr());
                libc::_exit(0);
            }
            process
        };
        let mut pasting = Self {
            process: Some(process),
            goes_on,
        };
        if process < 0 {
            let why = std::io::Error::last_os_error();
            pasting.process = None;
            return Err(why);
        }
        Ok(pasting)
    }

    fn goes_on(&mut self) -> bool {
        let ended = self
            .process
            .is_some_and(|process| wait(process, libc::WNOHANG));
        if ended {
            self.process = None;
        }
        self.process.is_some()
    }
}

impl Drop for Pasting {
    fn drop(&mut self) {
        let goes_on = self.goes_on.clone();
        let Some(process) = self.process else {
            goes_on.store(false, Ordering::SeqCst);
            return;
        };
        // SAFETY: it is this program's own process, whose number is no other's until it is waited for.
        #[allow(unsafe_code)]
        unsafe {
            libc::kill(process, libc::SIGKILL)
        };
        // The kernel doesn't end one that waits behind what another program pastes, for as long as it does. So a
        // thread of its own waits for it.
        std::thread::spawn(move || {
            wait(process, 0);
            goes_on.store(false, Ordering::SeqCst);
        });
    }
}

/// Whether a process has ended, having waited for it unless `how` says not to.
fn wait(process: libc::pid_t, how: libc::c_int) -> bool {
    // SAFETY: nothing is written, as no status is asked for.
    #[allow(unsafe_code)]
    let ended = unsafe { libc::waitpid(process, std::ptr::null_mut(), how) };
    ended != 0
}

/// The kernel's word of each change to the text console that is shown.
pub struct News(AsyncFd<File>);

impl News {
    /// What it is told by, or none where the kernel doesn't tell, or not this program. It can wait for the kernel.
    pub fn open() -> Option<File> {
        // The characters on it. They are news until they are read, and again once one changes.
        File::open("/dev/vcsa").ok()
    }

    /// Of what [`News::open`] gave.
    ///
    /// # Panics
    ///
    /// Outside a Tokio runtime that has IO.
    pub fn of(console: File) -> Option<Self> {
        // SAFETY: a `File` gives the same descriptor for as long as it is there, and what it is put in keeps it open.
        #[allow(unsafe_code)]
        let news = unsafe { AsyncFd::register_with_interest(console, Interest::PRIORITY) };
        Some(Self(news.ok()?))
    }

    /// Has the next change told of. It can wait for the kernel.
    pub fn heard(&self) {
        let _ = self.0.get_ref().read_at(&mut [0; 4], 0);
    }
}

/// Waits until a change is told of, which is never where there is no word of any.
pub async fn changed(news: Option<&News>) {
    if let Some(news) = news
        && let Ok(mut told) = news.0.ready(Interest::PRIORITY).await
    {
        told.clear_ready();
        return;
    }
    std::future::pending().await
}
