// SPDX-License-Identifier: BUSL-1.1
//! What happens where the connection or the computer is slow, or an input is cut short.

use std::sync::atomic::Ordering;
use std::time::Duration;

use contracts_behaviors::testing::{idle, within};
use portal_remote::{Button, Input, NotSent, Point};
use tokio::time::Instant;

use crate::support::{LATENCY, key, let_in};

fn at(x: u64) -> Point {
    Point {
        display: "main".to_owned(),
        x,
        y: 1,
    }
}
fn left(x: u64, down: bool) -> Input {
    Input::Button {
        at: at(x),
        button: Button::Left,
        down,
    }
}
fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[tokio::test(start_paused = true)]
async fn first_press_cut_short_is_let_go() {
    let (viewer, computer, shared) = let_in().await;
    *computer.clicking.lock().unwrap() = ms(60_000);
    let hands = within(viewer.hands()).await.unwrap();
    hands.send(left(1, true)).unwrap();
    idle().await;
    shared.sharing.stop("enough");
    within(shared.sharing.released()).await;
    assert_eq!(computer.done(), [left(1, true), left(1, false)]);
}

#[tokio::test(start_paused = true)]
async fn press_cut_short_is_let_go_where_it_was() {
    let (viewer, computer, shared) = let_in().await;
    *computer.clicking.lock().unwrap() = ms(60_000);
    let hands = within(viewer.hands()).await.unwrap();
    hands.send(Input::Move(at(90))).unwrap();
    idle().await;
    hands.send(left(1, true)).unwrap();
    idle().await;
    computer.done();
    shared.shown_notices();
    idle().await;
    assert_eq!(computer.done().last(), Some(&left(1, false)));
}

#[tokio::test(start_paused = true)]
async fn a_release_not_done_can_be_done_again() {
    let (viewer, computer, _shared) = let_in().await;
    let hands = within(viewer.hands()).await.unwrap();
    hands.send(key(4, true)).unwrap();
    computer.sticky.store(true, Ordering::SeqCst);
    let first = within(hands.send(key(4, false)).unwrap().arrived()).await;
    assert!(first.is_err());
    let again = within(hands.send(key(4, false)).unwrap().arrived()).await;
    let done = computer.done();
    assert!(
        again.is_err() || done.last() == Some(&key(4, false)),
        "told {again:?}, done {done:?}"
    );
}

async fn idle_ish() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}

/// `users` do `what` every `every` for a minute, with `latency` each way. When one is refused, and the longest an
/// input took.
async fn slow(
    users: usize,
    latency: u64,
    every: u64,
    what: impl Fn(usize, u64) -> Vec<Input>,
) -> (Option<Duration>, Duration) {
    LATENCY.set(ms(latency));
    let (viewer, _computer, _shared) = let_in().await;
    let mut hands = Vec::new();
    for _ in 0..users {
        hands.push(viewer.hands().await.unwrap());
    }
    let start = Instant::now();
    let worst = std::sync::Arc::new(std::sync::Mutex::new(Duration::ZERO));
    for tick in 0..60_000 / every {
        for (user, hands) in hands.iter().enumerate() {
            for input in what(user, tick) {
                match hands.send(input) {
                    Ok(arrival) => {
                        let (worst, sent) = (worst.clone(), Instant::now());
                        tokio::spawn(async move {
                            if arrival.arrived().await.is_ok() {
                                let mut worst = worst.lock().unwrap();
                                *worst = sent.elapsed().max(*worst);
                            }
                        });
                    }
                    Err(NotSent::Behind) => return (Some(start.elapsed()), *worst.lock().unwrap()),
                    Err(other) => panic!("{other:?}"),
                }
            }
        }
        tokio::time::sleep(ms(every)).await;
    }
    (None, *worst.lock().unwrap())
}

async fn typing_and_moving(latency: u64) {
    // A move 125 times a second and 10 keys a second.
    let it = slow(1, latency, 8, |_, tick| {
        let mut all = vec![Input::Move(at(tick % 90))];
        if tick % 12 == 0 {
            all.push(Input::Tap { code: 4 });
        }
        all
    })
    .await;
    assert_eq!(it.0, None, "{it:?}");
}
#[tokio::test(start_paused = true)]
async fn slow_one_person_types_and_moves_50() {
    typing_and_moving(50).await
}
#[tokio::test(start_paused = true)]
async fn slow_one_person_types_and_moves_300() {
    typing_and_moving(300).await
}

async fn two_move(latency: u64) {
    let it = slow(2, latency, 16, |user, tick| {
        vec![Input::Move(at((tick + user as u64) % 90))]
    })
    .await;
    assert!(it.0.is_none() && it.1 < ms(latency * 6), "{it:?}");
}
#[tokio::test(start_paused = true)]
async fn slow_two_people_move_100() {
    two_move(100).await
}
#[tokio::test(start_paused = true)]
async fn slow_two_people_move_300() {
    two_move(300).await
}
#[tokio::test(start_paused = true)]
async fn slow_two_people_move_500() {
    two_move(500).await
}

#[tokio::test(start_paused = true)]
async fn slow_one_person_scrolls() {
    let it = slow(1, 300, 8, |_, _| {
        vec![Input::Scroll {
            at: at(1),
            across: 0,
            along: 10,
        }]
    })
    .await;
    assert!(it.0.is_none(), "{it:?}");
}

