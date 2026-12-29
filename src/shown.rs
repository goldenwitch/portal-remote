// SPDX-License-Identifier: BUSL-1.1
//! The computer shown. `design/session.md` holds the rules this side keeps.

use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::sync::Arc;

use crate::remote::{self, control, displays, input, layout, picture};
use crate::{
    Button, Capture, Connection, Display, Held, Image, Input, Layout, NotDone, Point, System, cut,
    reason,
};
use contracts_behaviors::Failed;
use contracts_behaviors::typed::{Answer, Source, stock};
use tokio::sync::watch;

/// The last usage of a key on USB's keyboard page.
const LAST_KEY: u64 = 0xe7;

/// How many inputs that were not done wait to be told, before the next is done.
const UNTOLD: usize = 64;

/// Whether the person at the computer, or whoever answers for it, lets the viewer in.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Standing {
    /// Not said yet: the viewer waits.
    Asked,
    Allowed,
    /// Not let in, or no longer, and why; and whether the session is ending too.
    Stopped {
        reason: String,
        leaving: bool,
    },
}

/// The application's hold on one session's sharing. Nothing is shown, and nothing pressed, until it
/// allows it. Dropping it does what [`Sharing::leave`] does.
pub struct Sharing {
    standing: watch::Sender<Standing>,
    grip: watch::Receiver<Option<Arc<Grip>>>,
}

impl Sharing {
    /// Lets the viewer see and use the computer, unless this session's sharing was stopped.
    pub fn allow(&self) {
        self.standing.send_if_modified(|standing| {
            let asked = *standing == Standing::Asked;
            if asked {
                *standing = Standing::Allowed;
            }
            asked
        });
    }

    /// Stops the viewer seeing and using the computer, or refuses it, for the rest of the session. No
    /// picture is read and no input started from now on, whatever the viewer does, and an input being done
    /// is cut short. What is held is released next: [`Sharing::released`] says when. The viewer is told why.
    pub fn stop(&self, why: &str) {
        self.end(why, false);
    }

    /// As [`Sharing::stop`], and ends Portal Remote's conversations, so that the session can finish.
    pub fn leave(&self, why: &str) {
        self.end(why, true);
    }

    /// Resolves once the viewer has been stopped, no input is being done, and nothing it held is down. An
    /// application waits for this before it exits, since the release needs its runtime.
    pub async fn released(&self) {
        stopped(self.standing.subscribe()).await;
        let mut grip = self.grip.clone();
        let _ = grip.wait_for(Option::is_none).await;
    }

    fn end(&self, why: &str, leave: bool) {
        self.standing.send_if_modified(|standing| match standing {
            Standing::Stopped { leaving, .. } => {
                let news = leave && !*leaving;
                *leaving |= leave;
                news
            }
            _ => {
                *standing = Standing::Stopped {
                    reason: reason(why),
                    leaving: leave,
                };
                true
            }
        });
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        self.leave("the application ended the sharing");
    }
}

type Standings = watch::Receiver<Standing>;

/// Why the sharing is stopped, once it is.
async fn stopped(mut standing: Standings) -> String {
    let ended = standing
        .wait_for(|standing| matches!(standing, Standing::Stopped { .. }))
        .await;
    match ended.as_deref() {
        Ok(Standing::Stopped { reason, .. }) => reason.clone(),
        _ => "the application ended the sharing".to_owned(),
    }
}

/// Whether the sharing is stopped because the session is ending.
fn leaving(standing: &Standings) -> bool {
    matches!(*standing.borrow(), Standing::Stopped { leaving: true, .. })
}

/// Once the viewer is let in, or why it is not.
async fn let_in(mut standing: Standings) -> Result<(), String> {
    match standing
        .wait_for(|standing| *standing != Standing::Asked)
        .await
        .as_deref()
    {
        Ok(Standing::Allowed) => Ok(()),
        Ok(Standing::Stopped { reason, .. }) => Err(reason.clone()),
        _ => Err("the application ended the sharing".to_owned()),
    }
}

