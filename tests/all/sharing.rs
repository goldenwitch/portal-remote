// SPDX-License-Identifier: BUSL-1.1
//! Letting a viewer in, showing it displays, and doing what it says.

use std::sync::atomic::Ordering;
use std::time::Duration;

use contracts_behaviors::testing::{idle, within};
use portal_remote::{
    Button, Display, Input, Layout, NotSent, NotTaken, Point, Presence, Unarrived, Viewer,
};

use crate::support::{Computer, display, image, is, key, let_in, ready, session, until};

#[tokio::test(start_paused = true)]
async fn nothing_is_shown_or_pressed_until_the_viewer_is_let_in() {
    let (viewer, computer) = (Viewer::new(), Computer::new());
    let shared = session(&viewer, &computer).await;
    let mut picture = viewer.picture("main");
    let (taken, ()) = tokio::join!(viewer.ready(), async {
        idle().await;
        // The person has not answered yet, and the viewer can tell the computer is there.
        assert_eq!(*viewer.presence().borrow(), Presence::Here);
        assert_eq!(viewer.displays().borrow().list, None);
        assert_eq!(picture.latest().image, None);
        assert_eq!(computer.opened.load(Ordering::SeqCst), 0);
        shared.sharing.allow();
    });
    until(&mut picture, |latest| is(latest, &image(100, 70, 1))).await;
    taken.expect("let in");
    let pressed = viewer.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(4, true)]);
}

#[tokio::test(start_paused = true)]
async fn a_viewer_that_is_refused_is_told_why() {
    let (viewer, computer) = (Viewer::new(), Computer::new());
    let shared = session(&viewer, &computer).await;
    shared.sharing.stop("not now");
    // What was stopped stays so for the session.
    shared.sharing.allow();
    let refused = within(viewer.ready()).await.err();
    assert_eq!(refused, Some(NotTaken::Refused("not now".to_owned())));
    let mut picture = viewer.picture("main");
    let latest = until(&mut picture, |latest| latest.ended.is_some()).await;
    assert_eq!(latest.ended.as_deref(), Some("not now"));
    assert_eq!(
        viewer.displays().borrow().refused.as_deref(),
        Some("not now")
    );
    assert_eq!(computer.opened.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn stopping_takes_effect_at_the_computer_shown_whatever_the_viewer_does() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    assert_eq!(computer.done(), [key(4, true)]);
    // Nothing the viewer sends arrives, and nothing it is sent does either.
    shared.cut();
    let late = viewer.send(key(5, true)).expect("sent");
    shared.sharing.stop("that's enough");
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(computer.done(), [key(4, false)], "released at once");
    computer.show("main", image(100, 70, 2));
    shared.mend();

    let latest = until(&mut picture, |latest| latest.ended.is_some()).await;
    assert_eq!(latest.ended.as_deref(), Some("that's enough"));
    assert!(!latest.current);
    assert_eq!(latest.image.as_deref(), Some(&image(100, 70, 1)));
    let late = within(late.arrived()).await;
    assert_eq!(late, Err(Unarrived::Stopped("that's enough".to_owned())));
    let refused = viewer.send(key(5, true)).err();
    assert_eq!(refused, Some(NotSent::Stopped("that's enough".to_owned())));
    assert_eq!(computer.done(), []);
}

#[tokio::test(start_paused = true)]
async fn an_application_that_drops_its_hold_stops_the_sharing() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    drop(shared.sharing);
    idle().await;
    assert_eq!(*viewer.presence().borrow(), Presence::Apart);
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    assert!(viewer.send(key(5, true)).is_err());
}

#[tokio::test(start_paused = true)]
async fn displays_are_told_as_they_change_and_those_that_cannot_be_shown_with_why() {
    let (viewer, computer, _shared) = let_in().await;
    let list = async || {
        idle().await;
        viewer.displays().borrow().list.clone()
    };
    assert_eq!(list().await, Some(vec![display("main")]));
    let hidden = Display {
        size: Err("its driver does not start".to_owned()),
        ..display("side")
    };
    let both = vec![display("main"), hidden];
    computer.displays.send_replace(both.clone());
    assert_eq!(list().await, Some(both));
    computer.displays.send_replace(Vec::new());
    assert_eq!(list().await, Some(Vec::new()), "a computer with none");
}

