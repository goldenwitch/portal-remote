// SPDX-License-Identifier: BUSL-1.1
//! What each user is told of what they and the others do, and what is held.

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

#[tokio::test(start_paused = true)]
async fn a_refused_press_does_not_keep_the_button_from_others() {
    let (viewer, _computer, _shared) = let_in().await;
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    let first = within(script.send(left(OFF, true)).unwrap().arrived()).await;
    assert!(first.is_err());
    assert!(
        person.send(left(1, true)).is_ok(),
        "refused as held, and nothing is"
    );
}

/// The second user's Shift is on its way in the first's press, and is never pressed.
#[tokio::test(start_paused = true)]
async fn a_shared_press_is_not_told_before_it_is_done() {
    let (viewer, computer, shared) = let_in().await;
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    shared.cut();
    let one = person.send(key(0xe1, true)).unwrap();
    let other = script.send(key(0xe1, true)).unwrap();
    let other = tokio::time::timeout(Duration::from_secs(1), other.arrived()).await;
    shared.viewer_notices();
    shared.shown_notices();
    shared.mend();
    assert!(within(one.arrived()).await.is_err());
    idle().await;
    assert_eq!(computer.done(), []);
    assert!(!matches!(other, Ok(Ok(()))), "told that it was done");
}

#[tokio::test(start_paused = true)]
async fn a_tap_of_a_shared_key_is_done_if_told_so() {
    let (viewer, computer, _shared) = let_in().await;
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    person.send(key(0xe3, true)).unwrap();
    idle().await;
    computer.done();
    assert_eq!(
        script.send(Input::Tap { code: 0xe3 }).err(),
        Some(NotSent::Held)
    );
    assert_eq!(
        person.send(Input::Tap { code: 0xe3 }).err(),
        Some(NotSent::Held)
    );
}

/// One user's move to nowhere replaces another's good one, which is lost.
#[tokio::test(start_paused = true)]
async fn a_bad_move_does_not_undo_anothers() {
    let (viewer, computer, _shared) = let_in().await;
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    let good = person.send(Input::Move(at(1))).unwrap();
    let bad = script.send(Input::Move(at(OFF))).unwrap();
    let (good, bad) = (within(good.arrived()).await, within(bad.arrived()).await);
    assert!(bad.is_err());
    assert_eq!((good, computer.done()), (Ok(()), vec![Input::Move(at(1))]));
}

#[tokio::test(start_paused = true)]
async fn a_bad_move_is_not_told_as_done() {
    let (viewer, _computer, _shared) = let_in().await;
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    let bad = script.send(Input::Move(at(OFF))).unwrap();
    person.send(Input::Move(at(1))).unwrap();
    assert!(
        within(bad.arrived()).await.is_err(),
        "told that the move past the edge was done"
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
async fn a_second_user_sees_a_display_that_does_not_change() {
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
