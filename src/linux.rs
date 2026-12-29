// SPDX-License-Identifier: BUSL-1.1
//! A Linux computer that shows its console, such as Portal Rescue's: its displays are read from the kernel, and its
//! keys pressed by a keyboard and a pointer made for it. It needs root.
//!
//! No one way reads every display, so there are two, and each display is read by the first that can:
//!
//! - **KMS** (`kms.rs`) reads what a graphics driver is showing, with its layout. A computer that started by UEFI has
//!   a driver for this even where none knows its graphics card.
//! - **A framebuffer device** (`fbdev.rs`) is all there is of a display whose driver has no KMS. Of one that has, it
//!   is the console's own memory, and is read where the driver's can't be while the console is what is shown.
//!
//! While the console is what is shown, the pointer selects and pastes text there, or is told to the program that asks
//! for it (`console.rs`). A program that has taken the displays over gets it as that of a mouse.

mod console;
mod fbdev;
mod keys;
mod kms;
mod memory;
mod pixels;
mod uinput;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::runtime::Handle;
use tokio::sync::{Semaphore, watch};

use crate::{Capture, Display, Image, Input, NoPicture, NotDone, Point, System};
use kms::NotRead;
use pixels::Raw;
use uinput::Aim;

/// How long after something that may change a display it is read: a program takes a moment to draw, and so does the
/// kernel.
const SOON: Duration = Duration::from_millis(4);

/// How long after a display is read it is read again at the soonest, which is as long as most show a picture.
const FRAME: Duration = Duration::from_millis(16);

/// How long that becomes at most, where the kernel keeps telling of changes that none can be seen of.
const BUSY: Duration = Duration::from_millis(64);

/// How long at most until a display that doesn't change is read again. The kernel tells of what is written on the
/// console, and so of nearly each change to it, and of nothing that a program draws by itself.
const STILL_CONSOLE: Duration = Duration::from_millis(500);
const STILL: Duration = Duration::from_millis(100);

/// How often the displays are looked for.
const LOOK: Duration = Duration::from_secs(1);

/// How long a display is found to show nothing before the viewer is shown that. A program that takes it over shows
/// nothing for a moment.
const MOMENT: Duration = Duration::from_secs(1);

/// The displays, keyboard and pointer of this computer.
pub struct Linux {
    screens: Arc<Screens>,
    mouse: tokio::sync::Mutex<console::Mouse>,
    /// Or why this computer has no keyboard and pointer for it.
    hands: tokio::sync::Mutex<Result<uinput::Hands, String>>,
}

impl Linux {
    /// This computer. It looks for its displays from now on, in a Tokio task. Where no keyboard can be made for it,
    /// as where the program isn't root's, its displays are still shown and each input is told as not done, with why.
    ///
    /// # Panics
    ///
    /// Outside a Tokio runtime that has both time and IO.
    #[must_use]
    pub fn new() -> Self {
        // Without IO this panics here, and not once a display is opened.
        drop(console::News::open().and_then(console::News::of));
        let screens = Arc::new(Screens::default());
        screens.look();
        let looking = Arc::downgrade(&screens);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(screens) = looking.upgrade() else {
                    return;
                };
                if tokio::task::spawn_blocking(move || screens.look())
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
        Self {
            screens,
            mouse: tokio::sync::Mutex::default(),
            hands: tokio::sync::Mutex::new(uinput::Hands::new()),
        }
    }
}

/// The computer's displays.
#[derive(Default)]
struct Screens {
    cards: kms::Cards,
    displays: watch::Sender<Vec<Display>>,
    /// How the pointer is put on each display that it can be, by the display's name.
    aims: Mutex<HashMap<String, Aim>>,
    /// Told of each input, which may change a display.
    acted: watch::Sender<()>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("nothing panics holding it")
}

