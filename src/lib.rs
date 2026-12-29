// SPDX-License-Identifier: BUSL-1.1
//! See another computer's screen, and use it from the device in front of you. `design/README.md` says
//! what people do with it, and `design/inside-an-application.md` how an application puts it to work.
//!
//! The computer whose screen it is runs [`shown`], over a [`System`] that reads its displays and
//! does what the viewer's users do. The other runs a [`Viewer`].
//!
//! ```
//! # async fn example<S: contracts_behaviors::Session>(viewer: portal_remote::Viewer<S>) {
//! let mut picture = viewer.picture("main");
//! while picture.changed().await {
//!     let latest = picture.latest();
//!     // Draw `latest.image`, and mark it out of date unless `latest.current`.
//! }
//! # }
//! ```

mod image;
mod input;
mod shown;
mod system;
mod viewer;

use std::time::Duration;

pub use image::Image;
pub use input::{Button, Held, Input, Point};
pub use shown::{Sharing, shown};
pub use system::{Capture, Display, Layout, System};
pub use viewer::{
    Arrival, Displays, Hands, Latest, NotSent, NotTaken, Picture, Presence, Unarrived, Viewer,
    ViewerBindings, ViewerInput, ViewerKinds, ViewerOutages,
};

contracts_behaviors::include_contract!(remote);

/// How long after each answer the viewer says again that it is here.
pub const HERE_EVERY: Duration = Duration::from_millis(500);

/// How long a side hears nothing before it takes the other to be out of reach.
pub const QUIET_AFTER: Duration = Duration::from_secs(2);

/// `text` as far as `most` bytes, cut at a character.
fn cut(text: &str, most: usize) -> String {
    text[..text.floor_char_boundary(most)].to_owned()
}

/// A reason, as `remote.contract` carries it.
fn reason(text: &str) -> String {
    cut(text, 1024)
}