/// What `doing` comes to, once the viewer is let in, unless the sharing stops first.
async fn while_let_in<T>(
    standing: &Standings,
    doing: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let_in(standing.clone()).await?;
    tokio::select! {
        biased;
        why = stopped(standing.clone()) => Err(why),
        done = doing => done,
    }
}

/// One session's bindings for the computer shown, and the application's hold on it. The application
/// passes the bindings with its own as it starts its side, and calls [`Sharing::allow`] once the viewer
/// may see and use the computer. `connection` is the session's, by which what the viewer holds is released
/// when it is lost.
pub fn shown<Y: System>(system: Arc<Y>, connection: Connection) -> (ShownBindings<Y>, Sharing) {
    let (sharing, standing) = watch::channel(Standing::Asked);
    let hands = Arc::new(Hands {
        system: system.clone(),
        standing: standing.clone(),
        connection,
        grip: watch::Sender::new(None),
        holding: tokio::sync::Mutex::default(),
    });
    let bindings = remote::shown::Bindings {
        control: controls(&hands),
        displays: lists(&system, &standing),
        input: takes(&hands),
        layout: lays(&system, &standing),
        picture: draws(&system, &standing),
    };
    let sharing = Sharing {
        standing: sharing,
        grip: hands.grip.subscribe(),
    };
    (bindings, sharing)
}

/// The bindings [`shown`] gives.
pub type ShownBindings<Y> =
    remote::shown::Bindings<Grip, (), Option<Arc<Grip>>, (), Showing<<Y as System>::Capture>>;

/// Tells the viewer the displays, and each change to them.
struct Lister {
    standing: Standings,
    displays: watch::Receiver<Vec<Display>>,
    /// Whether the displays there are now have been told.
    told: bool,
    queued: VecDeque<displays::Looking>,
}

fn lists<Y: System>(system: &Arc<Y>, standing: &Standings) -> displays::Shown<()> {
    let (system, standing) = (system.clone(), standing.clone());
    displays::Shown::new(displays::ShownSources {
        context: |_| (),
        looking: move |_, _| Lister {
            standing: standing.clone(),
            displays: system.displays(),
            told: false,
            queued: VecDeque::new(),
        },
    })
}

impl Lister {
    fn list(&mut self) {
        for display in self.displays.borrow_and_update().iter() {
            let (name, label) = (cut(&display.name, 256), cut(&display.label, 256));
            self.queued.push_back(match &display.size {
                Ok((width, height)) => remote::Display {
                    name,
                    label,
                    width: *width,
                    height: *height,
                }
                .into(),
                Err(why) => remote::Hidden {
                    name,
                    label,
                    reason: reason(why),
                }
                .into(),
            });
        }
        self.queued.push_back(displays::Looking::Listed);
        self.told = true;
    }
}

impl Source<displays::Looking> for Lister {
    fn next(&mut self) -> Answer<'_, displays::Looking> {
        Box::pin(async move {
            let standing = self.standing.clone();
            let next = while_let_in(&standing, async {
                if self.queued.is_empty() {
                    // A computer that no longer says what changes has nothing more to tell.
                    if self.told && self.displays.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                    self.list();
                }
                Ok(self.queued.pop_front().expect("a list ends with Listed"))
            });
            Ok(match next.await {
                Ok(message) => message,
                Err(_) if leaving(&standing) => displays::Looking::Leaving,
                Err(reason) => remote::Gone { reason }.into(),
            })
        })
    }
}

/// A display being shown, from when it is opened until its conversation ends or the sharing stops.
pub struct Showing<C>(Arc<tokio::sync::Mutex<Option<Reader<C>>>>);

