// SPDX-License-Identifier: BUSL-1.1
//! What the shown side needs of the computer it runs on.

use std::future::{Future, ready};

use tokio::sync::watch;

use crate::{Image, Input};

/// One of the computer's displays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// What it is known by, in at most 256 bytes. A display keeps its name when others come and go, and
    /// when the computer restarts, as far as the computer can tell.
    pub name: String,
    /// What a person knows it by, such as its model, in at most 256 bytes.
    pub label: String,
    /// Its size in pixels, or why it can't be shown.
    pub size: Result<(u64, u64), String>,
}

/// Why an input was not done, for a person to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDone {
    /// This one was not, and none of it was. Others can be.
    This(String),
    /// Nothing can be done here any more.
    All(String),
}

/// How a display's pixels lie in memory, where the computer has to work that out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub width: u64,
    pub height: u64,
    /// The bytes from the start of one row to the next.
    pub stride: u64,
    /// How each pixel's bytes are its colors, by the name Linux's DRM has for it, such as `xrgb8888`.
    pub format: String,
}

/// A computer's displays, keyboard and pointer.
pub trait System: Send + Sync + 'static {
    /// A display being read.
    type Capture: Capture;

    /// The displays there are now, and each change to them.
    fn displays(&self) -> watch::Receiver<Vec<Display>>;

    /// Starts reading a display. It can take as long as a person takes to allow it, and it is dropped if the
    /// viewer gives up. A display is opened again each time the connection comes back, so a system that asks
    /// a person asks once for the session.
    ///
    /// # Errors
    ///
    /// Why it can't, for a person to read.
    fn open(&self, display: &str) -> impl Future<Output = Result<Self::Capture, String>> + Send;

    /// Does `input` here. Text comes out as it is, whatever keys are held down, and a button is let go wherever it
    /// is said to be. What this returns is dropped when the viewer is stopped, which cuts the input short, such as
    /// long text part-way.
    ///
    /// # Errors
    ///
    /// Why it was not done. That is for this input alone where the computer has no way to do it, such as a
    /// key it does not have, a character its keyboard can't type, or a place that is not on a display. It is never
    /// for letting go of what was pressed: where that fails, nothing can be done here any more.
    fn act(&self, input: Input) -> impl Future<Output = Result<(), NotDone>> + Send;

    /// How a display is read, or none where the computer did not have to work that out.
    fn layout(&self, _display: &str) -> impl Future<Output = Option<Layout>> + Send {
        ready(None)
    }

    /// Reads a display as `layout` says from now on, the ones being read included. A layout that reads
    /// past the display's memory is refused.
    ///
    /// # Errors
    ///
    /// Why it can't, for a person to read.
    fn correct(
        &self,
        _display: &str,
        _layout: Layout,
    ) -> impl Future<Output = Result<(), String>> + Send {
        ready(Err("this display's layout is certain".to_owned()))
    }
}

/// A display being read, until it is dropped.
pub trait Capture: Send + 'static {
    /// What the display shows, read now. The first call answers as soon as it can. Each one after it waits
    /// until the display may have changed since the last answer, or for a moment where the system can't tell:
    /// one that answered at once would be called again at once. It can be dropped before it answers, and the
    /// next call must then still see what changed.
    ///
    /// # Errors
    ///
    /// Why the display can't be read any more, for a person to read.
    fn next(&mut self) -> impl Future<Output = Result<Image, String>> + Send;
}
