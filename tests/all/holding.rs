// SPDX-License-Identifier: BUSL-1.1
//! What is held down, and what becomes of an input that is refused.

use std::sync::atomic::Ordering;

use contracts_behaviors::testing::{idle, sides_as, within};
use contracts_behaviors::typed::{Given, Next, stock};
use portal_remote::remote::{self, control, displays, input, layout, picture};
use portal_remote::{Button, Connection, Input, NotSent, Point, Unarrived, shown};

use crate::support::{Computer, OFF, image, is, key, let_in, ready, until};

fn at(x: u64) -> Point {
    let display = "main".to_owned();
    Point { display, x, y: 1 }
}

fn left(x: u64, down: bool) -> Input {
    Input::Button {
        at: at(x),
        button: Button::Left,
        down,
    }
}

#[tokio::test(start_paused = true)]
async fn a_press_can_be_made_after_one_that_was_refused() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let first = within(viewer.send(left(OFF, true)).unwrap().arrived()).await;
    assert!(matches!(first, Err(Unarrived::NotDone(_))));
    let again = viewer.send(left(1, true)).unwrap();
    within(again.arrived()).await.unwrap();
    assert_eq!(computer.done(), [left(1, true)]);
}

/// A viewer of its own making, that presses a button where it is, and then where nothing is.
#[tokio::test(start_paused = true)]
async fn hostile_viewer_leaves_no_button_down() {
    let (one, other, _session) = sides_as(&remote::contract(), remote::viewer::SIDE)
        .await
        .unwrap();
    let (_up, connection) = Connection::new();
    let computer = Computer::new();
    let (bindings, sharing) = shown(computer.clone(), connection);
    let _showing = bindings.run(other).unwrap();
    sharing.allow();
    let viewing = remote::viewer::Bindings {
        control: control::Viewer::<()>::new(),
        displays: displays::Viewer::<()>::new(),
        input: input::Viewer::new(input::ViewerSources {
            context: Given::<()>::new(),
            sending: |_, _| {
                let press = |x| {
                    remote::Button {
                        display: "main".to_owned(),
                        x,
                        y: 1,
                        button: 0,
                        down: true,
                    }
                    .into()
                };
                stock::list([press(1), press(OFF)], input::Sending::Done)
            },
        }),
        layout: layout::Viewer::<()>::new(),
        picture: picture::Viewer::new(picture::ViewerSources {
            context: Given::<()>::new(),
            drawn: |_, _| stock::once(async { picture::Drawn::Next }),
        }),
    }
    .run(one)
    .unwrap();
    let mut control = viewing
        .control
        .open_awaited(remote::Control { number: 1 }, ())
        .unwrap();
    assert!(matches!(
        control.next().await,
        Next::Received(control::Received::Taking)
    ));
    viewing.input.open(remote::Begin { number: 1 }, ()).unwrap();
    idle().await;
    sharing.stop("enough");
    within(sharing.released()).await;
    assert_eq!(computer.done(), [left(1, true), left(1, false)]);
}

/// As the example at the top of lib.rs reads a picture.
#[tokio::test(start_paused = true)]
async fn a_display_shown_twice_is_seen_twice_though_it_does_not_change() {
    let (viewer, _computer, _shared) = let_in().await;
    let mut first = viewer.picture("main");
    until(&mut first, |latest| latest.current).await;
    let mut second = viewer.picture("main");
    assert!(within(second.changed()).await);
    assert!(is(&second.latest(), &image(100, 70, 1)));
}

#[tokio::test(start_paused = true)]
async fn a_release_that_fails_badly_does_not_end_all_input() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).unwrap();
    viewer.send(key(0xe1, true)).unwrap();
    idle().await;
    computer.fragile.store(true, Ordering::SeqCst);
    shared.viewer_notices();
    shared.shown_notices();
    shared.mend();
    idle().await;
    computer.fragile.store(false, Ordering::SeqCst);
    ready(&viewer).await;
    let pressed = viewer.send(key(5, true)).unwrap();
    within(pressed.arrived()).await.unwrap();
    // One that can't be released leaves the others to be.
    let done = [
        key(4, true),
        key(0xe1, true),
        key(0xe1, false),
        key(5, true),
    ];
    assert_eq!(computer.done(), done);
}

/// What waits for a computer that says nothing is bounded, and letting go is never refused.
#[tokio::test(start_paused = true)]
async fn a_computer_that_is_far_behind_is_sent_no_more() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(0xe1, true)).expect("sent");
    idle().await;
    shared.cut();
    let sent = (0..5000).take_while(|_| viewer.send(Input::Tap { code: 5 }).is_ok());
    // A tap is two inputs.
    assert_eq!(sent.count(), 256 / 2);
    assert_eq!(viewer.send(key(4, true)).err(), Some(NotSent::Behind));
    // Nor is there room to let go of what isn't held.
    assert_eq!(viewer.send(key(4, false)).err(), Some(NotSent::Behind));
    let released = viewer.send(key(0xe1, false)).expect("never refused");
    shared.mend();
    within(released.arrived()).await.expect("arrived");
    assert_eq!(computer.done().last(), Some(&key(0xe1, false)));
    assert!(viewer.send(key(4, true)).is_ok());
}

#[tokio::test(start_paused = true)]
async fn releasing_lets_go_of_what_is_held_and_nothing_else() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let sent = [key(0xe0, true), key(4, true), key(4, false), left(7, true)];
    for input in sent.clone() {
        viewer.send(input).unwrap();
    }
    viewer.release();
    viewer.release();
    let next = viewer.send(key(5, true)).unwrap();
    within(next.arrived()).await.unwrap();
    let released = [key(0xe0, false), left(7, false), key(5, true)];
    assert_eq!(computer.done(), [&sent[..], &released].concat());
}

#[tokio::test(start_paused = true)]
async fn all_that_is_held_is_released_once_whatever_came_last() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    let sent = [key(5, true), key(5, false), left(7, true), key(4, true)];
    for input in sent.clone() {
        viewer.send(input).unwrap();
    }
    idle().await;
    shared.shown_notices();
    idle().await;
    let released = [key(4, false), left(7, false)];
    assert_eq!(computer.done(), [&sent[..], &released].concat());
}

/// Whoever is told that the computer gave up on an input can go on once it is ready, at whatever moment they ask.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_goes_on_as_soon_as_it_is_ready_again() {
    let (viewer, _computer, _shared) = let_in().await;
    for _ in 0..200 {
        viewer.ready().await.unwrap();
        let failed = viewer.send(Input::Text("crash".to_owned())).expect("ready");
        assert!(failed.arrived().await.is_err());
    }
}
