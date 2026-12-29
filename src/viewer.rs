// SPDX-License-Identifier: BUSL-1.1
//! The viewer. `design/session.md` holds the rules this side keeps.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use contracts_behaviors::typed::{Answer, Awaited, End, Given, Next, Source, Typed, stock};
use contracts_behaviors::{ConversationId, Refusal, Session};
use tokio::sync::{Notify, oneshot, watch};

use crate::remote::{self, control, displays, input, layout, picture};
use crate::{Connection, Display, Held, Image, Input, Layout, Link};

/// What running the viewer's bindings gives [`Viewer::join`].
pub type ViewerKinds<S> = remote::viewer::Kinds<S, (), (), ViewerInput, (), ()>;

/// The viewer's bindings, which the application passes with its own.
pub type ViewerBindings = remote::viewer::Bindings<(), (), ViewerInput, (), ()>;

/// What the bindings keep for the viewer's inputs, which the type of a side's `Running` names.
pub type ViewerInput = Arc<Grip>;

/// The longest text that can be sent at once, in bytes.
const TEXT: usize = 65536;

/// How many inputs, and how many bytes of text, can be on their way before more are refused.
const BEHIND: u64 = 1024;
const BEHIND_TEXT: usize = 1 << 20;

/// The most displays that can be shown at once, which is `remote.contract`'s limit on `picture`.
const SHOWN: usize = 16;

/// The longest name of a display, in bytes, and the most displays a computer has.
const NAME: usize = 256;
const DISPLAYS: usize = 256;

const LEFT: &str = "the viewer left";

/// Whether the computer shown can be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// There is no session, or nothing has been heard in it yet.
    Apart,
    /// Portal has them connected. Once they no longer are, it takes the community's `idle_timeout_seconds`
    /// or so to notice.
    Here,
    /// Portal has noticed that the connection was lost, and is looking for the computer. The session goes on.
    Lost,
}

/// The displays the computer has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Displays {
    /// The displays, as last heard, or none before that. An empty list is a computer with no display.
    pub list: Option<Vec<Display>>,
    /// Why the computer no longer tells them, or does not, if it said.
    pub refused: Option<String>,
}

/// One session, by its number among those joined.
struct Joined<S: Session> {
    number: u64,
    connection: Connection,
    /// Notified once the computer says that it is ending the session.
    leaving: Arc<Notify>,
    kinds: ViewerKinds<S>,
}

impl<S: Session> Clone for Joined<S> {
    fn clone(&self) -> Self {
        Self {
            number: self.number,
            connection: self.connection.clone(),
            leaving: self.leaving.clone(),
            kinds: self.kinds.clone(),
        }
    }
}

type Sessions<S> = watch::Receiver<Option<Joined<S>>>;

/// Once the session numbered `number` is over, or left.
async fn left<S: Session>(mut sessions: Sessions<S>, number: u64) {
    let _ = sessions
        .wait_for(|now| now.as_ref().is_none_or(|now| now.number != number))
        .await;
}

/// A conversation this side opened, cancelled when dropped.
struct Open<S: Session, R> {
    kinds: ViewerKinds<S>,
    id: ConversationId,
    answers: Awaited<R>,
}

impl<S: Session, R: Typed> Open<S, R> {
    fn new(kinds: &ViewerKinds<S>, answers: Awaited<R>) -> Self {
        Self {
            kinds: kinds.clone(),
            id: answers.id(),
            answers,
        }
    }

    /// The other side's next message, or how the conversation ended.
    async fn next(&mut self) -> Result<R, End> {
        match self.answers.next().await {
            Next::Received(message) => Ok(message),
            Next::End(end) => Err(end),
        }
    }
}

impl<S: Session, R> Drop for Open<S, R> {
    fn drop(&mut self) {
        cancel(&self.kinds, self.id);
    }
}

fn cancel<S: Session>(kinds: &ViewerKinds<S>, id: ConversationId) {
    // It is refused where the conversation has ended, which is as well.
    let _ = kinds.cancel(id, LEFT);
}

/// Sees and uses one computer, over each session with it in turn. What it gives lasts from one session
/// to the next: a picture goes on in the new one, and until then is out of date.
///
/// Many can share it. Each picture is received once, however many look at it.
pub struct Viewer<S: Session> {
    sessions: Arc<watch::Sender<Option<Joined<S>>>>,
    presence: Arc<watch::Sender<Presence>>,
    displays: Arc<watch::Sender<Displays>>,
    pictures: Pictures,
    /// The control the viewer has, with its session's number, which each of its users shares.
    grip: tokio::sync::Mutex<Option<(u64, Arc<Grip>)>>,
}

