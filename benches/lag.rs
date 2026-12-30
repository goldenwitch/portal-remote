// SPDX-License-Identifier: BUSL-1.1
//! How far the viewer lags behind the computer shown, with both in this program: what Portal Remote takes by itself,
//! and with Portal beneath it, before any network, screen or page. `cargo bench` reports it, for comparison.
//!
//! - **typed**: from a key sent to a picture that shows what it typed
//! - **behind**: while the whole display changes 60 times a second, how old each picture is as it arrives, and how
//!   many arrive
//! - **settled**: from the last of a few changes to a picture that is exactly it
//!
//! The display is made up: it says when it changes, and what it shows is ready beforehand. A real one also has to be
//! read, and looked at for changes.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use contracts_behaviors::testing::sides_as;
use contracts_behaviors::{Contracted, Session};
use portal::Portal;
use portal_dropspot::testing::{Community, settings};
use portal_remote::{
    Capture, Connection, Display, Image, Input, NoPicture, NotDone, Picture, Sharing, System,
    Viewer, remote, shown,
};
use tokio::sync::{Notify, watch};

/// How large the displays are.
const SIZES: [(u64, u64); 3] = [(1280, 800), (1920, 1080), (3840, 2160)];

/// What is on them: white text on black, or a picture with no two pixels alike, as of a video.
#[derive(Clone, Copy)]
enum Shows {
    Text,
    Video,
}

/// How long a picture is shown where 60 are in a second.
const FRAME: Duration = Duration::from_micros(16_667);

/// A character's size, in pixels.
const CELL: (usize, usize) = (8, 16);

/// A display made up in memory. Each picture has its number in its first pixel.
struct Screen {
    /// What it shows and was not read yet.
    now: Mutex<Option<Image>>,
    changed: Notify,
    size: (usize, usize),
    /// Twice as many rows as are shown, to scroll through.
    rows: Vec<u8>,
    /// What a key makes it show.
    typed: Mutex<Option<Image>>,
    /// When each picture was shown, by its number.
    shown: Mutex<Vec<Instant>>,
}

impl Screen {
    fn new((width, height): (u64, u64), shows: Shows) -> Arc<Self> {
        let size = (width as usize, height as usize);
        let mut random = 1u32;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random
        };
        // A line of text has as many characters as it happens to, each of its own dots.
        let ends: Vec<_> = (0..size.1 * 2 / CELL.1 + 1)
            .map(|_| next() as usize % size.0)
            .collect();
        let mut rows = Vec::with_capacity(size.0 * size.1 * 8);
        for y in 0..size.1 * 2 {
            for x in 0..size.0 {
                let pixel = match shows {
                    Shows::Video => next().to_le_bytes(),
                    Shows::Text if x < ends[y / CELL.1] && next().is_multiple_of(5) => [255; 4],
                    Shows::Text => [0, 0, 0, 255],
                };
                rows.extend(pixel);
            }
        }
        let screen = Self {
            now: Mutex::default(),
            changed: Notify::new(),
            size,
            rows,
            typed: Mutex::default(),
            shown: Mutex::default(),
        };
        screen.show(screen.scrolled(0));
        Arc::new(screen)
    }

    /// Its next picture, of its rows from `by` on.
    fn scrolled(&self, by: usize) -> Image {
        self.with(by, |_| ())
    }

    fn with(&self, by: usize, draw: impl FnOnce(&mut [u8])) -> Image {
        let row = self.size.0 * 4;
        let from = by % self.size.1 * row;
        let mut pixels = self.rows[from..from + self.size.1 * row].to_vec();
        draw(&mut pixels);
        let number = self.shown.lock().expect("whole").len() as u32;
        pixels[..3].copy_from_slice(&number.to_le_bytes()[..3]);
        Image::new(self.size.0 as u64, self.size.1 as u64, pixels).expect("its size")
    }

    /// Has the next key show one character more, in the second line.
    fn will_type(&self) {
        let at = self.shown.lock().expect("whole").len() % (self.size.0 / CELL.0);
        let typed = self.with(0, |pixels| {
            for y in CELL.1..CELL.1 * 2 {
                for x in at * CELL.0..(at + 1) * CELL.0 {
                    pixels[(y * self.size.0 + x) * 4 + 1] ^= 255;
                }
            }
        });
        *self.typed.lock().expect("whole") = Some(typed);
    }

    fn show(&self, image: Image) {
        *self.now.lock().expect("whole") = Some(image);
        self.shown.lock().expect("whole").push(Instant::now());
        self.changed.notify_one();
    }

    fn last(&self) -> usize {
        self.shown.lock().expect("whole").len() - 1
    }

    /// How long ago the picture with a number was shown.
    fn age(&self, number: usize) -> Duration {
        self.shown.lock().expect("whole")[number].elapsed()
    }
}

