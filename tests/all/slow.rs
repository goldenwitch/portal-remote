// SPDX-License-Identifier: BUSL-1.1
//! What happens where the connection or the computer is slow, or an input is cut short.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use contracts_behaviors::testing::{idle, within};
use portal_remote::{Button, Input, Point, Unarrived};
use tokio::time::Instant;

use crate::support::{LATENCY, OFF, key, let_in, ready};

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
    ready(&viewer).await;
    viewer.send(left(1, true)).unwrap();
    idle().await;
    shared.sharing.stop("enough");
    within(shared.sharing.released()).await;
    assert_eq!(computer.done(), [left(1, true), left(1, false)]);
}

#[tokio::test(start_paused = true)]
async fn press_cut_short_is_let_go_where_it_was() {
    let (viewer, computer, shared) = let_in().await;
    *computer.clicking.lock().unwrap() = ms(60_000);
    ready(&viewer).await;
    viewer.send(Input::Move(at(90))).unwrap();
    idle().await;
    viewer.send(left(1, true)).unwrap();
    idle().await;
    computer.done();
    shared.shown_notices();
    idle().await;
    assert_eq!(computer.done().last(), Some(&left(1, false)));
}

#[tokio::test(start_paused = true)]
async fn a_release_not_done_can_be_done_again() {
    let (viewer, computer, _shared) = let_in().await;
    ready(&viewer).await;
    viewer.send(key(4, true)).unwrap();
    computer.sticky.store(true, Ordering::SeqCst);
    let first = within(viewer.send(key(4, false)).unwrap().arrived()).await;
    assert!(first.is_err());
    let again = viewer.send(key(4, false)).unwrap();
    within(again.arrived()).await.unwrap();
    assert_eq!(computer.done(), [key(4, true), key(4, false)]);
}

/// Does `what` every 8 milliseconds for a minute, with `latency` each way. None is refused, and each has arrived a few
/// round trips later.
async fn keeps_up(latency: u64, what: impl Fn(u64) -> Vec<Input>) {
    LATENCY.set(ms(latency));
    let (viewer, _computer, _shared) = let_in().await;
    ready(&viewer).await;
    let mut arrivals = Vec::new();
    for tick in 0..60_000 / 8 {
        for input in what(tick) {
            let arrival = viewer.send(input).expect("not refused");
            let sent = Instant::now();
            arrivals.push(tokio::spawn(async move {
                arrival.arrived().await.expect("arrived");
                sent.elapsed()
            }));
        }
        tokio::time::sleep(ms(8)).await;
    }
    for arrival in arrivals {
        let took = arrival.await.unwrap();
        assert!(took < ms(latency * 6), "{took:?}");
    }
}

/// Moves 125 times a second, and 10 keys a second.
fn typing_and_moving(tick: u64) -> Vec<Input> {
    let mut all = vec![Input::Move(at(tick % 90))];
    if tick.is_multiple_of(12) {
        all.push(Input::Tap { code: 4 });
    }
    all
}

#[tokio::test(start_paused = true)]
async fn typing_and_moving_keep_up_over_50_ms() {
    keeps_up(50, typing_and_moving).await;
}
#[tokio::test(start_paused = true)]
async fn typing_and_moving_keep_up_over_300_ms() {
    keeps_up(300, typing_and_moving).await;
}

#[tokio::test(start_paused = true)]
async fn scrolling_keeps_up_over_300_ms() {
    let scroll = |_| Input::Scroll {
        at: at(1),
        across: 0,
        along: 10,
    };
    keeps_up(300, |tick| vec![scroll(tick)]).await;
}

/// Inputs at random: what is told of each must match what was done, and nothing is down at the end.
#[tokio::test(start_paused = true)]
async fn what_is_told_of_inputs_at_random_is_what_was_done() {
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
        ready(&viewer).await;
        let mut told = Vec::new();
        for id in 0..150u64 {
            let off = if pick(4) == 0 { OFF } else { 0 };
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
            if let Ok(arrival) = viewer.send(input.clone()) {
                told.push((input, arrival));
            }
            if pick(40) == 0 {
                viewer.release();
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
        viewer.release();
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
            let (held, is_down) = match input {
                Input::Key { code, down } => (*code, *down),
                Input::Button { down, .. } => (1000, *down),
                _ => continue,
            };
            if is_down {
                down.insert(held);
            } else {
                down.remove(&held);
            }
        }
        assert!(down.is_empty(), "{seed}: left down {down:?}");
    }
}
