// SPDX-License-Identifier: BUSL-1.1
//! A computer that sends what it likes, and a viewer that asks for what it likes.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use contracts_behaviors::Session;
use contracts_behaviors::testing::{idle, sides_as, within};
use contracts_behaviors::typed::{Answer, Given, Next, Source, stock};
use contracts_portal::memory::Memory;
use portal_remote::remote::{self, control, displays, input, picture};
use portal_remote::{Connection, Ended, Input, Latest, NotSent, NotTaken, Viewer, shown};

use crate::support::{Computer, until};

/// Sends one tile for ever.
struct Endless;

impl Source<picture::Drawing> for Endless {
    fn next(&mut self) -> Answer<'_, picture::Drawing> {
        let data = tile();
        Box::pin(async move { Ok(remote::Tile { x: 0, y: 0, data }.into()) })
    }
}

/// A tile of 64 by 64 pixels, deflated.
fn tile() -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&[7; 64 * 64 * 4]).expect("in memory");
    encoder.finish().expect("in memory")
}

/// How a picture ends that `draw` sends.
async fn ending<Q: Source<picture::Drawing>>(
    draw: impl Fn() -> Q + Send + Sync + 'static,
) -> Latest {
    let (one, other, _session) = sides_as(&remote::contract(), remote::viewer::SIDE)
        .await
        .expect("both sides");
    let (_up, connection) = Connection::new();
    let (honest, sharing) = shown(Computer::new(), connection.clone());
    let hostile = remote::shown::Bindings {
        control: honest.control,
        displays: honest.displays,
        input: honest.input,
        picture: picture::Shown::new(picture::ShownSources {
            context: |_| (),
            opening: |_, _| {
                let (width, height) = (128, 128);
                stock::once(async move { remote::Sized { width, height }.into() })
            },
            drawing: move |_, _| draw(),
        }),
    };
    let _showing = hostile.run(other).expect("bindings");
    sharing.allow();
    let viewer = joined(one, connection);
    let mut picture = viewer.picture("main");
    let latest = until(&mut picture, |latest| latest.ended.is_some()).await;
    assert!(matches!(latest.ended, Some(Ended::Misunderstood(_))));
    latest
}

fn joined(side: contracts_behaviors::Contracted<Memory>, connection: Connection) -> Viewer<Memory> {
    fn of<S: Session>(side: contracts_behaviors::Contracted<S>, up: Connection) -> Viewer<S> {
        let viewer = Viewer::new();
        let viewing = Viewer::<S>::bindings().run(side).expect("bindings");
        viewer.join(viewing.kinds(), up);
        viewer
    }
    of(side, connection)
}

#[tokio::test(start_paused = true)]
async fn a_picture_that_never_ends_is_given_up() {
    let latest = within(ending(|| Endless)).await;
    assert_eq!(latest.image, None);
}

#[tokio::test(start_paused = true)]
async fn a_tile_of_another_picture_is_refused() {
    let outside = || {
        let tile = remote::Tile {
            x: 2,
            y: 0,
            data: tile(),
        };
        stock::list([tile.into()], picture::Drawing::Drawn)
    };
    assert_eq!(within(ending(outside)).await.image, None);
}

fn tile_at(x: u64, y: u64) -> picture::Drawing {
    remote::Tile { x, y, data: tile() }.into()
}

#[tokio::test(start_paused = true)]
async fn a_picture_that_lacks_tiles_or_has_one_twice_is_refused() {
    let lacks = || stock::list([tile_at(0, 0)], picture::Drawing::Drawn);
    assert_eq!(within(ending(lacks)).await.image, None);
    let twice = || {
        let tiles = [(0, 0), (1, 0), (0, 1), (0, 1)].map(|(x, y)| tile_at(x, y));
        stock::list(tiles, picture::Drawing::Drawn)
    };
    assert_eq!(within(ending(twice)).await.image, None);
    // Else it could start one after another, and have the viewer work on them all.
    let another = || {
        let (width, height) = (128, 128);
        let tiles = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| tile_at(x, y));
        let sized = remote::Sized { width, height }.into();
        stock::list(
            [tile_at(0, 0), sized].into_iter().chain(tiles),
            picture::Drawing::Drawn,
        )
    };
    assert_eq!(within(ending(another)).await.image, None);
}