fn draws<Y: System>(system: &Arc<Y>, standing: &Standings) -> picture::Shown<Showing<Y::Capture>> {
    let (system, opening, drawing) = (system.clone(), standing.clone(), standing.clone());
    picture::Shown::new(picture::ShownSources {
        context: |_| Showing(Arc::default()),
        opening: move |showing: Arc<Showing<Y::Capture>>, show: remote::Show| {
            let (system, standing) = (system.clone(), opening.clone());
            stock::once(async move {
                let opened = while_let_in(&standing, async {
                    let mut capture = system.open(&show.display).await?;
                    let first = capture.next().await?;
                    Ok((capture, first))
                });
                match opened.await {
                    Ok((capture, first)) => {
                        let (width, height) = (first.width(), first.height());
                        let (open, closed) = watch::channel(());
                        *showing.0.lock().await = Some(Reader {
                            _open: open,
                            capture,
                            read: Some(Arc::new(first)),
                            sent: None,
                            queued: VecDeque::new(),
                        });
                        close_once_stopped(&showing, standing, closed);
                        remote::Sized { width, height }.into()
                    }
                    Err(_) if leaving(&standing) => picture::Opening::Leaving,
                    Err(why) => remote::Refused {
                        reason: reason(&why),
                    }
                    .into(),
                }
            })
        },
        drawing: move |showing: Arc<Showing<Y::Capture>>, _| Drawer {
            standing: drawing.clone(),
            showing,
        },
    })
}

/// Stops reading a display once the sharing stops, though the viewer may not be asking for it, or be
/// reached.
fn close_once_stopped<C: Capture>(
    showing: &Arc<Showing<C>>,
    standing: Standings,
    mut closed: watch::Receiver<()>,
) {
    let showing = Arc::downgrade(showing);
    tokio::spawn(async move {
        tokio::select! {
            _ = closed.changed() => return,
            _ = stopped(standing) => {}
        }
        if let Some(showing) = showing.upgrade() {
            showing.0.lock().await.take();
        }
    });
}

/// Reads a display, and says how each picture differs from the last.
struct Reader<C> {
    /// Dropped with it, which is how others know it is closed.
    _open: watch::Sender<()>,
    capture: C,
    /// What was read and is not queued yet.
    read: Option<Arc<Image>>,
    sent: Option<Arc<Image>>,
    queued: VecDeque<picture::Drawing>,
}

impl<C: Capture> Reader<C> {
    /// The next message, once there is one: the display is read until it differs from what was sent. Dropped
    /// part-way, it loses nothing.
    async fn next(&mut self) -> Result<picture::Drawing, String> {
        while self.queued.is_empty() {
            let now = match &self.read {
                Some(read) => read.clone(),
                None => {
                    let read = Arc::new(self.capture.next().await?);
                    self.read = Some(read.clone());
                    read
                }
            };
            let before = self.sent.clone().filter(|sent| sent.same_size(&now));
            let resized = self.sent.is_some() && before.is_none();
            // Comparing and deflating a large picture would hold up the session's other tasks. It stops once
            // no one waits for it.
            let waiting = Arc::new(());
            let wanted = Arc::downgrade(&waiting);
            let tiles = tokio::task::spawn_blocking({
                let now = now.clone();
                move || {
                    now.changed(before.as_deref())
                        .into_iter()
                        .take_while(|_| wanted.strong_count() > 0)
                        .map(|(x, y)| {
                            let data = now.tile(x, y);
                            remote::Tile { x, y, data }.into()
                        })
                        .collect::<Vec<_>>()
                }
            });
            let tiles = tiles
                .await
                .map_err(|_| "the picture could not be sent".to_owned())?;
            drop(waiting);
            self.read = None;
            if tiles.is_empty() {
                continue;
            }
            if resized {
                let (width, height) = (now.width(), now.height());
                self.queued
                    .push_back(remote::Sized { width, height }.into());
            }
            self.queued.extend(tiles);
            self.queued.push_back(picture::Drawing::Drawn);
            self.sent = Some(now);
        }
        Ok(self.queued.pop_front().expect("something was read"))
    }
}

/// Sends one picture, each time the viewer asks for one.
struct Drawer<C> {
    standing: Standings,
    showing: Arc<Showing<C>>,
}