impl Screens {
    /// Finds the displays there are, each once.
    fn look(&self) {
        let (mut found, mut others) = (Vec::new(), Vec::new());
        // The hardware that something shows displays of.
        let mut hardware = Vec::new();
        for seen in self.cards.look() {
            if seen.is_back {
                fbdev::draw_console();
            }
            hardware.extend(seen.hardware);
            found.extend(seen.shown);
            others.extend(seen.dark);
        }
        for device in fbdev::devices() {
            hardware.extend(device.hardware().map(Path::to_owned));
            // One of a card's is the card's display again.
            if !device.is_of_a_card() {
                others.push(device.display());
            }
        }
        others.extend(without_a_driver(&hardware));
        found.extend(others.into_iter().map(|display| kms::Found {
            display,
            place: None,
        }));
        *locked(&self.aims) = uinput::aims(&found);
        let now: Vec<_> = found.into_iter().map(|found| found.display).collect();
        self.displays.send_if_modified(|before| {
            let changed = *before != now;
            *before = now;
            changed
        });
    }

    /// Where on a display that is shown a point is, or why it is on none.
    fn place(&self, at: &Point) -> Result<console::Place, String> {
        let displays = self.displays.borrow();
        let display = displays.iter().find(|it| it.name == at.display);
        match display.map(|display| &display.size) {
            Some(Ok(size)) if at.x < size.0 && at.y < size.1 => Ok(console::Place {
                at: (at.x, at.y),
                size: *size,
            }),
            Some(Ok(_)) => Err("it is past the display's edge".to_owned()),
            _ => Err(format!("there is no display {}", at.display)),
        }
    }

    /// What `display` shows, by the first way that can read it.
    fn read(&self, display: &str) -> Result<Raw, NotRead> {
        if let Some(card) = self.cards.open().iter().find(|card| card.has(display)) {
            return card.read(display).or_else(|not| match &not {
                // The console is on the card's only display, whose memory can't be read.
                NotRead::Unreadable { alone: true, .. } if fbdev::console_is_shown() => {
                    let hardware = card.hardware.as_deref();
                    let console = fbdev::devices().into_iter().find(|fb| fb.is_of(hardware));
                    console.and_then(|fb| fb.read().ok()).ok_or(not)
                }
                _ => Err(not),
            });
        }
        if self.cards.is_plugged_in(display) {
            return Err(NotRead::Nothing);
        }
        let device = own_device(display).ok_or(NotRead::Unplugged)?;
        device
            .read()
            .map_err(|why| NotRead::Unreadable { why, alone: true })
    }
}

/// The framebuffer device that is all there is of `display`.
fn own_device(display: &str) -> Option<fbdev::Device> {
    let mut devices = fbdev::devices().into_iter();
    devices.find(|fb| !fb.is_of_a_card() && fb.name() == display)
}

/// The graphics cards on the PCI bus that no driver works with, as displays that can't be shown. `working` is the
/// hardware that something shows displays of.
fn without_a_driver(working: &[PathBuf]) -> Vec<Display> {
    // What the firmware set up is shown by a driver for that alone, whose hardware is on no bus or is said to be
    // part of the card. It is on the card that the computer started on.
    let by_firmware = working
        .iter()
        .any(|hardware| !hardware.starts_with("/sys/devices/pci"));
    let entries = fs::read_dir("/sys/bus/pci/devices");
    let mut cards: Vec<_> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| fs::canonicalize(entry.path()).ok())
        .filter(|card| {
            let says = |what: &str| fs::read_to_string(card.join(what)).unwrap_or_default();
            // Class 3 is the display controllers, and 3.2 those with nothing to plug a display in to.
            let class = says("class");
            class.starts_with("0x03")
                && !class.starts_with("0x0302")
                && !working.iter().any(|hardware| hardware.starts_with(card))
                && !(by_firmware && says("boot_vga").trim() == "1")
        })
        .collect();
    cards.sort();
    cards.iter().map(|card| hidden(card)).collect()
}

fn hidden(card: &Path) -> Display {
    let at = card.file_name().unwrap_or_default().to_string_lossy();
    Display {
        name: format!("graphics-{at}"),
        label: "A graphics card".to_owned(),
        size: Err("no driver on this computer works with this graphics card".to_owned()),
    }
}

/// Runs what waits for the kernel away from the session's tasks. What no one waits for any more doesn't start, and
/// only so many run at once, since one that has started can't be cut short.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, NoPicture> {
    static ROOM: Semaphore = Semaphore::const_new(4);
    let room = ROOM.acquire().await.expect("it is never closed");
    let waiting = Arc::new(());
    let wanted = Arc::downgrade(&waiting);
    let done = tokio::task::spawn_blocking(move || {
        let _room = room;
        (wanted.strong_count() > 0).then(work)
    });
    let done = done.await.ok().flatten();
    drop(waiting);
    done.ok_or_else(|| NoPicture::Unreadable("the display could not be read".to_owned()))
}