impl<S: Session> Default for Viewer<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Session> Drop for Viewer<S> {
    fn drop(&mut self) {
        self.leave();
    }
}

impl<S: Session> Viewer<S> {
    /// A viewer with no session yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(watch::Sender::new(None)),
            presence: Arc::new(watch::Sender::new(Presence::Apart)),
            displays: Arc::default(),
            pictures: Arc::default(),
            grip: tokio::sync::Mutex::new(None),
        }
    }

    /// The bindings for one session, which the application passes with its own as it starts its side.
    #[must_use]
    pub fn bindings() -> ViewerBindings {
        remote::viewer::Bindings {
            control: control::Viewer::new(),
            displays: displays::Viewer::new(),
            input: input::Viewer::new(input::ViewerSources {
                context: Given::<Arc<Grip>>::new(),
                sending: |grip: Arc<Arc<Grip>>, _| Sender((*grip).clone()),
            }),
            layout: layout::Viewer::new(),
            picture: picture::Viewer::new(picture::ViewerSources {
                context: Given::<()>::new(),
                // Once the last picture has been taken.
                drawn: |_, _| stock::once(async { picture::Drawn::Next }),
            }),
        }
    }

    /// Takes up a session, from what running its bindings gave and its connection, in place of the one before.
    pub fn join(&self, kinds: ViewerKinds<S>, connection: Connection) {
        let joined = Joined {
            number: next_number(),
            connection,
            leaving: Arc::default(),
            kinds,
        };
        self.sessions.send_replace(Some(joined.clone()));
        tokio::spawn(attend(joined, self.sessions.clone(), self.presence.clone()));
        self.look();
    }

    /// Ends Portal Remote's conversations, so that the session can finish. The pictures stay, out of
    /// date, until another session is joined.
    pub fn leave(&self) {
        self.sessions.send_replace(None);
        self.presence.send_replace(Presence::Apart);
    }

    /// Whether the computer can be reached, and each change to that.
    #[must_use]
    pub fn presence(&self) -> watch::Receiver<Presence> {
        self.presence.subscribe()
    }

    /// The computer's displays, and each change to them.
    #[must_use]
    pub fn displays(&self) -> watch::Receiver<Displays> {
        self.displays.subscribe()
    }

    /// Asks for the displays, over the session just joined.
    fn look(&self) {
        let sessions = self.sessions.subscribe();
        let displays = self.displays.clone();
        tokio::spawn(async move {
            let Some(joined) = sessions.borrow().clone() else {
                return;
            };
            tokio::select! {
                () = left(sessions, joined.number) => {}
                () = follow(&joined, &displays) => {}
            }
        });
    }

    /// A display's picture, kept up to date for as long as anyone holds it.
    #[must_use]
    pub fn picture(&self, display: &str) -> Picture {
        let mut pictures = locked(&self.pictures);
        let shown = pictures.values().filter(|it| it.receiver_count() > 0);
        let full = shown.count() >= SHOWN;
        let mut seen = match pictures.get(display) {
            Some(shared) if !full || shared.receiver_count() > 0 => shared.subscribe(),
            _ if full => {
                let ended = format!("no more than {SHOWN} displays can be shown at once");
                let refused = Seen {
                    ended: Some(ended),
                    ..Seen::default()
                };
                watch::Sender::new(refused).subscribe()
            }
            _ => {
                let shared = Arc::new(watch::Sender::new(Seen::default()));
                let seen = shared.subscribe();
                pictures.insert(display.to_owned(), shared.clone());
                tokio::spawn(show(
                    display.to_owned(),
                    shared,
                    self.pictures.clone(),
                    self.sessions.subscribe(),
                ));
                seen
            }
        };
        // What there is of it already is news to this user.
        seen.mark_changed();
        Picture {
            seen,
            presence: self.presence.subscribe(),
        }
    }

    /// One user's hold on the computer's keyboard and pointer, once the computer allows it, which can
    /// take as long as a person takes to say so.
    ///
    /// # Errors
    ///
    /// Why it does not, for a person to read where the computer said.
    pub async fn hands(&self) -> Result<Hands, NotTaken> {
        let mut shared = self.grip.lock().await;
        let sessions = self.sessions.subscribe();
        let joined = sessions.borrow().clone().ok_or(NotTaken::Apart)?;
        if let Some((session, grip)) = shared.take()
            && session == joined.number
            && let Some(hands) = grip.join()
        {
            *shared = Some((session, grip));
            return Ok(hands);
        }
        let (grip, hands) = tokio::select! {
            () = left(sessions.clone(), joined.number) => return Err(NotTaken::Apart),
            taken = take(&joined, sessions) => taken?,
        };
        *shared = Some((joined.number, grip));
        Ok(hands)
    }

    /// How a display's pixels are read, where the computer had to work that out.
    ///
    /// # Errors
    ///
    /// Why it does not say, as where its layout is certain.
    pub async fn layout(&self, display: &str) -> Result<Layout, NotTaken> {
        let display = display.to_owned();
        self.lay(remote::Ask { display }.into()).await
    }

    /// Has the computer read a display as `layout` says, for everyone who sees it.
    ///
    /// # Errors
    ///
    /// Why it does not.
    pub async fn correct(&self, display: &str, layout: Layout) -> Result<Layout, NotTaken> {
        let correct = remote::Correct {
            display: display.to_owned(),
            width: layout.width,
            height: layout.height,
            stride: layout.stride,
            format: layout.format,
        };
        self.lay(correct.into()).await
    }

    async fn lay(&self, asked: layout::Layout) -> Result<Layout, NotTaken> {
        let sessions = self.sessions.subscribe();
        let joined = sessions.borrow().clone().ok_or(NotTaken::Apart)?;
        let answering = async {
            let layouts = &joined.kinds.layout;
            let answers = layouts.open_awaited_when_room(asked, ()).await;
            Open::new(&joined.kinds, answers.map_err(|refusal| refused(&refusal))?)
                .next()
                .await
                .map_err(|end| ended(&end))
        };
        let answer = tokio::select! {
            () = left(sessions, joined.number) => return Err(NotTaken::Apart),
            answer = answering => answer.map_err(|why| why.map_or(NotTaken::Apart, NotTaken::Refused))?,
        };
        match answer {
            layout::Received::Laid(laid) => Ok(Layout {
                width: laid.width,
                height: laid.height,
                stride: laid.stride,
                format: laid.format,
            }),
            layout::Received::Refused(no) => Err(NotTaken::Refused(no.reason)),
        }
    }
}