impl<C: Capture> Source<picture::Drawing> for Drawer<C> {
    fn next(&mut self) -> Answer<'_, picture::Drawing> {
        Box::pin(async move {
            let next = while_let_in(&self.standing, async {
                match &mut *self.showing.0.lock().await {
                    Some(reader) => reader.next().await,
                    None => Err("the display is no longer read".to_owned()),
                }
            });
            Ok(match next.await {
                Ok(message) => message,
                Err(_) if leaving(&self.standing) => picture::Drawing::Leaving,
                Err(why) => remote::Gone {
                    reason: reason(&why),
                }
                .into(),
            })
        })
    }
}

fn lays<Y: System>(system: &Arc<Y>, standing: &Standings) -> layout::Shown<()> {
    let (system, standing) = (system.clone(), standing.clone());
    layout::Shown::new(layout::ShownSources {
        context: |_| (),
        laying: move |_, asked: layout::LayingFrom| {
            let (system, standing) = (system.clone(), standing.clone());
            stock::once(async move {
                let laid = while_let_in(&standing, async {
                    match asked {
                        layout::LayingFrom::Ask(ask) => system
                            .layout(&ask.display)
                            .await
                            .ok_or_else(|| "this display's layout is certain".to_owned()),
                        layout::LayingFrom::Correct(to) => {
                            let layout = Layout {
                                width: to.width,
                                height: to.height,
                                stride: to.stride,
                                format: to.format,
                            };
                            system.correct(&to.display, layout.clone()).await?;
                            Ok(layout)
                        }
                    }
                });
                match laid.await {
                    Ok(layout) => remote::Laid {
                        width: layout.width,
                        height: layout.height,
                        stride: layout.stride,
                        format: cut(&layout.format, 32),
                    }
                    .into(),
                    Err(why) => remote::Refused {
                        reason: reason(&why),
                    }
                    .into(),
                }
            })
        },
    })
}

/// The viewer's use of the computer, from one `Control` until it stops.
pub struct Grip {
    number: u64,
    /// Why nothing more is done, as soon as that is so. What is held is released after it.
    over: watch::Sender<Option<String>>,
    progress: watch::Sender<Progress>,
}

#[derive(Clone, Debug, Default)]
struct Progress {
    /// How many inputs have been taken.
    taken: u64,
    /// Those of them that were not done and are still to be told, by their place, and why.
    skipped: VecDeque<(u64, String)>,
    /// Why no more are, once every key and button is released.
    stopped: Option<String>,
}

impl Grip {
    /// Does nothing more for the viewer, for the first reason given.
    fn end(&self, why: &str) {
        self.over.send_if_modified(|over| {
            let first = over.is_none();
            if first {
                *over = Some(reason(why));
            }
            first
        });
    }

    /// Why it is over, once it is.
    async fn over(&self) -> String {
        let mut over = self.over.subscribe();
        let why = over.wait_for(Option::is_some).await;
        why.ok().and_then(|why| why.clone()).unwrap_or_default()
    }
}

/// Ends a grip unless what it guards is done, as when a system panics doing an input.
struct Unfinished<'a>(&'a Grip, bool);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.1 {
            self.0.end("an input failed on the computer");
        }
    }
}

/// What the viewer holds down, and where it last had the pointer.
#[derive(Default)]
struct Holding {
    held: BTreeSet<Held>,
    at: Option<Point>,
}

/// What presses the computer's keys for the viewer.
struct Hands<Y> {
    system: Arc<Y>,
    standing: Standings,
    connection: Connection,
    /// The grip whose inputs are done, until everything it held is released.
    grip: watch::Sender<Option<Arc<Grip>>>,
    /// One input is done at a time.
    holding: tokio::sync::Mutex<Holding>,
}