impl Default for Linux {
    fn default() -> Self {
        Self::new()
    }
}

impl System for Linux {
    type Capture = Reading;

    fn displays(&self) -> watch::Receiver<Vec<Display>> {
        self.screens.displays.subscribe()
    }

    async fn open(&self, display: &str) -> Result<Reading, NoPicture> {
        let news = blocking(console::News::open).await?;
        Ok(Reading {
            screens: self.screens.clone(),
            acted: self.screens.acted.subscribe(),
            news: news.and_then(console::News::of).map(Arc::new),
            display: display.into(),
            last: Last::None,
            read: Instant::now(),
            pause: FRAME,
            is_told: false,
            nothing_since: None,
        })
    }

    async fn act(&self, input: Input) -> Result<(), NotDone> {
        let done = self.do_input(input).await;
        self.screens.acted.send_replace(());
        done
    }
}

impl Linux {
    async fn do_input(&self, input: Input) -> Result<(), NotDone> {
        if let Some(at) = input.at() {
            let mut mouse = self.mouse.lock().await;
            if fbdev::console_is_shown() && !self.lets_go_of_pointer(&input).await {
                let on = self.screens.place(at);
                return match input {
                    // A button that is let go is let go wherever it is.
                    Input::Button {
                        button,
                        down: false,
                        ..
                    } => {
                        match on {
                            Ok(place) => mouse.released(place, button),
                            Err(_) => mouse.let_go(),
                        }
                        Ok(())
                    }
                    Input::Button { button, .. } => {
                        mouse.pressed(on.map_err(NotDone::This)?, button).await
                    }
                    Input::Scroll { .. } => {
                        let why = "the console has nothing for the wheel to turn";
                        Err(NotDone::This(why.to_owned()))
                    }
                    _ => on
                        .and_then(|place| mouse.moved(place))
                        .map_err(NotDone::This),
                };
            }
            mouse.let_go();
        }
        let aim = input.at().map(|at| {
            let found = locked(&self.screens.aims).get(&at.display).copied();
            found.ok_or_else(|| {
                let known = self.screens.displays.borrow();
                let shown = known
                    .iter()
                    .any(|it| it.name == at.display && it.size.is_ok());
                if shown {
                    "this computer doesn't say where its displays are beside each other".to_owned()
                } else {
                    format!("there is no display {}", at.display)
                }
            })
        });
        match &mut *self.hands.lock().await {
            Ok(hands) => hands.act(input, aim).await,
            Err(why) => Err(NotDone::This(why.clone())),
        }
    }

    /// Whether an input lets go of a button that is down on the virtual pointer, as from before the console was shown.
    async fn lets_go_of_pointer(&self, input: &Input) -> bool {
        match input {
            Input::Button {
                button,
                down: false,
                ..
            } => {
                let hands = self.hands.lock().await;
                hands.as_ref().is_ok_and(|hands| hands.has_down(*button))
            }
            _ => false,
        }
    }
}

/// A display being read.
pub struct Reading {
    screens: Arc<Screens>,
    display: Arc<str>,
    acted: watch::Receiver<()>,
    news: Option<Arc<console::News>>,
    last: Last,
    /// When it was last read, and how long after that it is read again if nothing is told of before.
    read: Instant,
    pause: Duration,
    /// Whether it is read now because something was told of.
    is_told: bool,
    /// Since when it has been found to show nothing.
    nothing_since: Option<Instant>,
}

impl Reading {
    /// Waits until it may have changed. The longer it stays the same, the longer it waits.
    async fn pause(&mut self) {
        let told = async {
            tokio::select! {
                Ok(()) = self.acted.changed() => {}
                () = console::changed(self.news.as_deref()) => {}
            }
        };
        tokio::select! {
            () = tokio::time::sleep(self.pause.saturating_sub(self.read.elapsed())) => {}
            () = told => {
                self.is_told = true;
                if self.read.elapsed() > BUSY {
                    self.pause = FRAME;
                }
                self.pause = self.pause.min(BUSY);
                let rest = self.pause.saturating_sub(self.read.elapsed());
                tokio::time::sleep(rest.max(SOON)).await;
            }
        }
    }

