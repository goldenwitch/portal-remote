// SPDX-License-Identifier: BUSL-1.1
//! What a graphics driver is showing, by the kernel's mode setting: each connector's display, and the memory
//! it shows, whichever program drew it.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::DirEntryExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use drm::Device as _;
use drm::buffer::DrmModifier;
use drm::control::{Device as _, GetPlanarFramebufferError, connector, crtc, framebuffer};
use memmap2::MmapOptions;

use super::pixels::{Format, Raw};
use crate::Display;

const CLASS: &str = "/sys/class/drm";

/// The drivers that keep every picture in plain rows, and so say nothing of how it is laid out. Another driver
/// that says nothing may keep it in some way of its own, as those of older AMD and NVIDIA cards do.
const PLAIN: [&str; 14] = [
    "ast",
    "bochs-drm",
    "cirrus",
    "cirrus-qemu",
    "efidrm",
    "gud",
    "hyperv_drm",
    "mgag200",
    "qxl",
    "simpledrm",
    "udl",
    "vboxvideo",
    "vesadrm",
    "virtio_gpu",
];

/// A graphics card, by its device.
pub struct Card {
    /// Such as `card0`.
    name: String,
    /// The number of its file, which is another card's once this one has gone.
    number: u64,
    file: File,
    /// Whether its driver is one of [`PLAIN`].
    plain: bool,
    /// The hardware it is, in `/sys`.
    pub hardware: Option<PathBuf>,
}

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}
impl drm::Device for Card {}
impl drm::control::Device for Card {}

/// The graphics cards, each opened once and kept. The first program to open a card owns what it shows until it
/// lets go, so a card opened again and again would now and then be in the way of a desktop that is starting.
#[derive(Default)]
pub struct Cards(Mutex<HashMap<(String, u64), Kept>>);

struct Kept {
    /// None from when it is let go of until it is opened again.
    card: Option<Arc<Card>>,
    /// Whether it has shown anything since it was found or last let go of.
    shown: bool,
    /// Set from when it is let go of, having gone dark, until it shows something: whether it had shown anything
    /// before.
    let_go: Option<bool>,
}

impl Cards {
    /// Every card there is now.
    pub fn all(&self) -> Vec<Arc<Card>> {
        let entries = fs::read_dir("/dev/dri").into_iter().flatten().flatten();
        // A card that has gone can leave its name to another, whose file is a new one.
        let mut now: Vec<_> = entries
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.starts_with("card").then_some((name, entry.ino()))
            })
            .collect();
        now.sort();
        let mut kept = self.0.lock().expect("nothing panics holding it");
        kept.retain(|card, _| now.contains(card));
        let mut cards = Vec::new();
        for at in now {
            let kept = kept.entry(at.clone()).or_insert(Kept {
                card: None,
                shown: false,
                let_go: None,
            });
            if kept.card.is_none() {
                kept.card = Card::open(&at.0, at.1).map(Arc::new);
            }
            cards.extend(kept.card.clone());
        }
        cards
    }

    /// Notes whether a card shows anything on the displays plugged in to it. One that has gone dark is let go
    /// of, once: the kernel puts the console back on a card when the last program closes it, as when a desktop
    /// has failed, and this program would keep it from doing so. True once it is back.
    pub fn is_back(&self, card: &Card, shows: bool) -> bool {
        let mut kept = self.0.lock().expect("nothing panics holding it");
        let Some(kept) = kept.get_mut(&(card.name.clone(), card.number)) else {
            return false;
        };
        if shows {
            kept.shown = true;
            return kept.let_go.take().is_some_and(|had_shown| had_shown);
        }
        if kept.let_go.is_none() {
            kept.card = None;
            kept.let_go = Some(std::mem::take(&mut kept.shown));
        }
        false
    }
}

/// A display that is plugged in, and what drives it, if anything does.
struct Connected {
    name: String,
    crtc: Option<crtc::Info>,
}

/// A card's display, and how to aim at it.
pub struct Found {
    pub display: Display,
    pub place: Option<Place>,
}

/// Where a display is in the picture it shows a part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The picture, and how large it is.
    pub picture: (u64, u32),
    pub whole: (u32, u32),
    /// Where in it the display starts.
    pub at: (u32, u32),
}