impl<Y: System> Hands<Y> {
    /// Starts taking inputs for `grip`, unless the viewer has been stopped. A task of its own ends it: a
    /// source is not asked again until its last answer is written, which a lost connection prevents.
    async fn begin(self: &Arc<Self>, grip: &Arc<Grip>) -> Result<(), String> {
        // One the viewer has cancelled may still be releasing what it held.
        let mut before = self.grip.subscribe();
        let _ = before.wait_for(Option::is_none).await;
        // The viewer can be heard before this side has been told that the connection is back.
        let losses = self.connection.up().await;
        let losses = losses.ok_or_else(|| "the session is over".to_owned())?;
        {
            let _holding = self.holding.lock().await;
            self.grip.send_replace(Some(grip.clone()));
        }
        let (hands, grip) = (self.clone(), grip.clone());
        tokio::spawn(async move {
            let why = tokio::select! {
                biased;
                why = stopped(hands.standing.clone()) => why,
                why = grip.over() => why,
                () = hands.connection.broken_since(losses) => "the connection was lost".to_owned(),
            };
            grip.end(&why);
            hands.release().await;
            hands.grip.send_replace(None);
            grip.progress
                .send_modify(|progress| progress.stopped = grip.over.borrow().clone());
        });
        let_in(self.standing.clone()).await
    }

    /// Does one input, unless its grip is over or the viewer has been stopped. Either cuts it short.
    async fn take(&self, grip: &Grip, input: Result<Input, &str>) {
        let mut told = grip.progress.subscribe();
        tokio::select! {
            _ = told.wait_for(|progress| progress.skipped.len() < UNTOLD) => {}
            _ = grip.over() => return,
        }
        let mut holding = self.holding.lock().await;
        if grip.over.borrow().is_some() || *self.standing.borrow() != Standing::Allowed {
            return;
        }
        let mut unfinished = Unfinished(grip, false);
        let done = match input {
            Err(why) => Err(NotDone::This(why.to_owned())),
            Ok(input) => {
                let (at, holds) = (input.at().cloned(), input.holds());
                // Noted as held before it is pressed, and let go once it is released: one cut short is
                // released again.
                let pressed = holds.filter(|(_, down)| *down).map(|(held, _)| held);
                let newly = pressed.filter(|held| holding.held.insert(*held));
                // So is where, since one cut short may be down there.
                let before = holding.at.clone();
                if pressed.is_some() && at.is_some() {
                    holding.at.clone_from(&at);
                }
                let done = tokio::select! {
                    biased;
                    why = stopped(self.standing.clone()) => Err(NotDone::All(why)),
                    why = grip.over() => Err(NotDone::All(why)),
                    done = self.system.act(input) => done,
                };
                match (&done, holds) {
                    (Ok(()), Some((held, false))) => {
                        holding.held.remove(&held);
                    }
                    // What was down before a press that was not done still is.
                    (Err(NotDone::This(_)), Some((_, true))) => {
                        if let Some(held) = newly {
                            holding.held.remove(&held);
                        }
                        holding.at = before;
                    }
                    _ => {}
                }
                if done.is_ok() && at.is_some() {
                    holding.at = at;
                }
                done
            }
        };
        unfinished.1 = true;
        match done {
            Ok(()) => grip.progress.send_modify(|progress| progress.taken += 1),
            Err(NotDone::This(why)) => grip.progress.send_modify(|progress| {
                progress.taken += 1;
                progress.skipped.push_back((progress.taken, reason(&why)));
            }),
            Err(NotDone::All(why)) => grip.end(&why),
        }
    }

    /// Releases each key and button that is held.
    async fn release(&self) {
        let mut holding = self.holding.lock().await;
        let at = holding.at.take();
        for held in std::mem::take(&mut holding.held) {
            if let Some(release) = held.release(at.as_ref()) {
                // One that can't be released leaves the others to try, even where the system panics.
                let system = self.system.clone();
                let _ = tokio::spawn(async move { system.act(release).await }).await;
            }
        }
    }
}