/// The number of a picture.
fn number(image: &Image) -> usize {
    let first = image.pixels();
    u32::from_le_bytes([first[0], first[1], first[2], 0]) as usize
}

struct Reading(Arc<Screen>);

impl Capture for Reading {
    async fn next(&mut self) -> Result<Image, NoPicture> {
        loop {
            if let Some(image) = self.0.now.lock().expect("whole").take() {
                return Ok(image);
            }
            self.0.changed.notified().await;
        }
    }
}

struct Computer(Arc<Screen>, watch::Sender<Vec<Display>>);

impl System for Computer {
    type Capture = Reading;

    fn displays(&self) -> watch::Receiver<Vec<Display>> {
        self.1.subscribe()
    }

    async fn open(&self, _display: &str) -> Result<Reading, NoPicture> {
        Ok(Reading(self.0.clone()))
    }

    async fn act(&self, input: Input) -> Result<(), NotDone> {
        let typed = self.0.typed.lock().expect("whole").take();
        if let (Input::Key { down: true, .. }, Some(typed)) = (input, typed) {
            self.0.show(typed);
        }
        Ok(())
    }
}

/// Both sides, over a session.
struct Both<S: Session> {
    viewer: Viewer<S>,
    screen: Arc<Screen>,
    _kept: (Sharing, Box<dyn std::any::Any>),
}

impl<S: Session> Both<S> {
    fn new(
        screen: Arc<Screen>,
        (one, to_viewer): (Contracted<S>, Connection),
        (other, to_shown): (Contracted<S>, Connection),
        kept: impl std::any::Any,
    ) -> Self {
        let computer = Computer(screen.clone(), watch::Sender::new(Vec::new()));
        let (bindings, sharing) = shown(Arc::new(computer), to_shown);
        let showing = bindings.run(other).expect("bindings");
        sharing.allow();
        let viewer = Viewer::new();
        let viewing = Viewer::<S>::bindings().run(one).expect("bindings");
        viewer.join(viewing.kinds(), to_viewer);
        Self {
            viewer,
            screen,
            _kept: (sharing, Box::new((kept, showing, viewing))),
        }
    }

    /// Waits until `picture` is the one with this number or a later one.
    async fn until(&self, picture: &mut Picture, wanted: usize) {
        loop {
            let latest = picture.latest();
            if latest.current && latest.image.is_some_and(|image| number(&image) >= wanted) {
                return;
            }
            assert!(picture.changed().await, "it goes on");
        }
    }

    async fn typed(&self, picture: &mut Picture, times: usize) -> Times {
        let mut took = Vec::new();
        for _ in 0..times {
            self.screen.will_type();
            let (next, sent) = (self.screen.last() + 1, Instant::now());
            self.viewer.send(Input::Tap { code: 4 }).expect("sent");
            self.until(picture, next).await;
            took.push(sent.elapsed());
        }
        Times::of(took)
    }

    /// How old each picture is while the display changes for `long`, and how many arrive in a second.
    async fn changing(&self, picture: &mut Picture, long: Duration) -> (Times, f64) {
        let (screen, began) = (self.screen.clone(), Instant::now());
        let changes = tokio::spawn(async move {
            let mut again = tokio::time::interval(FRAME);
            for by in (0..).step_by(CELL.1) {
                again.tick().await;
                if began.elapsed() >= long {
                    return;
                }
                screen.show(screen.scrolled(by));
            }
        });
        let mut ages = Vec::new();
        while !changes.is_finished() {
            // The last can come before it is known to be the last.
            let more = tokio::time::timeout(Duration::from_millis(100), picture.changed());
            if more.await.is_ok()
                && let Some(image) = picture.latest().image
            {
                ages.push(self.screen.age(number(&image)));
            }
        }
        let a_second = ages.len() as f64 / began.elapsed().as_secs_f64();
        (Times::of(ages), a_second)
    }

