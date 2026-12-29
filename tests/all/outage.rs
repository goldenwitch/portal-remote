// SPDX-License-Identifier: BUSL-1.1
//! Losing the connection, for a while and for good.

use std::time::Duration;

use contracts_behaviors::testing::{idle, within};
use contracts_portal::memory::lose;
use portal_remote::{NotSent, Presence, Unarrived};

use crate::support::{image, is, key, let_in, session, until};

const QUIET: &str = "nothing was heard from the viewer";

#[tokio::test(start_paused = true)]
async fn keys_are_released_and_what_was_sent_meanwhile_is_never_done() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    let hands = within(viewer.hands()).await.expect("let in");
    hands.send(key(4, true)).expect("sent");
    idle().await;
    assert_eq!(computer.done(), [key(4, true)]);

    shared.up.send_replace(false);
    // The viewer cannot tell yet, so this is on its way.
    let blind = hands.send(key(0x28, true)).expect("sent");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        computer.done(),
        [key(4, false)],
        "released with no connection"
    );
    assert_eq!(*viewer.presence().borrow(), Presence::Quiet);
    assert!(!picture.latest().current, "out of date");
    assert!(picture.latest().image.is_some(), "and still there");
    assert_eq!(hands.send(key(5, true)).err(), Some(NotSent::Quiet));
    // Letting go is not refused.
    assert!(hands.send(key(4, false)).is_ok());
    computer.show("main", image(100, 70, 2));

    shared.up.send_replace(true);
    until(&mut picture, |latest| is(latest, &image(100, 70, 2))).await;
    assert_eq!(
        within(blind.arrived()).await,
        Err(Unarrived(QUIET.to_owned()))
    );
    idle().await;
    assert_eq!(computer.done(), [], "the late key is never pressed");

    // And they carry on.
    let hands = within(viewer.hands()).await.expect("let in");
    let pressed = hands.send(key(5, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(5, true)]);
}

#[tokio::test(start_paused = true)]
async fn a_short_interruption_loses_nothing() {
    let (viewer, computer, shared) = let_in().await;
    let hands = within(viewer.hands()).await.expect("let in");
    hands.send(key(4, true)).expect("sent");
    idle().await;
    shared.up.send_replace(false);
    let released = hands.send(key(4, false)).expect("sent");
    tokio::time::sleep(Duration::from_secs(1)).await;
    shared.up.send_replace(true);
    within(released.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    assert_eq!(*viewer.presence().borrow(), Presence::Here);
}

#[tokio::test(start_paused = true)]
async fn a_still_display_and_an_idle_hand_are_not_taken_for_a_lost_connection() {
    let (viewer, computer, _shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    let hands = within(viewer.hands()).await.expect("let in");
    hands.send(key(4, true)).expect("sent");
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(computer.done(), [key(4, true)], "still held");
    assert!(picture.latest().current);
}

#[tokio::test(start_paused = true)]
async fn a_picture_goes_on_in_the_next_session() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    let hands = within(viewer.hands()).await.expect("let in");
    hands.send(key(4, true)).expect("sent");
    idle().await;
    // The computer restarts.
    lose(&shared.handle);
    idle().await;
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    assert_eq!(*viewer.presence().borrow(), Presence::Apart);
    let latest = picture.latest();
    assert!(latest.image.is_some() && !latest.current && latest.ended.is_none());
    assert!(matches!(hands.send(key(4, true)), Err(NotSent::Stopped(_))));

    computer.show("main", image(100, 70, 3));
    let next = session(&viewer, &computer).await;
    idle().await;
    assert!(!picture.latest().current, "let in again first");
    next.sharing.allow();
    until(&mut picture, |latest| is(latest, &image(100, 70, 3))).await;
    assert!(within(viewer.hands()).await.is_ok());
}

/// The image may be one the display showed before the outage, and is then not called current.
#[tokio::test(start_paused = true)]
async fn a_picture_that_is_still_catching_up_after_an_outage_is_not_current() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    // Pictures pile up on the way, and the display then changes once more.
    shared.up.send_replace(false);
    for seed in 2..10 {
        computer.show("main", image(300, 200, seed));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let last = image(300, 200, 9);
    shared.up.send_replace(true);
    let mut older = 0;
    loop {
        let latest = picture.latest();
        if latest.current {
            assert!(is(&latest, &last), "an old picture was called current");
            break;
        }
        older += usize::from(latest.image.as_deref() != Some(&last));
        assert!(within(picture.changed()).await);
    }
    assert!(older > 1, "the older pictures were seen, as out of date");
}