/// Why a conversation could not be opened, or none where that is the session's end.
fn refused(refusal: &Refusal) -> Option<String> {
    match refusal {
        Refusal::Closed | Refusal::SessionOver => None,
        other => Some(format!("it could not be asked: {other}")),
    }
}

/// Why a conversation ended without the computer saying, or none where that is the session's end.
fn ended(end: &End) -> Option<String> {
    match end {
        End::Lost => None,
        other => Some(format!("it ended early: {other}")),
    }
}

/// Why the computer did not do as asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotTaken {
    /// There is no session with it, or it ended first.
    Apart,
    /// The connection was lost before it answered. It can be asked again.
    Lost,
    /// It refused, and said why.
    Refused(String),
}

impl fmt::Display for NotTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Apart => f.write_str("there is no session with the computer"),
            Self::Lost => f.write_str("the connection to the computer was lost"),
            Self::Refused(reason) => write!(f, "the computer refused: {reason}"),
        }
    }
}

impl std::error::Error for NotTaken {}

/// A number no session or control of this program has had.
fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("nothing panics holding it")
}

/// Says how one session's connection is, until it is over or left.
async fn attend<S: Session>(
    joined: Joined<S>,
    sessions: Arc<watch::Sender<Option<Joined<S>>>>,
    presence: Arc<watch::Sender<Presence>>,
) {
    let mine = |now: &Joined<S>| now.number == joined.number;
    let following = async {
        let mut link = joined.connection.link();
        while link != Link::Over {
            let now = if link == Link::Up {
                Presence::Here
            } else {
                Presence::Lost
            };
            // Told under the session's lock, so that one session's news is never told of the next.
            {
                let session = sessions.borrow();
                if session.as_ref().is_some_and(mine) {
                    presence.send_replace(now);
                }
            }
            link = joined.connection.changed_from(link).await;
        }
    };
    tokio::select! {
        () = left(sessions.subscribe(), joined.number) => return,
        () = joined.leaving.notified() => {}
        () = following => {}
    }
    sessions.send_if_modified(|now| {
        let ended = now.take_if(|now| mine(now)).is_some();
        if ended {
            presence.send_replace(Presence::Apart);
        }
        ended
    });
}