#[tokio::test(start_paused = true)]
async fn a_picture_is_exact_as_the_display_changes_and_changes_size() {
    let (viewer, computer, _shared) = let_in().await;
    let mut picture = viewer.picture("main");
    for now in [image(100, 70, 1), image(100, 70, 2), image(300, 200, 3)] {
        computer.show("main", now.clone());
        until(&mut picture, |latest| is(latest, &now)).await;
    }
    computer.unplug("main");
    let latest = until(&mut picture, |latest| latest.ended.is_some()).await;
    assert_eq!(latest.ended.as_deref(), Some("the display was unplugged"));
    // Plugged in again, it can be asked for again.
    computer.show("main", image(100, 70, 4));
    let mut again = viewer.picture("main");
    until(&mut again, |latest| is(latest, &image(100, 70, 4))).await;
}

#[tokio::test(start_paused = true)]
async fn a_picture_is_received_once_however_many_look_at_it() {
    let (viewer, computer, shared) = let_in().await;
    let (mut one, mut other) = (viewer.picture("main"), viewer.picture("main"));
    until(&mut one, |latest| latest.current).await;
    until(&mut other, |latest| latest.current).await;
    assert_eq!(computer.opened.load(Ordering::SeqCst), 1);
    drop(one);
    computer.show("main", image(100, 70, 2));
    until(&mut other, |latest| is(latest, &image(100, 70, 2))).await;
    drop(other);
    idle().await;
    let mut third = viewer.picture("main");
    until(&mut third, |latest| latest.current).await;
    assert_eq!(computer.opened.load(Ordering::SeqCst), 2);
    drop(shared);
}

#[tokio::test(start_paused = true)]
async fn inputs_are_done_in_order_and_as_they_were_sent() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let at = Point {
        display: "main".to_owned(),
        x: 12,
        y: 34,
    };
    let button = |down| Input::Button {
        at: at.clone(),
        button: Button::Right,
        down,
    };
    let sent = [
        Input::Move(at.clone()),
        button(true),
        button(false),
        Input::Scroll {
            at: at.clone(),
            across: -120,
            along: 40,
        },
        Input::Text("hello".to_owned()),
        key(0xe0, true),
        key(0xe0, false),
    ];
    let arrivals = sent.clone().map(|input| viewer.send(input).expect("sent"));
    for arrival in arrivals {
        within(arrival.arrived()).await.expect("arrived");
    }
    assert_eq!(computer.done(), sent);
    let long = "a".repeat(65536);
    let typed = viewer.send(Input::Text(long.clone())).expect("sent");
    within(typed.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [Input::Text(long.clone())]);
    let too_long = viewer.send(Input::Text(long + "a")).err();
    assert_eq!(too_long, Some(NotSent::TooLong));
}

#[tokio::test(start_paused = true)]
async fn of_moves_that_wait_the_last_is_done() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let to = |x| {
        let display = "main".to_owned();
        Input::Move(Point { display, x, y: 0 })
    };
    let arrivals: Vec<_> = (0..1000)
        .map(|x| viewer.send(to(x)).expect("sent"))
        .collect();
    for arrival in arrivals {
        within(arrival.arrived()).await.expect("arrived");
    }
    let done = computer.done();
    assert!(done.len() < 10, "{} moves", done.len());
    assert_eq!(done.last(), Some(&to(999)));
}

