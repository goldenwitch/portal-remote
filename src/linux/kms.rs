// SPDX-License-Identifier: BUSL-1.1
//! What a graphics driver is showing, by the kernel's mode setting: each connector's display, and the memory
//! it shows, whichever program drew it.

use std::fs::{self, File, OpenOptions};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use drm::Device as _;
use drm::buffer::DrmModifier;
use drm::control::{Device as _, connector, crtc};
use memmap2::MmapOptions;

use super::Reads;
use super::pixels::{Format, Raw};
use crate::Display;

const CLASS: &str = "/sys/class/drm";

/// A graphics card, by its device.
pub struct Card {
    /// Such as `card0`.
    name: String,
    file: File,
}

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}
impl drm::Device for Card {}
impl drm::control::Device for Card {}

/// Every graphics card.
pub fn cards() -> Vec<Card> {
    let entries = fs::read_dir("/dev/dri").into_iter().flatten().flatten();
    let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<_> = names.filter(|name| name.starts_with("card")).collect();
    names.sort();
    names.into_iter().filter_map(Card::open).collect()
}

impl Card {
    fn open(name: String) -> Option<Self> {
        let path = Path::new("/dev/dri").join(&name);
        let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
        let card = Self { name, file };
        // The first to open a card may change what it shows. That is for a desktop to have, should one start.
        let _ = card.release_master_lock();
        Some(card)
    }

    /// The connectors that a display is plugged in to, with what drives each, if anything does.
    fn connected(&self) -> Vec<(connector::Info, Option<crtc::Info>)> {
        let Ok(resources) = self.resource_handles() else {
            return Vec::new();
        };
        let connectors = resources.connectors().iter();
        connectors
            .filter_map(|handle| self.get_connector(*handle, false).ok())
            .filter(|connector| connector.state() == connector::State::Connected)
            .map(|connector| {
                let driven = connector
                    .current_encoder()
                    .and_then(|encoder| self.get_encoder(encoder).ok()?.crtc())
                    .and_then(|crtc| self.get_crtc(crtc).ok());
                (connector, driven)
            })
            .collect()
    }

    /// The displays plugged in to it.
    pub fn displays(&self) -> Vec<Display> {
        let displays = self.connected().into_iter();
        displays
            .map(|(connector, driven)| {
                let name = name_of(&connector);
                let mode = driven.and_then(|crtc| crtc.framebuffer().and(crtc.mode()));
                Display {
                    label: self.model(&name).unwrap_or_else(|| name.clone()),
                    size: mode
                        .map(|mode| (u64::from(mode.size().0), u64::from(mode.size().1)))
                        .ok_or_else(|| {
                            "it is plugged in, and the computer shows nothing on it".to_owned()
                        }),
                    name,
                }
            })
            .collect()
    }

    /// The model of the display on a connector, as the display says.
    fn model(&self, connector: &str) -> Option<String> {
        model(
            &fs::read(
                Path::new(CLASS)
                    .join(format!("{}-{connector}", self.name))
                    .join("edid"),
            )
            .ok()?,
        )
    }

    /// The display with this name, if it is plugged in to this card.
    pub fn screen(self, display: &str) -> Option<Screen> {
        let connected = self.connected();
        connected
            .iter()
            .any(|(connector, _)| name_of(connector) == display)
            .then(|| Screen {
                hardware: super::fbdev::hardware(&Path::new(CLASS).join(&self.name)),
                display: display.to_owned(),
                card: self,
            })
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

/// One display of a card.
pub struct Screen {
    card: Card,
    hardware: Option<PathBuf>,
    display: String,
}

impl Screen {
    /// The hardware the card is, in `/sys`.
    pub fn card(&self) -> Option<&Path> {
        self.hardware.as_deref()
    }

    /// Whether it is the only display of its card, and so the one the card's console is on.
    pub fn is_alone(&self) -> bool {
        self.card.connected().len() == 1
    }
}

impl Reads for Screen {
    fn read(&self) -> Result<Raw, String> {
        let connected = self.card.connected();
        let (_, driven) = connected
            .into_iter()
            .find(|(connector, _)| name_of(connector) == self.display)
            .ok_or("the display was unplugged")?;
        let nothing = "the computer shows nothing on this display";
        let crtc = driven.ok_or(nothing)?;
        let shown = crtc.framebuffer().ok_or(nothing)?;
        let (width, height) = crtc.mode().ok_or(nothing)?.size();
        // Where the display is in the memory, which can hold several side by side.
        let (left, top) = crtc.position();
        fn failed(error: impl std::fmt::Display) -> String {
            format!("what the display shows can't be read: {error}")
        }
        let shown = self.card.get_planar_framebuffer(shown).map_err(failed)?;
        let buffer = shown.buffers()[0]
            .ok_or("what the display shows can't be read: the program isn't root's")?;
        let memory = self.card.buffer_to_prime_fd(buffer, 0);
        let _ = self.card.close_buffer(buffer);
        let letters = (shown.pixel_format() as u32).to_le_bytes();
        let format = Format::of_letters(letters).ok_or_else(|| {
            format!(
                "the display's format, {}, can't be read",
                shown.pixel_format()
            )
        })?;
        match shown.modifier() {
            None | Some(DrmModifier::Linear | DrmModifier::Invalid) => {}
            Some(other) => return Err(format!("the display's memory, {other:?}, can't be read")),
        }
        let (width, height) = (usize::from(width), usize::from(height));
        let stride = shown.pitches()[0] as usize;
        let first =
            shown.offsets()[0] as usize + top as usize * stride + left as usize * format.bytes();
        let length = Raw::length(width, height, stride, format).ok_or(nothing)?;
        if left as usize + width > shown.size().0 as usize
            || top as usize + height > shown.size().1 as usize
        {
            return Err("the display shows more than there is in its memory".to_owned());
        }
        Ok(Raw {
            width,
            height,
            stride,
            format,
            bytes: copy(&memory.map_err(failed)?, first, length).map_err(failed)?,
        })
    }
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