impl Card {
    fn open(name: &str, number: u64) -> Option<Self> {
        let path = Path::new("/dev/dri").join(name);
        let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
        let mut card = Self {
            name: name.to_owned(),
            number,
            file,
            plain: false,
            hardware: super::fbdev::hardware(&Path::new(CLASS).join(name)),
        };
        let _ = card.release_master_lock();
        card.plain = card.get_driver().is_ok_and(|driver| {
            let name = driver.name().to_string_lossy();
            PLAIN.iter().any(|plain| *plain == name)
        });
        Some(card)
    }

    fn connected(&self) -> Vec<Connected> {
        let Ok(resources) = self.resource_handles() else {
            return Vec::new();
        };
        let connectors = resources.connectors().iter();
        connectors
            .filter_map(|handle| self.get_connector(*handle, false).ok())
            .filter(|connector| connector.state() == connector::State::Connected)
            .map(|connector| Connected {
                name: name_of(&connector),
                crtc: connector
                    .current_encoder()
                    .and_then(|encoder| self.get_encoder(encoder).ok()?.crtc())
                    .and_then(|crtc| self.get_crtc(crtc).ok()),
            })
            .collect()
    }

    /// The displays plugged in to it.
    pub fn displays(&self) -> Vec<Found> {
        let displays = self.connected().into_iter();
        displays
            .map(|Connected { name, crtc }| {
                let shown = crtc.and_then(|crtc| Some((crtc.mode()?, crtc, crtc.framebuffer()?)));
                Found {
                    place: shown.and_then(|(_, crtc, picture)| {
                        Some(Place {
                            picture: (self.number, picture.into()),
                            whole: self.size_of(picture)?,
                            at: crtc.position(),
                        })
                    }),
                    display: Display {
                        label: self.model(&name).unwrap_or_else(|| name.clone()),
                        size: shown
                            .map(|(mode, ..)| (mode.size().0.into(), mode.size().1.into()))
                            .ok_or_else(|| {
                                "it is plugged in, and the computer shows nothing on it".to_owned()
                            }),
                        name,
                    },
                }
            })
            .collect()
    }

    /// How large a picture it shows is.
    fn size_of(&self, picture: framebuffer::Handle) -> Option<(u32, u32)> {
        let shown = self.get_framebuffer(picture).ok()?;
        if let Some(buffer) = shown.buffer() {
            let _ = self.close_buffer(buffer);
        }
        Some(shown.size())
    }

    /// The model of the display on a connector, as the display says.
    fn model(&self, connector: &str) -> Option<String> {
        let class = Path::new(CLASS).join(format!("{}-{connector}", self.name));
        model(&fs::read(class.join("edid")).ok()?)
    }

    /// Whether a display with this name is plugged in to it.
    pub fn has(&self, display: &str) -> bool {
        self.connected().iter().any(|it| it.name == display)
    }

    /// What the display with this name shows.
    pub fn read(&self, display: &str) -> Result<Raw, NotRead> {
        let mut connected = self.connected();
        let alone = connected.len() == 1;
        let found = connected.iter().position(|it| it.name == display);
        let crtc = connected.swap_remove(found.ok_or(NotRead::Unplugged)?).crtc;
        let crtc = crtc.ok_or(NotRead::Nothing)?;
        let shown = crtc.framebuffer().ok_or(NotRead::Nothing)?;
        let (width, height) = crtc.mode().ok_or(NotRead::Nothing)?.size();
        // Where the display is in the memory, which can hold several side by side.
        let (left, top) = crtc.position();
        let shown = match self.get_planar_framebuffer(shown) {
            Ok(shown) => shown,
            // It was replaced by another since it was named.
            Err(GetPlanarFramebufferError::Io(error))
                if error.raw_os_error() == Some(libc::ENOENT) =>
            {
                return Err(NotRead::Nothing);
            }
            Err(error) => return Err(NotRead::unreadable(alone, error)),
        };
        let memory = shown.buffers()[0].map(|buffer| {
            let memory = self.buffer_to_prime_fd(buffer, 0);
            let _ = self.close_buffer(buffer);
            memory
        });
        let copied = memory
            .ok_or_else(|| "the program isn't root's".to_owned())
            .and_then(|memory| memory.map_err(|error| error.to_string()))
            .and_then(|memory| self.copy(&shown, &memory, (left, top), (width, height)));
        copied.map_err(|why| NotRead::unreadable(alone, why))
    }

