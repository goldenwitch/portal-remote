// SPDX-License-Identifier: BUSL-1.1
//! A Linux computer with no desktop, or with one that shares nothing: its displays are read from the
//! kernel, and its keys pressed by a keyboard and a pointer made for it. It needs root.
//!
//! No one way reads every display, so there are several, and each display is read by the first that can:
//!
//! - **KMS** (`kms.rs`) reads what a graphics driver is showing, whichever program drew it, with its layout.
//!   A computer that started by UEFI has a driver for this even where none knows its graphics card.
//! - **A framebuffer device** (`fbdev.rs`) is the text console's own memory. It is read only while the
//!   console is what is shown: a program that takes the display over draws elsewhere, and the device goes on
//!   giving the console that no one sees.

mod fbdev;
mod keys;
mod kms;
mod pixels;
mod uinput;

use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;

use crate::{Capture, Display, Image, Input, Layout, System};
use pixels::Raw;

/// How long after a display is found unchanged it is read again: the kernel doesn't say when it changes.
const AGAIN: Duration = Duration::from_millis(50);

/// How often the displays are looked for.
const LOOK: Duration = Duration::from_secs(1);

/// A way to read a display. It is asked for each picture afresh, since the program that draws the display,
/// and where, can change between them.
trait Reads: Send + Sync {
    /// The display as it is now.
    fn read(&self) -> Result<Raw, String>;
}

/// The displays, keyboard and pointer of this computer.
pub struct Linux {
    displays: Arc<watch::Sender<Vec<Display>>>,
    /// The layouts a person has corrected, by the display's name.
    corrected: Arc<Mutex<HashMap<String, Layout>>>,
    hands: tokio::sync::Mutex<uinput::Hands>,
}

impl Linux {
    /// This computer. It looks for its displays from now on, in a Tokio task.
    ///
    /// # Errors
    ///
    /// Why no keyboard can be made for it, as where the program isn't root's.
    pub fn new() -> Result<Self, String> {
        let displays = Arc::new(watch::Sender::new(find()));
        let looking = Arc::downgrade(&displays);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Ok(now) = tokio::task::spawn_blocking(find).await else {
                    return;
                };
                let Some(displays) = looking.upgrade() else {
                    return;
                };
                displays.send_if_modified(|before| {
                    let changed = *before != now;
                    *before = now;
                    changed
                });
            }
        });
        Ok(Self {
            displays,
            corrected: Arc::default(),
            hands: tokio::sync::Mutex::new(uinput::Hands::new()?),
        })
    }
}

/// The displays there are, each once.
fn find() -> Vec<Display> {
    let cards = kms::cards();
    let mut displays: Vec<_> = cards.iter().flat_map(kms::Card::displays).collect();
    // A framebuffer device of a card's is the same display again.
    displays.extend(
        fbdev::devices()
            .iter()
            .filter(|fb| !fb.is_of_a_card())
            .map(fbdev::Device::display),
    );
    if displays.is_empty() && has_graphics_card() {
        displays.push(Display {
            name: "graphics".to_owned(),
            label: "The graphics card".to_owned(),
            size: Err("no driver on this computer works with its graphics card".to_owned()),
        });
    }
    displays
}

/// Whether there is a graphics card that no driver has taken, among the devices on the PCI bus.
fn has_graphics_card() -> bool {
    let devices = fs::read_dir("/sys/bus/pci/devices")
        .into_iter()
        .flatten()
        .flatten();
    devices.map(|device| device.path()).any(|device| {
        // Class 3 is the display controllers.
        let class = fs::read_to_string(device.join("class")).unwrap_or_default();
        class.starts_with("0x03") && !device.join("drm").is_dir()
    })
}

/// The way to read `display`.
fn way(
    display: &str,
    corrected: &Arc<Mutex<HashMap<String, Layout>>>,
) -> Result<Box<dyn Reads>, String> {
    if let Some(screen) = kms::cards()
        .into_iter()
        .find_map(|card| card.screen(display))
    {
        return Ok(Box::new(Either {
            console: fbdev::devices()
                .into_iter()
                .find(|fb| fb.is_of(screen.card())),
            screen,
        }));
    }
    match fbdev::devices().into_iter().find(|fb| fb.name() == display) {
        Some(device) => Ok(Box::new(Corrected {
            device,
            corrected: corrected.clone(),
        })),
        None => Err(format!("there is no display {display}")),
    }
}

/// A card's display, or its console where the card's own memory can't be read.
struct Either {
    screen: kms::Screen,
    console: Option<fbdev::Device>,
}

impl Reads for Either {
    fn read(&self) -> Result<Raw, String> {
        self.screen.read().or_else(|why| match &self.console {
            Some(console) if self.screen.is_alone() => console.read(None).map_err(|_| why),
            _ => Err(why),
        })
    }
}

/// A framebuffer device, read as it says, or as a person has corrected it.
struct Corrected {
    device: fbdev::Device,
    corrected: Arc<Mutex<HashMap<String, Layout>>>,
}

impl Reads for Corrected {
    fn read(&self) -> Result<Raw, String> {
        let layout = self
            .corrected
            .lock()
            .expect("unpoisoned")
            .get(self.device.name())
            .cloned();
        self.device.read(layout.as_ref())
    }
}

/// Runs what waits for the kernel away from the session's tasks.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| "the display could not be read".to_owned())?
}

impl System for Linux {
    type Capture = Reading;

    fn displays(&self) -> watch::Receiver<Vec<Display>> {
        self.displays.subscribe()
    }

    async fn open(&self, display: &str) -> Result<Reading, String> {
        let (display, corrected) = (display.to_owned(), self.corrected.clone());
        Ok(Reading {
            way: blocking(move || way(&display, &corrected)).await?.into(),
            last: None,
        })
    }

    async fn act(&self, input: Input) -> Result<(), String> {
        let displays = self.displays.borrow().clone();
        self.hands.lock().await.act(input, &displays).await
    }

    async fn layout(&self, display: &str) -> Option<Layout> {
        if let Some(layout) = self.corrected.lock().expect("unpoisoned").get(display) {
            return Some(layout.clone());
        }
        let devices = fbdev::devices();
        let device = devices
            .iter()
            .find(|fb| !fb.is_of_a_card() && fb.name() == display)?;
        device.layout()
    }

    async fn correct(&self, display: &str, layout: Layout) -> Result<(), String> {
        let devices = fbdev::devices();
        let device = devices
            .iter()
            .find(|fb| !fb.is_of_a_card() && fb.name() == display)
            .ok_or("this display's layout is certain")?;
        device.fits(&layout)?;
        self.corrected
            .lock()
            .expect("unpoisoned")
            .insert(display.to_owned(), layout);
        Ok(())
    }
}

/// A display being read.
pub struct Reading {
    way: Arc<dyn Reads>,
    /// What it last gave, as it was read.
    last: Option<Arc<Raw>>,
}

impl Capture for Reading {
    async fn next(&mut self) -> Result<Image, String> {
        let mut again = self.last.is_some();
        loop {
            if again {
                tokio::time::sleep(AGAIN).await;
            }
            again = true;
            let (way, last) = (self.way.clone(), self.last.clone());
            let read = blocking(move || {
                let now = way.read()?;
                if last.is_some_and(|last| *last == now) {
                    return Ok(None);
                }
                let image = now.image()?;
                Ok(Some((Arc::new(now), image)))
            });
            if let Some((now, image)) = read.await? {
                self.last = Some(now);
                return Ok(image);
            }
        }
    }
}