#[tokio::test(start_paused = true)]
async fn a_layout_is_told_and_corrected() {
    let (viewer, computer, _shared) = let_in().await;
    let certain = within(viewer.layout("main")).await;
    assert!(matches!(certain, Err(NotTaken::Refused(_))), "{certain:?}");
    let right = Layout {
        width: 100,
        height: 70,
        stride: 512,
        format: "xrgb8888".to_owned(),
    };
    let corrected = within(viewer.correct("main", right.clone())).await;
    assert_eq!(corrected, Ok(right.clone()));
    assert_eq!(*computer.layout.lock().unwrap(), Some(right.clone()));
    assert_eq!(within(viewer.layout("main")).await, Ok(right.clone()));
    let wrong = Layout { stride: 1, ..right };
    let refused = within(viewer.correct("main", wrong)).await;
    let why = "a row is longer than its stride".to_owned();
    assert_eq!(refused, Err(NotTaken::Refused(why)));
}

/// With everything open, a side that leaves lets the session finish.
async fn leaving(leave: impl FnOnce(&Viewer<crate::support::Line>, &crate::support::Shared)) {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    idle().await;
    leave(&viewer, &shared);
    shared.viewing.close();
    shared.showing.close();
    within(shared.viewing.finished()).await;
    within(shared.showing.finished()).await;
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
    assert_eq!(*viewer.presence().borrow(), Presence::Apart);
    assert!(!picture.latest().current);
    assert!(viewer.send(key(5, true)).is_err());
}

#[tokio::test(start_paused = true)]
async fn the_session_can_finish_once_the_viewer_leaves() {
    leaving(|viewer, _| viewer.leave()).await;
}

#[tokio::test(start_paused = true)]
async fn the_session_can_finish_once_the_computer_shown_leaves() {
    leaving(|_, shared| shared.sharing.leave("goodbye")).await;
}

#[tokio::test(start_paused = true)]
async fn stopping_cuts_short_what_is_being_done_and_says_when_nothing_is_held() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    *computer.typing.lock().unwrap() = Duration::from_secs(20);
    viewer.send(key(0xe1, true)).expect("sent");
    viewer.send(Input::Text("slow".to_owned())).expect("sent");
    idle().await;
    shared.sharing.stop("that's enough");
    let released = tokio::time::timeout(Duration::from_secs(1), shared.sharing.released());
    released.await.expect("at once");
    assert_eq!(computer.done(), [key(0xe1, true), key(0xe1, false)]);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(computer.done(), []);
}

#[tokio::test(start_paused = true)]
async fn an_input_that_fails_badly_ends_the_control_and_releases_what_is_held() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(0xe1, true)).expect("sent");
    let failed = viewer.send(Input::Text("crash".to_owned())).expect("sent");
    assert!(within(failed.arrived()).await.is_err());
    assert_eq!(computer.done(), [key(0xe1, true), key(0xe1, false)]);
    ready(&viewer).await;
    let pressed = viewer.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
}

#[tokio::test(start_paused = true)]
async fn a_mistake_does_not_end_the_control() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).expect("sent");
    let nowhere = Input::Move(Point {
        display: "x".repeat(257),
        x: 0,
        y: 0,
    });
    assert_eq!(viewer.send(nowhere).err(), Some(NotSent::NoSuchDisplay));
    // Not a key on any keyboard.
    viewer.send(key(1 << 40, true)).expect("sent");
    idle().await;
    assert_eq!(computer.done(), [key(4, true)]);
}

#[tokio::test(start_paused = true)]
async fn a_picture_that_cannot_be_asked_for_says_so() {
    let (viewer, _computer, _shared) = let_in().await;
    let mut picture = viewer.picture(&"x".repeat(257));
    let latest = until(&mut picture, |latest| latest.ended.is_some()).await;
    let why = latest.ended.expect("it says so");
    assert!(why.starts_with("it could not be asked"), "{why}");
}

#[tokio::test(start_paused = true)]
async fn a_waiting_layout_question_does_not_hold_the_session_open() {
    let (viewer, computer) = (Viewer::new(), Computer::new());
    let shared = session(&viewer, &computer).await;
    let (answer, ()) = tokio::join!(viewer.layout("main"), async {
        idle().await;
        viewer.leave();
    });
    assert_eq!(answer, Err(NotTaken::Apart));
    shared.viewing.close();
    shared.showing.close();
    within(shared.showing.finished()).await;
}