/// Keeps `displays` as the computer tells them.
async fn follow<S: Session>(joined: &Joined<S>, displays: &watch::Sender<Displays>) {
    let kinds = &joined.kinds;
    // At its limit, the computer is already telling them.
    let Ok(answers) = kinds.displays.open_awaited(remote::Look, ()) else {
        return;
    };
    let mut answers = Open::new(kinds, answers);
    let mut list = Vec::new();
    while let Ok(told) = answers.next().await {
        if list.len() > DISPLAYS {
            let refused = Some("the computer tells of too many displays".to_owned());
            displays.send_modify(|displays| displays.refused = refused);
            return;
        }
        match told {
            displays::Received::Display(it) => list.push(Display {
                name: it.name,
                label: it.label,
                size: Ok((it.width, it.height)),
            }),
            displays::Received::Hidden(it) => list.push(Display {
                name: it.name,
                label: it.label,
                size: Err(it.reason),
            }),
            displays::Received::Listed => {
                displays.send_replace(Displays {
                    list: Some(std::mem::take(&mut list)),
                    refused: None,
                });
            }
            displays::Received::Gone(gone) => {
                displays.send_modify(|displays| displays.refused = Some(gone.reason));
            }
            displays::Received::Leaving => joined.leaving.notify_one(),
        }
    }
}

/// What has been received of a display.
#[derive(Clone, Default)]
struct Seen {
    image: Option<Arc<Image>>,
    /// The connection it is arriving over, and how many times that had been lost when it was asked for.
    live: Option<(Connection, u64)>,
    ended: Option<String>,
}

type Pictures = Arc<Mutex<HashMap<String, Arc<watch::Sender<Seen>>>>>;

/// A display's picture, as one user of the viewer has it.
#[derive(Clone)]
pub struct Picture {
    seen: watch::Receiver<Seen>,
    presence: watch::Receiver<Presence>,
}

/// The latest of a display's picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latest {
    /// The last whole picture, exactly as the display was when it was read, or none yet.
    pub image: Option<Arc<Image>>,
    /// Whether the computer is still sending it, and can be reached. Otherwise the image is out of date,
    /// and MUST be shown so.
    pub current: bool,
    /// Why there will be no more of it, if the computer said. [`Viewer::picture`] asks for it again.
    pub ended: Option<String>,
}

impl Picture {
    /// The latest of it.
    pub fn latest(&mut self) -> Latest {
        self.presence.borrow_and_update();
        let seen = self.seen.borrow_and_update();
        let live = seen.live.as_ref();
        Latest {
            image: seen.image.clone(),
            current: live.is_some_and(|(connection, losses)| connection.unbroken_since(*losses)),
            ended: seen.ended.clone(),
        }
    }

    /// The latest of it, once that has changed since [`Picture::latest`] or this last gave it. False once
    /// it never will.
    pub async fn changed(&mut self) -> bool {
        tokio::select! {
            changed = self.seen.changed() => changed.is_ok(),
            Ok(()) = self.presence.changed() => true,
        }
    }
}

/// Keeps `shared` as the computer sends the display, over each session in turn, until no one holds it or
/// the computer ends it.
async fn show<S: Session>(
    display: String,
    shared: Arc<watch::Sender<Seen>>,
    pictures: Pictures,
    mut sessions: Sessions<S>,
) {
    loop {
        let receiving = async {
            loop {
                let joined = match sessions.wait_for(Option::is_some).await {
                    Ok(joined) => joined.clone().expect("waited for"),
                    Err(_) => return "the viewer is gone".to_owned(),
                };
                let ended = tokio::select! {
                    () = left(sessions.clone(), joined.number) => None,
                    ended = receive(&joined, &display, &shared) => ended,
                };
                shared.send_modify(|seen| seen.live = None);
                if let Some(why) = ended {
                    return why;
                }
                // The next session shows it again.
                left(sessions.clone(), joined.number).await;
            }
        };
        let ended = tokio::select! {
            () = shared.closed() => None,
            why = receiving => Some(why),
        };
        // Its conversation is over, so what was last seen is no longer kept up to date.
        shared.send_modify(|seen| seen.live = None);
        let mut pictures = locked(&pictures);
        // Someone can have asked for it again since the last let it go.
        if ended.is_some() || shared.receiver_count() == 0 {
            pictures.remove(&display);
            shared.send_modify(|seen| seen.ended = ended);
            return;
        }
    }
}

