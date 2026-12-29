// SPDX-License-Identifier: BUSL-1.1
//! What is held, what becomes of an input that is refused, and who has the computer's keyboard and pointer.

use std::sync::atomic::Ordering;
use std::time::Duration;

use contracts_behaviors::testing::{idle, sides_as, within};
use contracts_behaviors::typed::{Given, Next, stock};
use portal_remote::remote::{self, control, displays, input, layout, picture};
use portal_remote::{Button, Connection, Input, NotSent, NotTaken, Point, Unarrived, shown};

use crate::support::{Computer, OFF, image, is, key, let_in, until};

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

/// A press that was refused is not held: pressing again must press, or not be told as done.
#[tokio::test(start_paused = true)]
async fn a_press_after_a_refused_one_is_done_if_told_so() {
    let (viewer, computer, _shared) = let_in().await;
    let hands = within(viewer.hands()).await.unwrap();
    let first = within(hands.send(left(OFF, true)).unwrap().arrived()).await;
    assert!(matches!(first, Err(Unarrived::NotDone(_))));
    let again = within(hands.send(left(1, true)).unwrap().arrived()).await;
    idle().await;
    let done = computer.done();
    assert!(
        again.is_err() || done == [left(1, true)],
        "told {again:?}, done {done:?}"
    );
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
    let done = computer.done();
    assert_eq!(
        done.len(),
        2,
        "released() says nothing is held, and it is still down: {done:?}"
    );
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
async fn as_the_example_reads_a_display_too_many_says_why() {
    let (viewer, _computer, _shared) = let_in().await;
    let _held: Vec<_> = (0..16).map(|n| viewer.picture(&format!("d{n}"))).collect();
    let mut last = viewer.picture("one more");
    let mut why = None;
    while last.changed().await {
        why = last.latest().ended;
    }
    assert!(why.is_some());
}

#[tokio::test(start_paused = true)]
async fn asking_again_as_the_connection_goes_ends_with_it() {
    let (viewer, _computer, shared) = let_in().await;
    let before = within(viewer.hands()).await.unwrap();
    shared.cut();
    drop(before);
    idle().await;
    let (hands, ()) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(600), viewer.hands()),
        async {
            idle().await;
            shared.viewer_notices();
        }
    );
    assert_eq!(hands.expect("still waiting").err(), Some(NotTaken::Lost));
}

#[tokio::test(start_paused = true)]
async fn a_release_that_fails_badly_does_not_end_all_hands() {
    let (viewer, computer, shared) = let_in().await;
    let hands = within(viewer.hands()).await.unwrap();
    hands.send(key(4, true)).unwrap();
    hands.send(key(0xe1, true)).unwrap();
    idle().await;
    computer.fragile.store(true, Ordering::SeqCst);
    shared.viewer_notices();
    shared.shown_notices();
    shared.mend();
    idle().await;
    computer.fragile.store(false, Ordering::SeqCst);
    let done = computer.done();
    let again = tokio::time::timeout(Duration::from_secs(600), viewer.hands()).await;
    assert!(again.is_ok(), "no one can have hands again; done {done:?}");
}

/// What waits for a computer that says nothing is bounded, and letting go is never refused.
#[tokio::test(start_paused = true)]
async fn a_computer_that_is_far_behind_is_sent_no_more() {
    let (viewer, computer, shared) = let_in().await;
    let hands = within(viewer.hands()).await.expect("let in");
    hands.send(key(0xe1, true)).expect("sent");
    idle().await;
    shared.cut();
    let sent = (0..5000).take_while(|_| hands.send(Input::Tap { code: 5 }).is_ok());
    assert!((100..2000).contains(&sent.count()));
    assert_eq!(hands.send(key(4, true)).err(), Some(NotSent::Behind));
    let released = hands.send(key(0xe1, false)).expect("never refused");
    shared.mend();
    within(released.arrived()).await.expect("arrived");
    assert_eq!(computer.done().last(), Some(&key(0xe1, false)));
    assert!(hands.send(key(4, true)).is_ok());
}

#[tokio::test(start_paused = true)]
async fn one_has_the_keyboard_and_pointer_at_a_time() {
    let (viewer, computer, _shared) = let_in().await;
    let page = within(viewer.hands()).await.unwrap();
    page.send(key(4, true)).unwrap();
    assert_eq!(within(viewer.hands()).await.err(), Some(NotTaken::InUse));
    // Letting them go releases what is held, and they can be had again at once.
    drop(page);
    let next = within(viewer.hands()).await.unwrap();
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    within(next.send(key(5, true)).unwrap().arrived())
        .await
        .unwrap();
}

/// Those that have stopped needn't be dropped before others are asked for.
#[tokio::test(start_paused = true)]
async fn hands_that_a_loss_ended_are_not_in_use() {
    let (viewer, _computer, shared) = let_in().await;
    let _before = within(viewer.hands()).await.unwrap();
    shared.viewer_notices();
    shared.shown_notices();
    shared.mend();
    idle().await;
    assert!(within(viewer.hands()).await.is_ok());
}
