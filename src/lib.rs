// SPDX-License-Identifier: BUSL-1.1
//! See another computer's screen, and use it from the device in front of you. `design/README.md` says
//! what people do with it, and `design/inside-an-application.md` how an application puts it to work.
//!
//! The computer whose screen it is runs [`shown`], over a [`System`] that reads its displays and
//! does what the viewer asks. The other runs a [`Viewer`].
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

use std::sync::LazyLock;

mod connection;
mod image;
mod input;
#[cfg(target_os = "linux")]
pub mod linux;
mod shown;
mod system;
mod viewer;

pub use connection::{Connection, Link};
pub use image::Image;
use input::Held;
pub use input::{Button, Input, Point};
pub use shown::{Sharing, ShownBindings, shown};
pub use system::{Capture, Display, NoPicture, NotDone, System};
pub use viewer::{
    Arrival, Displays, Ended, Latest, NotSent, NotTaken, Picture, Presence, Unarrived, Viewer,
    ViewerBindings, ViewerInput, ViewerKinds,
};

contracts_behaviors::include_contract!(remote);

/// How many threads to share out work between that keeps a processor busy.
fn processors() -> usize {
    static PROCESSORS: LazyLock<usize> =
        LazyLock::new(|| std::thread::available_parallelism().map_or(1, usize::from));
    *PROCESSORS
}

/// `text` as far as `most` bytes, cut at a character.
fn cut(text: &str, most: usize) -> String {
    text[..text.floor_char_boundary(most)].to_owned()
}

/// A reason, as `remote.contract` carries it.
fn reason(text: &str) -> String {
    cut(text, 1024)
}

/// Text from the other computer, for an application to show: without what would change a terminal, or the order that
/// the text around it is read in.
fn plain(text: &str) -> String {
    let changes = |c: char| {
        c.is_control()
            || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    text.replace(changes, "\u{fffd}")
}