/// Receives a display over one session, and why it ended, or none where the session did.
async fn receive<S: Session>(
    joined: &Joined<S>,
    display: &str,
    shared: &watch::Sender<Seen>,
) -> Option<String> {
    let connection = &joined.connection;
    loop {
        let losses = connection.up().await?;
        // A picture asked for before a loss may have been read long before it arrives, so it is let go, and
        // asked for afresh.
        tokio::select! {
            () = connection.broken_since(losses) => {
                shared.send_modify(|seen| seen.live = None);
            }
            ended = draw(joined, losses, display, shared) => return ended,
        }
    }
}

/// Receives a display for as long as the connection is up.
async fn draw<S: Session>(
    joined: &Joined<S>,
    losses: u64,
    display: &str,
    shared: &watch::Sender<Seen>,
) -> Option<String> {
    let show = remote::Show {
        display: display.to_owned(),
    };
    let opened = joined.kinds.picture.open_awaited_when_room(show, ()).await;
    let mut answers = match opened {
        Ok(answers) => Open::new(&joined.kinds, answers),
        Err(refusal) => return refused(&refusal),
    };
    let unreadable = || Some("the computer sent a picture that can't be read".to_owned());
    // What arrives of a picture is drawn once it is whole: over the last, or over a new one of its size.
    let mut sized: Option<Image> = None;
    let mut tiles = Vec::new();
    loop {
        let sent = match answers.next().await {
            Ok(sent) => sent,
            Err(end) => return ended(&end),
        };
        match sent {
            picture::Received::Sized(size) => match Image::blank(size.width, size.height) {
                Some(blank) => {
                    sized = Some(blank);
                    tiles.clear();
                }
                None => return unreadable(),
            },
            picture::Received::Tile(remote::Tile { x, y, data }) => {
                let seen = shared.borrow();
                let onto = sized.as_ref().or(seen.image.as_deref());
                let pixels = onto
                    .filter(|onto| tiles.len() < onto.tiles())
                    .and_then(|onto| onto.inflate(x, y, &data));
                drop(seen);
                match pixels {
                    Some(pixels) => tiles.push((x, y, pixels)),
                    None => return unreadable(),
                }
            }
            picture::Received::Drawn => shared.send_modify(|seen| {
                if let Some(blank) = sized.take() {
                    seen.image = Some(Arc::new(blank));
                }
                if let Some(image) = &mut seen.image {
                    // It is copied only where someone still holds the last one.
                    let image = Arc::make_mut(image);
                    for (x, y, pixels) in tiles.drain(..) {
                        image.draw(x, y, &pixels);
                    }
                }
                seen.live = Some((joined.connection.clone(), losses));
            }),
            picture::Received::Refused(no) => return Some(no.reason),
            picture::Received::Gone(gone) => return Some(gone.reason),
            picture::Received::Leaving => {
                joined.leaving.notify_one();
                return None;
            }
        }
    }
}

/// The viewer's use of the computer, from one `Control` until it stops, shared by its users.
pub struct Grip {
    queue: Mutex<Queue>,
    added: Notify,
}

type Told = oneshot::Sender<Result<(), Unarrived>>;

#[derive(Default)]
struct Queue {
    /// What is to be sent, and who sent it.
    waiting: VecDeque<(u64, Input)>,
    /// How many bytes of text are among it.
    text: usize,
    /// How many inputs have been put in the queue, in all, and how many the computer is done with.
    count: u64,
    taken: u64,
    /// Who waits to be told of each input that the computer is not known to be done with, by its place.
    arrivals: BTreeMap<u64, Vec<Told>>,
    users: BTreeSet<u64>,
    last_user: u64,
    /// The keys and buttons that are down, or on their way down.
    down: HashMap<Held, Down>,
    /// Nothing more goes in.
    closed: bool,
    /// Why the computer takes no more, once it doesn't.
    stopped: Option<String>,
    /// Where the pointer was last put.
    at: Option<crate::Point>,
}

/// A key or button that is down, or on its way down.
struct Down {
    /// The users who hold it.
    users: BTreeSet<u64>,
    /// The place of the input that presses it.
    press: u64,
}