    /// Sets how long it now waits, by whether it was found changed.
    fn found(&mut self, change: Change, console: bool) {
        let tells = console && self.news.is_some();
        let longest = if tells { STILL_CONSOLE } else { STILL };
        let is_news = match change {
            Change::None => false,
            // One to the console that isn't told of is its cursor's blinking, which nothing waits for.
            Change::Character => self.is_told || !tells,
            Change::More => true,
        };
        self.pause = if is_news {
            FRAME
        } else {
            (self.pause * 2).min(longest)
        };
        self.is_told = false;
        self.read = Instant::now();
    }

    /// Whether it has shown nothing for a while.
    fn is_dark(&mut self) -> bool {
        self.nothing_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            >= MOMENT
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        // The kernel takes a while to forget who it tells, which would hold up the session's other tasks.
        if let (Some(news), Ok(runtime)) = (self.news.take(), Handle::try_current()) {
            runtime.spawn_blocking(move || drop(news));
        }
    }
}

/// How much of a display was found changed.
enum Change {
    None,
    /// No more than a character of the console.
    Character,
    More,
}

/// What a display last gave.
#[derive(Clone)]
enum Last {
    None,
    /// As it was read.
    Shown(Arc<Raw>),
    /// Black, since nothing was shown on it.
    Nothing,
}

impl Capture for Reading {
    async fn next(&mut self) -> Result<Image, NoPicture> {
        let mut again = !matches!(self.last, Last::None);
        loop {
            if again {
                self.pause().await;
            }
            again = true;
            let (screens, display) = (self.screens.clone(), self.display.clone());
            let (last, news) = (self.last.clone(), self.news.clone());
            let read = blocking(move || {
                // What changes from here on is told of again.
                if let Some(news) = news {
                    news.heard();
                }
                let now = screens.read(&display)?;
                let change = match last {
                    Last::Shown(last) if *last == now => return Ok(None),
                    Last::Shown(last) if now.is_a_character_from(&last) => Change::Character,
                    _ => Change::More,
                };
                let image = now.image();
                Ok(Some((change, Arc::new(now), image)))
            });
            let read = read.await?;
            let console = blocking(fbdev::console_is_shown).await?;
            let (change, read) = match read {
                Ok(Some((change, now, image))) => (change, Ok(Some((now, image)))),
                Ok(None) => (Change::None, Ok(None)),
                Err(why) => (Change::None, Err(why)),
            };
            self.found(change, console);
            match read {
                Ok(now) => {
                    self.nothing_since = None;
                    if let Some((now, image)) = now {
                        let image = image.map_err(NoPicture::Unreadable)?;
                        if !matches!(&self.last, Last::Shown(last) if last.is_as_large_as(&now)) {
                            // The pointer is put on it by its size, so that has to be known as the picture is.
                            let screens = self.screens.clone();
                            blocking(move || screens.look()).await?;
                        }
                        self.last = Last::Shown(now);
                        return Ok(image);
                    }
                }
                Err(NotRead::Nothing) => {
                    let is_dark = self.is_dark();
                    let (width, height) = match &self.last {
                        // There is no picture of it to keep.
                        Last::None if is_dark => {
                            let why = "the computer shows nothing on this display";
                            return Err(NoPicture::Unreadable(why.to_owned()));
                        }
                        Last::Shown(last) if is_dark => (last.width as u64, last.height as u64),
                        _ => continue,
                    };
                    self.last = Last::Nothing;
                    if let Some(black) = Image::black(width, height) {
                        return Ok(black);
                    }
                }
                Err(NotRead::Unplugged) => return Err(NoPicture::Gone),
                Err(NotRead::Unreadable { why, .. }) => return Err(NoPicture::Unreadable(why)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Those that wait behind reads that take long, and are given up on, never start.
    #[tokio::test]
    async fn a_read_that_no_one_waits_for_does_not_start() {
        let started = Arc::new(AtomicUsize::new(0));
        let mut reads = tokio::task::JoinSet::new();
        for _ in 0..100 {
            let started = started.clone();
            reads.spawn(blocking(move || {
                started.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(100));
            }));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        reads.shutdown().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(started.load(Ordering::SeqCst) <= 4);
        assert_eq!(blocking(|| 5).await, Ok(5));
    }
}
