// SPDX-License-Identifier: BUSL-1.1
//! A made-up computer, and a session in memory whose connection can be lost for a while.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use contracts_behaviors::testing::within;
use contracts_behaviors::{Contracted, Side};
use contracts_portal::memory::{self, Memory};
use contracts_portal::{Ended, Session, Stream};
use portal::NotStarted;
use portal_remote::{
    Capture, Connection, Display, Image, Input, Latest, Layout, Link, NotDone, Picture, Point,
    Sharing, System, Viewer, ViewerInput, remote, shown,
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

/// A computer whose displays show what a test puts on them, and which notes what is done to it.
pub struct Computer {
    pub displays: watch::Sender<Vec<Display>>,
    screens: Mutex<HashMap<String, watch::Sender<Image>>>,
    done: Mutex<Vec<Input>>,
    /// How many times a display has been opened.
    pub opened: AtomicUsize,
    /// How many times one has been read.
    pub read: Arc<AtomicUsize>,
    pub layout: Mutex<Option<Layout>>,
    /// How long typing takes.
    pub typing: Mutex<Duration>,
    /// Whether letting go of key 4 panics.
    pub fragile: AtomicBool,
    /// How long a button's press goes on after the button is down.
    pub clicking: Mutex<Duration>,
    /// Whether letting go of key 4 is not done, once.
    pub sticky: AtomicBool,
}

thread_local! {
    /// How long what is written takes to arrive, for sessions started after it is set.
    pub static LATENCY: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

impl Computer {
    /// With the display `main`, of 100 by 70 pixels.
    pub fn new() -> Arc<Self> {
        let computer = Self {
            displays: watch::Sender::new(vec![display("main")]),
            screens: Mutex::default(),
            done: Mutex::default(),
            opened: AtomicUsize::new(0),
            read: Arc::default(),
            layout: Mutex::new(None),
            typing: Mutex::default(),
            fragile: AtomicBool::new(false),
            clicking: Mutex::default(),
            sticky: AtomicBool::new(false),
        };
        computer.show("main", image(100, 70, 1));
        Arc::new(computer)
    }

    /// Puts `image` on `display`.
    pub fn show(&self, display: &str, image: Image) {
        let mut screens = self.screens.lock().unwrap();
        match screens.get(display) {
            Some(screen) => drop(screen.send_replace(image)),
            None => drop(screens.insert(display.to_owned(), watch::Sender::new(image))),
        }
    }

    /// Unplugs `display`.
    pub fn unplug(&self, display: &str) {
        self.screens.lock().unwrap().remove(display);
    }

    /// How many displays are being read.
    pub fn reading(&self) -> usize {
        let screens = self.screens.lock().unwrap();
        screens.values().map(watch::Sender::receiver_count).sum()
    }

    /// What has been done since this was last asked.
    pub fn done(&self) -> Vec<Input> {
        std::mem::take(&mut self.done.lock().unwrap())
    }
}

/// Past the edge of every display there is.
pub const OFF: u64 = 5000;

fn input_at(input: &Input) -> Option<&Point> {
    match input {
        Input::Move(at) | Input::Button { at, .. } | Input::Scroll { at, .. } => Some(at),
        _ => None,
    }
}

pub fn display(name: &str) -> Display {
    Display {
        name: name.to_owned(),
        label: format!("The {name} display"),
        size: Ok((100, 70)),
    }
}

/// An image whose pixels depend on `seed`.
pub fn image(width: u64, height: u64, seed: u64) -> Image {
    let pixels = (0..width * height * 4).map(|at| ((at * seed) % 251) as u8);
    Image::new(width, height, pixels.collect()).expect("an image")
}

pub fn key(code: u64, down: bool) -> Input {
    Input::Key { code, down }
}

impl System for Computer {
    type Capture = Reading;

    fn displays(&self) -> watch::Receiver<Vec<Display>> {
        self.displays.subscribe()
    }

    async fn open(&self, display: &str) -> Result<Reading, String> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let screens = self.screens.lock().unwrap();
        let screen = screens
            .get(display)
            .ok_or_else(|| format!("there is no display {display}"))?;
        let mut reading = Reading(screen.subscribe(), self.read.clone());
        reading.0.mark_changed();
        Ok(reading)
    }

    async fn act(&self, input: Input) -> Result<(), NotDone> {
        let off = input_at(&input).is_some_and(|at| at.x >= OFF);
        // A button is let go wherever it is.
        if off && !matches!(input, Input::Button { down: false, .. }) {
            return Err(NotDone::This("past the edge".to_owned()));
        }
        let fragile = self.fragile.load(Ordering::SeqCst);
        assert!(!fragile || input != key(4, false), "as a test asks");
        if let Input::Text(text) = &input {
            assert_ne!(text, "crash", "as a test asks");
            if text.contains('é') {
                return Err(NotDone::This("no key for é".to_owned()));
            }
            let typing = *self.typing.lock().unwrap();
            tokio::time::sleep(typing).await;
        }
        if input == key(4, false) && self.sticky.swap(false, Ordering::SeqCst) {
            return Err(NotDone::This("stuck".to_owned()));
        }
        let click = matches!(input, Input::Button { down: true, .. });
        self.done.lock().unwrap().push(input);
        let clicking = *self.clicking.lock().unwrap();
        if click && !clicking.is_zero() {
            tokio::time::sleep(clicking).await;
        }
        Ok(())
    }

    async fn layout(&self, _display: &str) -> Option<Layout> {
        self.layout.lock().unwrap().clone()
    }

    async fn correct(&self, _display: &str, layout: Layout) -> Result<(), String> {
        if layout.stride < layout.width * 4 {
            return Err("a row is longer than its stride".to_owned());
        }
        *self.layout.lock().unwrap() = Some(layout);
        Ok(())
    }
}

pub struct Reading(watch::Receiver<Image>, Arc<AtomicUsize>);

impl Capture for Reading {
    async fn next(&mut self) -> Result<Image, String> {
        let changed = self.0.changed().await;
        changed.map_err(|_| "the display was unplugged".to_owned())?;
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(self.0.borrow_and_update().clone())
    }
}

/// A session in memory. What is written while its connection is lost waits, and arrives once it is back,
/// as over a portal that finds its peer again.
pub struct Line {
    inner: Memory,
    up: watch::Receiver<bool>,
}

async fn is_up(mut up: watch::Receiver<bool>) {
    if up.wait_for(|up| *up).await.is_err() {
        std::future::pending::<()>().await;
    }
}

impl Session for Line {
    type Stream = Thread;

    async fn open_stream(&self) -> io::Result<Thread> {
        let inner = self.inner.open_stream().await?;
        Ok(Thread::new(inner, self.up.clone()))
    }

    async fn accept_stream(&self) -> Option<Thread> {
        let inner = self.inner.accept_stream().await?;
        is_up(self.up.clone()).await;
        Some(Thread::new(inner, self.up.clone()))
    }

    fn close(&self) {
        self.inner.close();
    }

    fn unacked(&self) -> u64 {
        self.inner.unacked()
    }

    fn started(&self) -> impl Future<Output = Result<(), NotStarted>> + Send + 'static {
        self.inner.started()
    }

    fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        self.inner.ended()
    }
}