impl Queue {
    /// Tells those who wait for the inputs before `place` that each was done.
    fn done_before(&mut self, place: u64) {
        let place = place.min(self.count.saturating_add(1));
        self.taken = self.taken.max(place.saturating_sub(1));
        let left = self.arrivals.split_off(&place);
        for told in std::mem::replace(&mut self.arrivals, left)
            .into_values()
            .flatten()
        {
            let _ = told.send(Ok(()));
        }
    }

    /// Whether what is on its way is more than the computer keeps up with. Letting go of something never waits:
    /// there is one for each press.
    fn is_behind(&self) -> bool {
        self.count - self.taken >= BEHIND || self.text >= BEHIND_TEXT
    }

    /// Puts `input` in the queue for `user`, and gives its place.
    fn put(&mut self, user: u64, input: Input) -> u64 {
        if let Some(at) = input.at() {
            self.at = Some(at.clone());
        }
        // Of one user's moves waiting one after another, the last is the one that matters.
        if let (Input::Move(_), Some((last_user, last @ Input::Move(_)))) =
            (&input, self.waiting.back_mut())
            && *last_user == user
        {
            *last = input;
            return self.count;
        }
        if let Input::Text(text) = &input {
            self.text += text.len();
        }
        self.waiting.push_back((user, input));
        self.count += 1;
        self.count
    }

    /// The next to send.
    fn next(&mut self) -> Option<Input> {
        let (_, input) = self.waiting.pop_front()?;
        if let Input::Text(text) = &input {
            self.text -= text.len();
        }
        Some(input)
    }

    /// What tells of the input at `place`.
    fn arrival(&mut self, place: u64) -> Arrival {
        let (told, arrival) = oneshot::channel();
        if place <= self.taken {
            let _ = told.send(Ok(()));
        } else {
            let others = self.arrivals.entry(place).or_default();
            // Those no one waits for are let go of, now and then: many moves can be one input.
            if others.len() == others.capacity() {
                others.retain(|told| !told.is_closed());
            }
            others.push(told);
        }
        Arrival(arrival)
    }

    /// Has `user` press `held`, by `input` unless it is down already, and gives the place of what presses it.
    fn press(&mut self, user: u64, held: Held, input: Input) -> u64 {
        if let Some(down) = self.down.get_mut(&held) {
            down.users.insert(user);
            return down.press;
        }
        let press = self.put(user, input);
        let users = BTreeSet::from([user]);
        self.down.insert(held, Down { users, press });
        press
    }

    /// Has `user` let go of `held`, by `release` once no user holds it, and gives the place of what lets it go, or
    /// one that is done if there is nothing to do.
    fn let_go(&mut self, user: u64, held: Held, release: Option<Input>) -> u64 {
        let last = self
            .down
            .get_mut(&held)
            .is_some_and(|down| down.users.remove(&user) && down.users.is_empty());
        if last {
            self.down.remove(&held);
        }
        match release {
            Some(release) if last => self.put(user, release),
            _ => 0,
        }
    }
}

impl Grip {
    /// A new user of it, unless it is over.
    fn join(self: &Arc<Self>) -> Option<Hands> {
        let mut queue = locked(&self.queue);
        if queue.closed {
            return None;
        }
        queue.last_user += 1;
        let user = queue.last_user;
        queue.users.insert(user);
        Some(Hands {
            grip: self.clone(),
            user,
        })
    }

    /// Takes nothing more, and drops what was not sent.
    fn stop(&self, why: &str) {
        let mut queue = locked(&self.queue);
        queue.closed = true;
        queue.waiting.clear();
        queue.down.clear();
        queue.stopped.get_or_insert_with(|| why.to_owned());
        for arrival in std::mem::take(&mut queue.arrivals).into_values().flatten() {
            let _ = arrival.send(Err(Unarrived::Stopped(why.to_owned())));
        }
        drop(queue);
        self.added.notify_one();
    }

    /// Notes that the computer is done with the inputs up to `place`, that one included.
    fn took(&self, place: u64) {
        locked(&self.queue).done_before(place.saturating_add(1));
    }

    /// Notes that the computer did not do the input at `place`. It did those before it, as it would have said.
    fn skipped(&self, place: u64, why: &str) {
        let mut queue = locked(&self.queue);
        queue.done_before(place);
        // A press that was not done holds nothing down, for anyone.
        queue.down.retain(|_, down| down.press != place);
        queue.taken = queue.taken.max(place.min(queue.count));
        for arrival in queue.arrivals.remove(&place).into_iter().flatten() {
            let _ = arrival.send(Err(Unarrived::NotDone(why.to_owned())));
        }
    }
}