/// A script that has left keeps the next user waiting for all it had queued.
#[tokio::test(start_paused = true)]
async fn what_a_user_who_left_had_waiting_does_not_keep_others_out() {
    let (viewer, computer, _shared) = let_in().await;
    *computer.typing.lock().unwrap() = Duration::from_secs(60);
    let script = within(viewer.hands()).await.unwrap();
    while script.send(Input::Text("a".repeat(1000))).is_ok() {}
    drop(script);
    let start = Instant::now();
    let person = viewer.hands().await;
    assert!(person.is_ok());
    assert!(
        start.elapsed() < Duration::from_secs(120),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn a_scripts_backlog_does_not_refuse_a_person() {
    let (viewer, _computer, _shared) = let_in().await;
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    // Nothing is slow: the script sends all it can at once.
    while script.send(Input::Tap { code: 5 }).is_ok() {}
    let got = [
        key(0xe0, true),
        key(4, true),
        Input::Move(at(1)),
        left(1, true),
    ]
    .map(|input| person.send(input).err());
    assert_eq!(got, [None, None, None, None]);
}

#[tokio::test(start_paused = true)]
async fn a_scripts_text_does_not_refuse_a_person() {
    let (viewer, computer, _shared) = let_in().await;
    *computer.typing.lock().unwrap() = ms(10_000);
    let person = within(viewer.hands()).await.unwrap();
    let script = within(viewer.hands()).await.unwrap();
    let text = Input::Text("a".repeat(65536));
    let mut sent = 0;
    while script.send(text.clone()).is_ok() {
        sent += 1;
        idle_ish().await;
    }
    assert_eq!(person.send(key(4, true)).err(), None, "after {sent} texts");
}

/// Users at random; what each is told must match what was done, and nothing is down at the end.
#[tokio::test(start_paused = true)]
async fn fuzz() {
    use portal_remote::Unarrived;
    use std::collections::BTreeSet;
    for seed in 1..30u64 {
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut pick = |n: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % n
        };
        LATENCY.set(ms(pick(3) * 40));
        let (viewer, computer, shared) = let_in().await;
        let mut hands = Vec::new();
        for _ in 0..3 {
            hands.push(viewer.hands().await.unwrap());
        }
        let mut told = Vec::new();
        for id in 0..150u64 {
            let user = pick(3) as usize;
            let off = if pick(4) == 0 { 5000 } else { 0 };
            let x = off + id;
            let input = match pick(9) {
                0..=2 => left(x, pick(2) == 0),
                3 => Input::Move(at(x)),
                4 => Input::Scroll {
                    at: at(x),
                    across: 0,
                    along: 1,
                },
                5 => Input::Text(format!("{id}{}", if pick(3) == 0 { "é" } else { "" })),
                6 => key(0xe0 + pick(2), pick(2) == 0),
                7 => key(4 + pick(2), pick(2) == 0),
                _ => Input::Tap { code: 4 },
            };
            if let Ok(arrival) = hands[user].send(input.clone()) {
                told.push((input, arrival));
            }
            if pick(40) == 0 {
                hands[user] = viewer.hands().await.unwrap();
            }
            if pick(3) == 0 {
                tokio::time::sleep(ms(pick(60))).await;
            }
        }
        let cut = pick(2) == 0;
        if cut {
            shared.viewer_notices();
            shared.shown_notices();
            shared.mend();
        }
        drop(hands);
        tokio::time::sleep(ms(20_000)).await;
        let done = computer.done();
        for (input, arrival) in told {
            let result = within(arrival.arrived()).await;
            let unique = matches!(input, Input::Text(_) | Input::Scroll { .. });
            if unique && !matches!(result, Err(Unarrived::Stopped(_))) {
                assert_eq!(
                    result.is_ok(),
                    done.contains(&input),
                    "{seed}: {input:?} {result:?}"
                );
            }
            if !cut {
                assert!(
                    !matches!(result, Err(Unarrived::Stopped(_))),
                    "{seed} {input:?}"
                );
            }
        }
        let mut down = BTreeSet::new();
        for input in &done {
            match input {
                Input::Key { code, down: true } => {
                    assert!(down.insert(*code), "{seed} twice {code}")
                }
                Input::Key { code, down: false } => drop(down.remove(code)),
                Input::Button { down: true, .. } => assert!(down.insert(1000), "{seed} twice"),
                Input::Button { down: false, .. } => drop(down.remove(&1000)),
                _ => {}
            }
        }
        assert!(down.is_empty(), "{seed}: left down {down:?}");
    }
}

/// One who comes while the last of what a user who left sent is being done joins at once, and is then not alone in
/// being counted: what is held is let go of in its turn.
#[tokio::test(start_paused = true)]
async fn hands_can_be_had_while_what_another_left_is_done() {
    let (viewer, computer, _shared) = let_in().await;
    *computer.typing.lock().unwrap() = Duration::from_secs(60);
    let script = within(viewer.hands()).await.unwrap();
    script.send(key(0xe1, true)).unwrap();
    script.send(Input::Text("one".to_owned())).unwrap();
    drop(script);
    idle().await;
    let start = Instant::now();
    let person = viewer.hands().await.unwrap();
    assert_eq!(start.elapsed(), Duration::ZERO);
    let pressed = person.send(key(4, true)).unwrap();
    pressed.arrived().await.unwrap();
    let text = Input::Text("one".to_owned());
    let did = [key(0xe1, true), text, key(0xe1, false), key(4, true)];
    assert_eq!(computer.done(), did);
}