    async fn settled(&self, picture: &mut Picture, times: usize) -> Times {
        let mut took = Vec::new();
        for _ in 0..times {
            let mut shows = self.screen.scrolled(0);
            for by in 1..4 {
                tokio::time::sleep(FRAME).await;
                shows = self.screen.scrolled(by * CELL.1);
                self.screen.show(shows.clone());
            }
            let last = self.screen.last();
            self.until(picture, last).await;
            took.push(self.screen.age(last));
            let seen = picture.latest().image.expect("seen");
            assert!(*seen == shows, "it is exactly it");
        }
        Times::of(took)
    }
}

/// The middle one of some times, and the one that all but a twentieth are within.
struct Times(Duration, Duration);

impl Times {
    fn of(mut times: Vec<Duration>) -> Self {
        times.sort();
        let at = |part: usize| times.get(times.len() * part / 100).copied();
        Self(at(50).unwrap_or_default(), at(95).unwrap_or_default())
    }
}

impl std::fmt::Display for Times {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", ms(self.0), ms(self.1))
    }
}

fn ms(time: Duration) -> String {
    format!("{:.1}", time.as_secs_f64() * 1000.0)
}

async fn over_memory(screen: Arc<Screen>) -> Both<impl Session> {
    let sides = sides_as(&remote::contract(), remote::viewer::SIDE).await;
    let (one, other, session) = sides.expect("both sides");
    let (up, connection) = Connection::new();
    let sides = ((one, connection.clone()), (other, connection));
    Both::new(screen, sides.0, sides.1, (session, up))
}

async fn over_portals(screen: Arc<Screen>) -> Both<Portal> {
    let mut settings = settings(2);
    settings.extensions = contracts_portal::extensions(&remote::contract());
    settings.session = contracts_portal::session(&remote::contract(), settings.session);
    let community = Community::in_memory(settings).expect("a community");
    let (one, other) = (community.portal(), community.portal());
    let (one, other) = (one.expect("a portal"), other.expect("a portal"));
    let (to_viewer, to_shown) = (Connection::of(one.state()), Connection::of(other.state()));
    let (one, other) = tokio::join!(
        Contracted::start(one, remote::viewer::SIDE),
        Contracted::start(other, remote::shown::SIDE),
    );
    let sides = (one.expect("a side"), other.expect("a side"));
    Both::new(screen, (sides.0, to_viewer), (sides.1, to_shown), community)
}

async fn measure<S: Session>(
    over: &str,
    both: impl AsyncFn(Arc<Screen>) -> Both<S>,
    sizes: &[(u64, u64)],
    (times, long): (usize, Duration),
) {
    for size in sizes {
        for (what, shows) in [("text", Shows::Text), ("video", Shows::Video)] {
            let both = both(Screen::new(*size, shows)).await;
            both.viewer.ready().await.expect("let in");
            let mut picture = both.viewer.picture("main");
            both.until(&mut picture, 0).await;
            let typed = both.typed(&mut picture, times).await;
            let (behind, a_second) = both.changing(&mut picture, long).await;
            both.until(&mut picture, both.screen.last()).await;
            let settled = both.settled(&mut picture, times.div_ceil(10)).await;
            println!(
                "| {over} | {} by {} | {what} | {typed} | {behind} | {a_second:.0} | {settled} |",
                size.0, size.1
            );
        }
    }
}

#[tokio::main]
async fn main() {
    // `cargo test` runs it too, to see that it still works.
    let whole = std::env::args().any(|arg| arg == "--bench");
    let sizes = if whole { &SIZES[..] } else { &[(320, 200)] };
    let long = if whole {
        (60, Duration::from_secs(1))
    } else {
        (3, Duration::from_millis(200))
    };
    println!("Milliseconds: the middle one, and in brackets what 95 of 100 are within.\n");
    println!("| over | display | shows | typed | behind | pictures a second | settled |");
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    measure("memory", over_memory, sizes, long).await;
    measure("portals in memory", over_portals, sizes, long).await;
}