/// Takes control over one session, with its first user.
async fn take<S: Session>(
    joined: &Joined<S>,
    sessions: Sessions<S>,
) -> Result<(Arc<Grip>, Hands), NotTaken> {
    let losses = joined.connection.up().await.ok_or(NotTaken::Apart)?;
    tokio::select! {
        () = joined.connection.broken_since(losses) => Err(NotTaken::Lost),
        taken = take_since(joined, sessions, losses) => taken,
    }
}

/// Takes control over a connection that has been lost `losses` times. Dropped part-way, it leaves nothing open.
async fn take_since<S: Session>(
    joined: &Joined<S>,
    sessions: Sessions<S>,
    losses: u64,
) -> Result<(Arc<Grip>, Hands), NotTaken> {
    let (kinds, connection, session) = (&joined.kinds, joined.connection.clone(), joined.number);
    // The shown side takes one at a time, and tells one's inputs from another's by its number.
    let number = next_number();
    let opened = kinds
        .control
        .open_awaited_when_room(remote::Control { number }, ())
        .await;
    let mut answers = Open::new(kinds, opened.map_err(|_| NotTaken::Apart)?);
    match answers.next().await {
        Ok(control::Received::Taking) => {}
        Ok(control::Received::Refused(no)) => return Err(NotTaken::Refused(no.reason)),
        _ => return Err(NotTaken::Apart),
    }
    let grip = Arc::new(Grip {
        queue: Mutex::default(),
        added: Notify::new(),
    });
    let inputs = kinds
        .input
        .open_when_room(remote::Begin { number }, grip.clone())
        .await
        .map_err(|_| NotTaken::Apart)?;
    let hands = grip.join().expect("just made");
    let (kinds, held) = (kinds.clone(), grip.clone());
    tokio::spawn(async move {
        let following = async {
            loop {
                match answers.next().await {
                    Ok(control::Received::Took(took)) => held.took(took.through),
                    Ok(control::Received::Skipped(it)) => held.skipped(it.place, &it.reason),
                    Ok(control::Received::Stopped(stopped)) => return stopped.reason,
                    _ => return "the session ended".to_owned(),
                }
            }
        };
        let why = tokio::select! {
            () = left(sessions, session) => LEFT.to_owned(),
            () = connection.broken_since(losses) => "the connection was lost".to_owned(),
            why = following => why,
        };
        held.stop(&why);
        // What is still on its way would be ignored.
        cancel(&kinds, inputs);
    });
    Ok((grip, hands))
}

/// Sends what is in a grip's queue.
struct Sender(Arc<Grip>);

impl Source<input::Sending> for Sender {
    fn next(&mut self) -> Answer<'_, input::Sending> {
        Box::pin(async move {
            loop {
                {
                    let mut queue = locked(&self.0.queue);
                    if let Some(input) = queue.next() {
                        return Ok(said(input));
                    }
                    if queue.closed {
                        return Ok(input::Sending::Done);
                    }
                }
                self.0.added.notified().await;
            }
        })
    }
}

fn said(input: Input) -> input::Sending {
    match input {
        Input::Tap { .. } => unreachable!("queued as a key pressed and let go"),
        Input::Key { code, down } => remote::Key { code, down }.into(),
        Input::Text(text) => remote::Text { text }.into(),
        Input::Move(at) => remote::Move {
            display: at.display,
            x: at.x,
            y: at.y,
        }
        .into(),
        Input::Button { at, button, down } => remote::Button {
            display: at.display,
            x: at.x,
            y: at.y,
            button: button.number(),
            down,
        }
        .into(),
        Input::Scroll { at, across, along } => remote::Scroll {
            display: at.display,
            x: at.x,
            y: at.y,
            across: across.cast_unsigned(),
            along: along.cast_unsigned(),
        }
        .into(),
    }
}

/// One user's hold on the computer's keyboard and pointer, such as a person at a page, or a script.
///
/// Dropping it releases what it holds down that no other user does. An application whose user is reached
/// over a connection of its own, such as a page's, drops it when that connection goes.
pub struct Hands {
    grip: Arc<Grip>,
    user: u64,
}

/// Why an input was not sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotSent {
    /// It is somewhere on a display whose name is longer than any display's, 256 bytes.
    NoSuchDisplay,
    /// This key or button is held down already, by another user, or by this one where it is a tap. Only Shift,
    /// Control, Alt and Super can be held by several.
    Held,
    /// More is on its way than the computer keeps up with. It can be sent once some of that has arrived.
    Behind,
    /// It is text of more than 65,536 bytes.
    TooLong,
    /// The computer stopped taking inputs or the connection was lost, and why. [`Viewer::hands`] asks again.
    Stopped(String),
}