#[tokio::test(start_paused = true)]
async fn input_just_after_joining_is_in_the_new_session() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let next = session(&viewer, &computer).await;
    next.sharing.allow();
    ready(&viewer).await;
    idle().await;
    let pressed = viewer.send(key(4, true)).expect("sent");
    within(pressed.arrived()).await.expect("arrived");
}

/// The display is no longer read, though the viewer can't be told.
#[tokio::test(start_paused = true)]
async fn stopping_closes_the_display_with_no_connection() {
    let (viewer, computer, shared) = let_in().await;
    let mut picture = viewer.picture("main");
    until(&mut picture, |latest| latest.current).await;
    assert_eq!(computer.reading(), 1);
    shared.cut();
    computer.show("main", image(100, 70, 2));
    idle().await;
    shared.sharing.stop("that's enough");
    idle().await;
    assert_eq!(computer.reading(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_tap_is_a_key_pressed_and_let_go() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let tapped = viewer.send(Input::Tap { code: 0x2a }).expect("sent");
    within(tapped.arrived()).await.expect("arrived");
    assert_eq!(computer.done(), [key(0x2a, true), key(0x2a, false)]);
}

#[tokio::test(start_paused = true)]
async fn an_input_that_was_not_done_is_told_with_why_and_others_go_on() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    let text = |text: &str| viewer.send(Input::Text(text.to_owned())).expect("sent");
    let (one, not, other) = (text("one"), text("né"), text("other"));
    within(one.arrived()).await.expect("arrived");
    let why = Unarrived::NotDone("no key for é".to_owned());
    assert_eq!(within(not.arrived()).await, Err(why));
    within(other.arrived()).await.expect("arrived");
    let done = ["one", "other"].map(|text| Input::Text(text.to_owned()));
    assert_eq!(computer.done(), done);
    // More of them than wait to be told at once.
    let nots: Vec<_> = (0..200).map(|_| text("é")).collect();
    for not in nots {
        assert!(within(not.arrived()).await.is_err());
    }
    within(text("last").arrived()).await.expect("arrived");
}

#[tokio::test(start_paused = true)]
async fn a_display_too_many_says_so() {
    let (viewer, computer, _shared) = let_in().await;
    let names: Vec<_> = (0..17).map(|at| format!("display {at}")).collect();
    for name in &names {
        computer.show(name, image(10, 10, 1));
    }
    let mut pictures: Vec<_> = names.iter().map(|name| viewer.picture(name)).collect();
    let mut last = pictures.pop().expect("one");
    for picture in &mut pictures {
        until(picture, |latest| latest.current).await;
    }
    let ended = last.latest().ended.expect("it says so");
    assert!(ended.contains("16"), "{ended}");
    // One that is shown already can be shown again.
    let mut again = viewer.picture(&names[0]);
    until(&mut again, |latest| latest.current).await;
    // Once one is let go, there is room.
    pictures.pop();
    let mut last = viewer.picture(&names[16]);
    until(&mut last, |latest| latest.current).await;
}

#[tokio::test(start_paused = true)]
async fn the_session_can_finish_once_the_viewer_is_dropped() {
    let (viewer, _computer, shared) = let_in().await;
    ready(&viewer).await;
    drop(viewer);
    shared.viewing.close();
    shared.showing.close();
    within(shared.viewing.finished()).await;
}

#[tokio::test(start_paused = true)]
async fn the_session_can_finish_once_another_is_joined() {
    let (viewer, computer, shared) = let_in().await;
    ready(&viewer).await;
    let _next = session(&viewer, &computer).await;
    shared.viewing.close();
    shared.showing.close();
    within(shared.viewing.finished()).await;
}

#[tokio::test(start_paused = true)]
async fn the_session_can_finish_once_the_sharing_was_stopped() {
    let (viewer, _computer, shared) = let_in().await;
    ready(&viewer).await;
    shared.sharing.stop("enough");
    shared.sharing.leave("goodbye");
    idle().await;
    shared.viewing.close();
    shared.showing.close();
    within(shared.viewing.finished()).await;
}