pub struct Thread {
    inner: <Memory as Session>::Stream,
    up: watch::Receiver<bool>,
    waiting: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    latency: Duration,
    late: std::collections::VecDeque<(tokio::time::Instant, Vec<u8>)>,
    ended: bool,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl Thread {
    fn new(inner: <Memory as Session>::Stream, up: watch::Receiver<bool>) -> Self {
        Self {
            inner,
            up,
            waiting: None,
            latency: LATENCY.get(),
            late: Default::default(),
            ended: false,
            timer: None,
        }
    }
}

impl Stream for Thread {
    fn number(&self) -> u64 {
        self.inner.number()
    }
    fn reset(&self, code: u64) {
        self.inner.reset(code);
    }
    fn reset_by_peer(&self) -> Option<u64> {
        self.inner.reset_by_peer()
    }
    fn done(&self) -> impl Future<Output = ()> + Send + 'static {
        self.inner.done()
    }
    fn close(self) -> impl Future<Output = Ended> + Send + 'static {
        self.inner.close()
    }
}

impl AsyncRead for Thread {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.waiting.is_none() && !*self.up.borrow() {
            self.waiting = Some(Box::pin(is_up(self.up.clone())));
        }
        if let Some(waiting) = &mut self.waiting {
            ready!(waiting.as_mut().poll(cx));
            self.waiting = None;
        }
        if self.latency.is_zero() {
            return Pin::new(&mut self.inner).poll_read(cx, buf);
        }
        let this = &mut *self;
        while !this.ended {
            let mut room = [0; 4096];
            let mut room = ReadBuf::new(&mut room);
            match Pin::new(&mut this.inner).poll_read(cx, &mut room) {
                Poll::Ready(read) => {
                    read?;
                    this.ended = room.filled().is_empty();
                    let due = tokio::time::Instant::now() + this.latency;
                    this.late.push_back((due, room.filled().to_vec()));
                }
                Poll::Pending => break,
            }
        }
        let Some((due, bytes)) = this.late.front_mut() else {
            return if this.ended {
                Poll::Ready(Ok(()))
            } else {
                Poll::Pending
            };
        };
        let mut timer = Box::pin(tokio::time::sleep_until(*due));
        if timer.as_mut().poll(cx).is_pending() {
            this.timer = Some(timer);
            return Poll::Pending;
        }
        let some = bytes.len().min(buf.remaining());
        buf.put_slice(&bytes[..some]);
        bytes.drain(..some);
        if bytes.is_empty() {
            this.late.pop_front();
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Thread {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// One session between the two.
pub struct Shared {
    pub sharing: Sharing,
    /// Whether the connection carries anything.
    up: watch::Sender<bool>,
    /// What Portal says of the connection, to the viewer and to the computer shown.
    links: [watch::Sender<(Link, u64)>; 2],
    handle: Memory,
    pub viewing: remote::viewer::Running<Line, (), (), ViewerInput, (), ()>,
    pub showing: remote::shown::Running<Line>,
}

impl Shared {
    /// Loses the connection, before anyone has noticed.
    pub fn cut(&self) {
        self.up.send_replace(false);
    }

    /// Has the viewer's Portal notice that the connection is lost.
    pub fn viewer_notices(&self) {
        notice(&self.links[0]);
    }

    /// Has the Portal of the computer shown notice it.
    pub fn shown_notices(&self) {
        notice(&self.links[1]);
    }

    /// The connection is back, for each side.
    pub fn mend(&self) {
        self.up.send_replace(true);
        for link in &self.links {
            link.send_modify(|now| now.0 = Link::Up);
        }
    }

    /// Ends the session, as where Portal gives up.
    pub fn end(&self) {
        memory::lose(&self.handle);
        for link in &self.links {
            link.send_modify(|now| now.0 = Link::Over);
        }
    }
}

fn notice(link: &watch::Sender<(Link, u64)>) {
    link.send_modify(|now| *now = (Link::Lost, now.1 + 1));
}

/// Starts a session for `viewer` with `computer`, which has not let it in yet.
pub async fn session(viewer: &Viewer<Line>, computer: &Arc<Computer>) -> Shared {
    let (up, is_up) = watch::channel(true);
    let (zero, one) = memory::pair();
    let handle = zero.handle();
    let side = async |inner: Memory, side| {
        let up = is_up.clone();
        let line = Line { inner, up };
        let settings = contracts::check::Session::default();
        Contracted::start_with(line, remote::contract(), side, &settings).await
    };
    let zero = side(zero, Side::Zero).await.expect("a side");
    let one = side(one, Side::One).await.expect("a side");
    let (viewing, showing) = if remote::viewer::SIDE == Side::Zero {
        (zero, one)
    } else {
        (one, zero)
    };
    let (viewer_link, to_viewer) = Connection::new();
    let (shown_link, to_shown) = Connection::new();
    let (bindings, sharing) = shown(computer.clone(), to_shown);
    let showing = bindings.run(showing).expect("the shown side's bindings");
    let viewing = Viewer::<Line>::bindings()
        .run(viewing)
        .expect("the viewer's bindings");
    viewer.join(viewing.kinds(), to_viewer);
    Shared {
        sharing,
        up,
        links: [viewer_link, shown_link],
        handle,
        viewing,
        showing,
    }
}

/// A viewer that has been let in to a computer.
pub async fn let_in() -> (Viewer<Line>, Arc<Computer>, Shared) {
    let (viewer, computer) = (Viewer::new(), Computer::new());
    let shared = session(&viewer, &computer).await;
    shared.sharing.allow();
    (viewer, computer, shared)
}

/// The latest of `picture`, once it is as `wanted`.
pub async fn until(picture: &mut Picture, wanted: impl Fn(&Latest) -> bool) -> Latest {
    within(async {
        loop {
            let latest = picture.latest();
            if wanted(&latest) {
                return latest;
            }
            assert!(picture.changed().await, "it never will: {latest:?}");
        }
    })
    .await
}

/// Whether `latest` is up to date and shows `image`.
pub fn is(latest: &Latest, image: &Image) -> bool {
    latest.current && latest.image.as_deref() == Some(image)
}

/// The viewer, once the computer takes its inputs.
pub async fn ready<S: contracts_behaviors::Session>(viewer: &Viewer<S>) -> &Viewer<S> {
    within(viewer.ready()).await.expect("let in");
    viewer
}
