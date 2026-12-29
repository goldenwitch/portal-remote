// SPDX-License-Identifier: BUSL-1.1
//! What Portal says of the connection that carries a session.

use portal::{Event, Observed, PortalState, PortalStatus};
use tokio::sync::watch;

/// Whether anything carries a session now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// The computers are connected.
    Up,
    /// Portal has noticed that they are not, and is looking for the other.
    Lost,
    /// The session has ended.
    Over,
}

/// A session's connection: whether it is up, and how many times it has been lost.
///
/// Portal decides when a connection is lost, by the community's `idle_timeout_seconds`. Portal Remote
/// keeps no time of its own.
#[derive(Clone, Debug)]
pub struct Connection(watch::Receiver<(Link, u64)>);

impl Connection {
    /// The connection of a portal, from the state the application keeps before it hands the portal on.
    /// It follows it in a Tokio task, until the session ends.
    #[must_use]
    pub fn of(mut state: Observed<PortalState>) -> Self {
        let (set, connection) = Self::new();
        tokio::spawn(async move {
            let mut before = None;
            loop {
                // A connection can be lost and found again between two looks, so the count is of what the
                // journal holds. Its links are counted to know when to look.
                let look = |now: &PortalState| Some((now.status, now.progress.lost));
                let now = match state.until(|now| look(now) != before).await {
                    Ok(now) => now,
                    Err(_) => break,
                };
                before = look(&now);
                let lost = Event::StatusChanged(PortalStatus::Rejoining);
                let losses = state
                    .journal()
                    .iter()
                    .filter(|event| **event == lost)
                    .count() as u64;
                let link = match now.status {
                    PortalStatus::Unpaired | PortalStatus::Linked => Link::Up,
                    PortalStatus::Rejoining => Link::Lost,
                    _ => Link::Over,
                };
                set.send_replace((link, losses));
                if link == Link::Over || set.is_closed() {
                    break;
                }
            }
            set.send_modify(|now| now.0 = Link::Over);
        });
        connection
    }

    /// A connection that is up, and what says otherwise, for a session that is not over a portal: whether
    /// it is up, and how many times it has been lost, which rises by one each time.
    #[must_use]
    pub fn new() -> (watch::Sender<(Link, u64)>, Self) {
        let (set, now) = watch::channel((Link::Up, 0));
        (set, Self(now))
    }

    /// Whether it is up now.
    #[must_use]
    pub fn link(&self) -> Link {
        self.0.borrow().0
    }

    /// How many times it has been lost.
    pub(crate) fn losses(&self) -> u64 {
        self.0.borrow().1
    }

    /// Whether it has been up since it had been lost `losses` times.
    pub(crate) fn unbroken_since(&self, losses: u64) -> bool {
        *self.0.borrow() == (Link::Up, losses)
    }

    /// Once it is up, with how many times it has been lost, or none once the session is over.
    pub(crate) async fn up(&self) -> Option<u64> {
        let mut now = self.0.clone();
        let up = now.wait_for(|now| now.0 != Link::Lost).await;
        up.ok().filter(|now| now.0 == Link::Up).map(|now| now.1)
    }

    /// Once it has been lost since it had been `losses` times, or the session is over.
    pub(crate) async fn broken_since(&self, losses: u64) {
        let mut now = self.0.clone();
        let _ = now.wait_for(|now| *now != (Link::Up, losses)).await;
    }

    /// Whether it is up, once that changes from `before`.
    pub(crate) async fn changed_from(&self, before: Link) -> Link {
        let mut now = self.0.clone();
        now.wait_for(|now| now.0 != before)
            .await
            .map_or(Link::Over, |now| now.0)
    }
}