impl fmt::Display for NotSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchDisplay => f.write_str("the computer has no such display"),
            Self::Held => f.write_str("this key or button is already held down"),
            Self::Behind => f.write_str("the computer is still doing what was sent before"),
            Self::TooLong => write!(f, "text of more than {TEXT} bytes can't be sent at once"),
            Self::Stopped(why) => write!(f, "the computer stopped taking input: {why}"),
        }
    }
}

impl std::error::Error for NotSent {}

impl Hands {
    /// Sends `input`. Shift, Control, Alt or Super that another user holds too stays down until each lets it go. Of
    /// moves that wait to be sent, one that this user's next has overtaken is told as that one is.
    ///
    /// # Errors
    ///
    /// Why it was not sent.
    pub fn send(&self, input: Input) -> Result<Arrival, NotSent> {
        if input.at().is_some_and(|at| at.display.len() > NAME) {
            return Err(NotSent::NoSuchDisplay);
        }
        if matches!(&input, Input::Text(text) if text.len() > TEXT) {
            return Err(NotSent::TooLong);
        }
        let mut queue = locked(&self.grip.queue);
        if queue.closed {
            return Err(NotSent::Stopped(queue.stopped.clone().unwrap_or_default()));
        }
        let place = match (input.holds(), input) {
            (Some((held, false)), release) => queue.let_go(self.user, held, Some(release)),
            _ if queue.is_behind() => return Err(NotSent::Behind),
            (Some((held, true)), press) => {
                // Pressing what another holds would do nothing, and so would letting it go.
                let down = queue.down.get(&held);
                if down.is_some_and(|down| !held.is_shared() && !down.users.contains(&self.user)) {
                    return Err(NotSent::Held);
                }
                queue.press(self.user, held, press)
            }
            (None, Input::Tap { code }) => {
                if queue.down.contains_key(&Held::Key(code)) {
                    return Err(NotSent::Held);
                }
                // What counts is whether it was pressed.
                let press = queue.put(self.user, Input::Key { code, down: true });
                queue.put(self.user, Input::Key { code, down: false });
                press
            }
            (None, input) => queue.put(self.user, input),
        };
        let arrival = queue.arrival(place);
        drop(queue);
        self.grip.added.notify_one();
        Ok(arrival)
    }
}

impl Drop for Hands {
    fn drop(&mut self) {
        let mut queue = locked(&self.grip.queue);
        let holds = queue.down.iter();
        let holds = holds.filter(|(_, down)| down.users.contains(&self.user));
        let holds: Vec<_> = holds.map(|(held, _)| *held).collect();
        for held in holds {
            let release = held.release(queue.at.as_ref());
            queue.let_go(self.user, held, release);
        }
        queue.users.remove(&self.user);
        // The last one's going ends the control, once what is waiting has gone.
        queue.closed |= queue.users.is_empty();
        drop(queue);
        self.grip.added.notify_one();
    }
}

/// An input on its way.
pub struct Arrival(oneshot::Receiver<Result<(), Unarrived>>);

/// Why an input that was sent was not done, or may not have been.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unarrived {
    /// The computer did none of it, and said why, as where its keyboard has no key for a character of a text.
    NotDone(String),
    /// The computer stopped taking inputs before it said it had this one, and why. It may have done it.
    Stopped(String),
}

impl fmt::Display for Unarrived {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotDone(why) => write!(f, "the computer did not do it: {why}"),
            Self::Stopped(why) => write!(f, "the computer did not say it had it: {why}"),
        }
    }
}

impl std::error::Error for Unarrived {}

impl Arrival {
    /// Resolves once the computer has done it.
    ///
    /// # Errors
    ///
    /// The computer did not do it, or stopped taking inputs without saying it had this one.
    pub async fn arrived(self) -> Result<(), Unarrived> {
        let told = self.0.await;
        told.unwrap_or_else(|_| Err(Unarrived::Stopped(LEFT.to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use super::SHOWN;

    #[test]
    fn as_many_displays_are_shown_as_the_contract_allows() {
        let contract = crate::remote::contract();
        let picture = contract.kind("picture").expect("a kind");
        assert_eq!(picture.limit() as usize, SHOWN);
    }
}