fn controls<Y: System>(hands: &Arc<Hands<Y>>) -> control::Shown<Grip> {
    let starting = hands.clone();
    control::Shown::new(control::ShownSources {
        context: |asked: &remote::Control| Grip {
            number: asked.number,
            over: watch::Sender::new(None),
            progress: watch::Sender::new(Progress::default()),
        },
        deciding: move |grip: Arc<Grip>, _| {
            let hands = starting.clone();
            stock::once(async move {
                let begun = while_let_in(&hands.standing, hands.begin(&grip));
                match begun.await {
                    Ok(()) => remote::Taking.into(),
                    Err(reason) => remote::Refused { reason }.into(),
                }
            })
        },
        controlling: |grip: Arc<Grip>, _| Teller {
            progress: grip.progress.subscribe(),
            grip,
            told: 0,
        },
    })
    .on_end(|grip, _| {
        grip.end("the viewer stopped");
        async {}
    })
}

/// Tells the viewer which of its inputs have been taken.
struct Teller {
    grip: Arc<Grip>,
    progress: watch::Receiver<Progress>,
    told: u64,
}

impl Source<control::Controlling> for Teller {
    fn next(&mut self) -> Answer<'_, control::Controlling> {
        Box::pin(async move {
            let told = self.told;
            let now = self
                .progress
                .wait_for(|now| {
                    now.taken > told || !now.skipped.is_empty() || now.stopped.is_some()
                })
                .await
                .map_err(|_| Failed::default())?
                .clone();
            // What was not done is told before the count that has it, and that before it stopped.
            if let Some((place, reason)) = now.skipped.front().cloned() {
                self.grip.progress.send_modify(|progress| {
                    progress.skipped.pop_front();
                });
                return Ok(remote::Skipped { place, reason }.into());
            }
            if now.taken > told {
                self.told = now.taken;
                return Ok(remote::Took { through: now.taken }.into());
            }
            let reason = now.stopped.unwrap_or_default();
            Ok(remote::Stopped { reason }.into())
        })
    }
}

/// Takes the inputs of the grip with their number, in order, each once the one before it is done.
fn takes<Y: System>(hands: &Arc<Hands<Y>>) -> input::Shown<Option<Arc<Grip>>> {
    let current = hands.grip.subscribe();
    let taker = move || {
        let hands = hands.clone();
        move |grip: Arc<Option<Arc<Grip>>>, input: Result<Input, &'static str>| {
            let hands = hands.clone();
            async move {
                if let Some(grip) = &*grip {
                    hands.take(grip, input).await;
                }
            }
        }
    };
    let (key, text, moved, button, scroll) = (taker(), taker(), taker(), taker(), taker());
    input::Shown::with_context(move |begin: &remote::Begin| {
        let current = current.borrow();
        let grip = current.as_ref()?;
        (grip.number == begin.number).then(|| grip.clone())
    })
    .in_order()
    .on_key_returning_credit(move |grip, it| {
        let (code, down) = (it.code, it.down);
        let pressed = (code <= LAST_KEY).then_some(Input::Key { code, down });
        key(grip, pressed.ok_or("no keyboard has this key"))
    })
    .on_text_returning_credit(move |grip, it| text(grip, Ok(Input::Text(it.text))))
    .on_move_returning_credit(move |grip, it| {
        moved(grip, Ok(Input::Move(point(it.display, it.x, it.y))))
    })
    .on_button_returning_credit(move |grip, it| {
        let pressed = Button::numbered(it.button).map(|button| Input::Button {
            at: point(it.display, it.x, it.y),
            button,
            down: it.down,
        });
        button(grip, pressed.ok_or("no pointer has this button"))
    })
    .on_scroll_returning_credit(move |grip, it| {
        let scrolled = Input::Scroll {
            at: point(it.display, it.x, it.y),
            across: it.across.cast_signed(),
            along: it.along.cast_signed(),
        };
        scroll(grip, Ok(scrolled))
    })
    .on_end(|grip, _| {
        if let Some(grip) = &*grip {
            grip.end("the viewer stopped");
        }
        async {}
    })
}

fn point(display: String, x: u64, y: u64) -> Point {
    Point { display, x, y }
}