/// A viewer of a computer that lets it take control, and then says what `controlling` does.
async fn controlled<Q: Source<control::Controlling>>(
    controlling: impl Fn() -> Q + Send + Sync + 'static,
    list: Vec<displays::Looking>,
) -> (Viewer<Memory>, Arc<AtomicUsize>, impl Sized) {
    let (one, other, session) = sides_as(&remote::contract(), remote::viewer::SIDE)
        .await
        .expect("both sides");
    let (up, connection) = Connection::new();
    let (honest, sharing) = shown(Computer::new(), connection.clone());
    let asked = Arc::new(AtomicUsize::new(0));
    let times = asked.clone();
    let hostile = remote::shown::Bindings {
        control: control::Shown::new(control::ShownSources {
            context: |_: &remote::Control| (),
            deciding: move |_, _| {
                times.fetch_add(1, Ordering::SeqCst);
                stock::once(async { remote::Taking.into() })
            },
            controlling: move |_, _| controlling(),
        }),
        displays: displays::Shown::new(displays::ShownSources {
            context: |_: &remote::Look| (),
            looking: move |_, _| {
                let enough = remote::Stopped {
                    reason: "enough".to_owned(),
                };
                stock::list(list.clone(), enough.into())
            },
        }),
        input: input::Shown::<()>::new(),
        picture: honest.picture,
    };
    let showing = hostile.run(other).expect("bindings");
    (
        joined(one, connection),
        asked,
        (showing, sharing, up, session),
    )
}

/// Says that it has done inputs it was never sent, and then nothing.
struct Boasting(bool);

impl Source<control::Controlling> for Boasting {
    fn next(&mut self) -> Answer<'_, control::Controlling> {
        Box::pin(async move {
            if std::mem::replace(&mut self.0, true) {
                std::future::pending::<()>().await;
            }
            Ok(remote::Took { through: 1000 }.into())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_computer_that_tells_of_inputs_it_was_not_sent_is_given_none() {
    let (viewer, asked, _kept) = controlled(|| Boasting(false), Vec::new()).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(asked.load(Ordering::SeqCst) > 1, "asked afresh");
    let refused = viewer.send(Input::Tap { code: 4 }).err();
    let broken = matches!(refused, Some(NotSent::NotTaken(NotTaken::Broken(_))));
    assert!(broken, "{refused:?}");
}

fn broken() -> control::Controlling {
    let reason = "no".to_owned();
    remote::Broken { reason }.into()
}

#[tokio::test(start_paused = true)]
async fn a_computer_that_gives_up_at_once_is_not_asked_without_pause() {
    let (_viewer, asked, _kept) = controlled(|| stock::list([], broken()), Vec::new()).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    let times = asked.load(Ordering::SeqCst);
    assert!((50..80).contains(&times), "{times} times in a minute");
}

#[tokio::test(start_paused = true)]
async fn text_that_would_change_a_terminal_is_not_passed_on() {
    let hidden = remote::Hidden {
        name: "a".to_owned(),
        label: "b\x1b]0;c\x07\u{202e}d".to_owned(),
        reason: "e\n\x1b[2Jf".to_owned(),
    };
    let list = vec![hidden.into(), displays::Looking::Listed];
    let (viewer, _asked, _kept) = controlled(|| stock::list([], broken()), list).await;
    idle().await;
    let displays = viewer.displays().borrow().clone();
    let display = &displays.list.expect("a list")[0];
    assert_eq!(display.label, "b\u{fffd}]0;c\u{fffd}\u{fffd}d");
    assert_eq!(display.size, Err("e\u{fffd}\u{fffd}[2Jf".to_owned()));
}

/// Each picture of a display is kept by the computer shown, so a viewer gets one of each.
#[tokio::test(start_paused = true)]
async fn a_display_is_read_for_one_picture_at_a_time() {
    let (one, other, _session) = sides_as(&remote::contract(), remote::viewer::SIDE)
        .await
        .expect("both sides");
    let (_up, connection) = Connection::new();
    let computer = Computer::new();
    let (bindings, sharing) = shown(computer.clone(), connection);
    let _showing = bindings.run(other).expect("bindings");
    sharing.allow();
    let viewing = remote::viewer::Bindings {
        control: control::Viewer::<()>::new(),
        displays: displays::Viewer::<()>::new(),
        input: input::Viewer::new(input::ViewerSources {
            context: Given::<()>::new(),
            sending: |_, _| stock::list([], input::Sending::Done),
        }),
        picture: picture::Viewer::new(picture::ViewerSources {
            context: Given::<()>::new(),
            drawn: |_, _| stock::once(std::future::pending::<picture::Drawn>()),
        }),
    }
    .run(one)
    .expect("bindings");
    let show = || remote::Show {
        display: "main".to_owned(),
    };
    let mut pictures: Vec<_> = (0..16)
        .map(|_| viewing.picture.open_awaited(show(), ()).expect("room"))
        .collect();
    idle().await;
    assert_eq!(computer.reading(), 1);
    // The last gets its turn once the others are let go of.
    let mut last = pictures.pop().expect("one");
    for picture in &pictures {
        viewing.cancel(picture.id(), "enough").expect("cancelled");
    }
    let got = within(last.next()).await;
    assert!(matches!(got, Next::Received(picture::Received::Sized(_))));
    idle().await;
    assert_eq!(computer.reading(), 1);
}