    /// Copies the part of a picture that a display shows.
    fn copy(
        &self,
        shown: &framebuffer::PlanarInfo,
        memory: &OwnedFd,
        (left, top): (u32, u32),
        (width, height): (u16, u16),
    ) -> Result<Raw, String> {
        let letters = (shown.pixel_format() as u32).to_le_bytes();
        let format = Format::of_letters(letters)
            .ok_or_else(|| format!("its format is {}", shown.pixel_format()))?;
        match shown.modifier() {
            Some(DrmModifier::Linear) => {}
            None | Some(DrmModifier::Invalid) if self.plain => {}
            None | Some(DrmModifier::Invalid) => {
                return Err("the graphics driver doesn't say how it is laid out".to_owned());
            }
            Some(other) => return Err(format!("it is laid out as {other:?}")),
        }
        let (width, height) = (usize::from(width), usize::from(height));
        let (left, top) = (left as usize, top as usize);
        let whole = shown.size();
        if left + width > whole.0 as usize || top + height > whole.1 as usize {
            return Err("the display shows more than there is in its memory".to_owned());
        }
        let stride = shown.pitches()[0] as usize;
        let first = shown.offsets()[0] as usize + top * stride + left * format.bytes();
        let length = Raw::length(width, height, stride, format)
            .ok_or("its rows are longer than its stride")?;
        Ok(Raw {
            width,
            height,
            stride,
            format,
            bytes: copy(memory, first, length).map_err(|error| error.to_string())?,
        })
    }
}

/// Why a display wasn't read.
#[derive(Debug, PartialEq, Eq)]
pub enum NotRead {
    /// It is not plugged in any more.
    Unplugged,
    /// Nothing is shown on it, as for a moment while a desktop starts.
    Nothing,
    /// What it shows can't be read, and whether it is its card's only display.
    Unreadable { why: String, alone: bool },
}

impl NotRead {
    fn unreadable(alone: bool, why: impl std::fmt::Display) -> Self {
        let why = format!("what the display shows can't be read: {why}");
        Self::Unreadable { why, alone }
    }
}

/// The connector's name, such as `HDMI-A-1`, which it keeps for as long as the graphics card is there.
fn name_of(connector: &connector::Info) -> String {
    format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    )
}

/// The model in what a display says of itself, its EDID.
fn model(edid: &[u8]) -> Option<String> {
    // Four descriptions of 18 bytes. One that starts with these is the model's name.
    let (descriptions, _) = edid.get(54..126)?.as_chunks::<18>();
    let name = descriptions
        .iter()
        .find(|text| text.starts_with(&[0, 0, 0, 0xfc, 0]))?;
    let name = String::from_utf8_lossy(&name[5..]);
    let name = name.split('\n').next().unwrap_or_default().trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Copies `length` bytes of a graphics driver's memory, from `first`.
fn copy(memory: &OwnedFd, first: usize, length: usize) -> std::io::Result<Vec<u8>> {
    /// `DMA_BUF_IOCTL_SYNC`, and its flags, from the kernel's `linux/dma-buf.h`.
    const SYNC: libc::Ioctl = 0x4008_6200u32 as libc::Ioctl;
    const READ: u64 = 1;
    const END: u64 = 4;
    // The driver is told as reading starts and ends, so that what the card drew is seen. One with nothing to do
    // for it says so, which is as well.
    let sync = |flags: u64| {
        // SAFETY: the kernel reads one u64 where it is told to, which outlives the call.
        #[allow(unsafe_code)]
        unsafe {
            libc::ioctl(memory.as_raw_fd(), SYNC, &raw const flags)
        };
    };
    // SAFETY: the memory is only read, and copied before anything looks at it. The card may be drawing
    // meanwhile, which can only leave part of two pictures in the copy.
    #[allow(unsafe_code)]
    let map = unsafe { MmapOptions::new().len(first + length).map(memory) }?;
    sync(READ);
    let bytes = map[first..].to_vec();
    sync(READ | END);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::model;

    #[test]
    fn a_display_is_known_by_the_model_it_gives() {
        let mut edid = vec![0; 128];
        assert_eq!(model(&edid), None);
        edid[72..90].copy_from_slice(b"\0\0\0\xfc\0DELL U2720Q\n ");
        assert_eq!(model(&edid).as_deref(), Some("DELL U2720Q"));
        assert_eq!(model(&edid[..80]), None);
    }
}
