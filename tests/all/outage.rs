// SPDX-License-Identifier: BUSL-1.1
//! Losing the connection, for a while and for good.

use std::sync::atomic::Ordering;
use std::time::Duration;

use contracts_behaviors::testing::{idle, within};
use portal_remote::{NotSent, Presence, Unarrived};

use crate::support::{image, is, key, let_in, ready, session, until};

const LOST: &str = "the connection was lost";

#[tokio::test(start_paused = true)]
async fn keys_are_released_and_what_was_sent_meanwhile_is_never_done() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    assert_eq!(computer.done(), [key(4, true)]);

    shared.cut();
    // The viewer cannot tell yet, so this is on its way.
    let blind = viewer.send(key(0x28, true)).expect("sent");
    shared.shown_notices();
    idle().await;
    assert_eq!(computer.done(), [key(4, false)], "with no connection");
    shared.viewer_notices();
    idle().await;
    assert_eq!(*viewer.presence().borrow(), Presence::Lost);
    let late = viewer.send(key(5, true)).err();
    assert_eq!(late, Some(NotSent::Stopped(LOST.to_owned())));
    assert_eq!(
        within(blind.arrived()).await,
        Err(Unarrived::Stopped(LOST.to_owned()))
    );

    shared.mend();
    idle().await;
    assert_eq!(computer.done(), [], "the late key is never pressed");
    // And they carry on.
    ready(&viewer).await;
    let pressed = viewer.send(key(5, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(5, true)]);
}

/// Either side can be the first, or the only one, to notice.
#[tokio::test(start_paused = true)]
async fn a_loss_only_the_viewer_notices_releases_what_is_held() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    shared.cut();
    shared.viewer_notices();
    idle().await;
    shared.mend();
    idle().await;
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    ready(&viewer).await;
}

#[tokio::test(start_paused = true)]
async fn an_interruption_no_one_notices_loses_nothing() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    shared.cut();
    let released = viewer.send(key(4, false)).expect("sent");
    tokio::time::sleep(Duration::from_secs(5)).await;
    shared.mend();
    within(released.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
}

/// A loss is seen though the connection comes back before anything has looked.
#[tokio::test(start_paused = true)]
async fn a_loss_that_is_over_at_once_still_counts() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    shared.viewer_notices();
    shared.shown_notices();
    shared.mend();
    assert!(!picture.latest().current);
    until(&mut picture, |latest| latest.current).await;
    idle().await;
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
}

#[tokio::test(start_paused = true)]
async fn time_alone_changes_nothing() {
    let (viewer, computer, _shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(computer.done(), [key(4, true)], "still held");
    assert!(picture.latest().current);
}

/// What was on its way as the connection went is never called current once it is back.
#[tokio::test(start_paused = true)]
async fn an_old_picture_is_never_current_after_a_loss() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    shared.cut();
    for seed in 2..10 {
        computer.show("main", image(300, 200, seed));
        idle().await;
    }
    shared.viewer_notices();
    assert!(!picture.latest().current, "out of date");
    assert!(picture.latest().image.is_some(), "and still there");
    shared.mend();
    loop {
        let latest = picture.latest();
        if latest.current {
            assert!(is(&latest, &image(300, 200, 9)), "an old picture");
            break;
        }
        assert!(within(picture.changed()).await);
    }
}

/// The viewer asks for one picture at a time, so none pile up while it can't take them.
#[tokio::test(start_paused = true)]
async fn a_display_is_read_once_for_each_picture_asked_for() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    idle().await;
    let before = computer.read.load(Ordering::SeqCst);
    shared.cut();
    for seed in 2..30 {
        computer.show("main", image(100, 70, seed));
        idle().await;
    }
    // The one that had been asked for.
    assert_eq!(computer.read.load(Ordering::SeqCst), before + 1);
    shared.mend();
    until(&mut picture, |latest| is(latest, &image(100, 70, 29))).await;
}

/// With `end`, the session ends, and the computer starts another once it has restarted.
async fn restarting(end: impl FnOnce(&crate::support::Shared)) {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    end(&shared);
    idle().await;
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    assert_eq!(*viewer.presence().borrow(), Presence::Apart);
    let latest = picture.latest();
    assert!(latest.image.is_some() && !latest.current && latest.ended.is_none());
    assert!(matches!(
        viewer.send(key(4, true)),
        Err(NotSent::Stopped(_))
    ));

    computer.show("main", image(100, 70, 3));
    let next = session(&viewer, &computer).await;
    idle().await;
    assert!(!picture.latest().current, "let in again first");
    next.sharing.allow();
    until(&mut picture, |latest| is(latest, &image(100, 70, 3))).await;
    ready(&viewer).await;
}

#[tokio::test(start_paused = true)]
async fn a_picture_goes_on_after_a_session_that_was_lost() {
    restarting(|shared| shared.end()).await;
}

#[tokio::test(start_paused = true)]
async fn a_picture_goes_on_after_the_computer_leaves_to_restart() {
    restarting(|shared| shared.sharing.leave("Restarting.")).await;
}

/// The viewer can be heard before this side's Portal has said that the connection is back.
#[tokio::test(start_paused = true)]
async fn input_goes_on_as_the_connection_comes_back() {
    let (viewer, computer, shared) = let_in().await;
    shared.shown_notices();
    idle().await;
    shared.mend();
    ready(&viewer).await;
    idle().await;
    let pressed = viewer.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(4, true)]);
}

#[tokio::test(start_paused = true)]
async fn why_one_session_was_stopped_is_not_told_of_the_next() {
    let (viewer, computer, shared) = let_in().await;
    shared.sharing.stop("enough");
    idle().await;
    let refused = || viewer.displays().borrow().refused.clone();
    assert_eq!(refused().as_deref(), Some("enough"));
    viewer.leave();
    // No one has let it in to this one yet.
    let _next = session(&viewer, &computer).await;
    idle().await;
    assert_eq!(refused(), None);
}

#[tokio::test(start_paused = true)]
async fn a_loss_while_waiting_to_be_let_in_is_got_over() {
    let (viewer, computer) = (
        portal_remote::Viewer::new(),
        crate::support::Computer::new(),
    );
    let shared = session(&viewer, &computer).await;
    idle().await;
    shared.viewer_notices();
    shared.shown_notices();
    idle().await;
    shared.mend();
    idle().await;
    shared.sharing.allow();
    ready(&viewer).await;
    let pressed = viewer.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
}

/// A picture asked for before the viewer was let in goes on in the next session.
#[tokio::test(start_paused = true)]
async fn a_picture_not_yet_let_in_goes_on_after_the_computer_leaves() {
    let (viewer, computer) = (
        portal_remote::Viewer::new(),
        crate::support::Computer::new(),
    );
    let mut picture = viewer.picture("main");
    let shared = session(&viewer, &computer).await;
    idle().await;
    shared.sharing.leave("Restarting.");
    idle().await;
    assert_eq!(picture.latest().ended, None);
    let next = session(&viewer, &computer).await;
    next.sharing.allow();
    until(&mut picture, |latest| latest.current).await;
}
