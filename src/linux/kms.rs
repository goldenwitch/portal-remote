// SPDX-License-Identifier: BUSL-1.1
//! What a graphics driver is showing, by the kernel's mode setting: each connector's display, and the memory
//! it shows, whichever program drew it.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirEntryExt, FileExt};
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
    /// Whether a picture its driver says nothing of is in plain rows, and whether one it says is, is.
    plain: bool,
    honest: bool,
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

/// The graphics cards that show something, each open for as long as it does.
///
/// The first program to open a card owns what it shows until it lets go, so one opened again and again would now
/// and then be in the way of another program that is starting. And the kernel puts the console back on a card when
/// the last program closes it, so one that shows nothing is not kept open.
#[derive(Default)]
pub struct Cards(Mutex<HashMap<At, Kept>>);

/// Which card it is: its name, and the number of its file, which another card with the name wouldn't have.
type At = (String, u64);

struct Kept {
    /// Open while it shows something.
    card: Option<Arc<Card>>,
    /// Whether it has shown something before.
    shown: bool,
}

/// A card, as it was looked for.
pub struct Seen {
    /// The displays it shows something on.
    pub shown: Vec<Found>,
    /// Those plugged in to it that it shows nothing on.
    pub dark: Vec<Display>,
    /// Whether it shows something again, having gone dark.
    pub is_back: bool,
    /// The hardware it is, in `/sys`.
    pub hardware: Option<PathBuf>,
}

impl Cards {
    /// Looks at every card there is, and opens or closes each by whether it shows anything.
    pub fn look(&self) -> Vec<Seen> {
        let entries = fs::read_dir("/dev/dri").into_iter().flatten().flatten();
        let mut now: Vec<At> = entries
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.starts_with("card").then_some((name, entry.ino()))
            })
            .collect();
        now.sort();
        let mut kept = self.0.lock().expect("nothing panics holding it");
        kept.retain(|card, _| now.contains(card));
        now.into_iter()
            .map(|at| {
                let sockets = sockets(&at.0);
                let hardware = super::fbdev::hardware(&Path::new(CLASS).join(&at.0));
                let kept = kept.entry(at.clone()).or_insert(Kept {
                    card: None,
                    shown: false,
                });
                let mut is_back = false;
                if !sockets.iter().any(|socket| socket.lit) {
                    kept.card = None;
                } else if kept.card.is_none() {
                    kept.card = Card::open(&at.0, at.1, hardware.clone()).map(Arc::new);
                    is_back = kept.shown;
                }
                let card = kept.card.as_ref();
                let shown = card.map(|card| card.displays()).unwrap_or_default();
                if shown.is_empty() {
                    // A socket can be lit with no picture, as when the program that drew it was ended.
                    (kept.card, is_back) = (None, false);
                } else {
                    kept.shown = true;
                }
                let dark = sockets
                    .into_iter()
                    .filter(|socket| shown.iter().all(|it| it.display.name != socket.name))
                    .map(|socket| socket.dark(&at.0))
                    .collect();
                Seen {
                    shown,
                    dark,
                    is_back,
                    hardware,
                }
            })
            .collect()
    }

    /// Closes every card, as where no one looks at one.
    pub fn let_go(&self) {
        self.0.lock().expect("nothing panics holding it").clear();
    }

    /// The cards that are open.
    pub fn open(&self) -> Vec<Arc<Card>> {
        let kept = self.0.lock().expect("nothing panics holding it");
        kept.values().filter_map(|kept| kept.card.clone()).collect()
    }

    /// Whether a display is plugged in to any card, whether or not anything is shown on it.
    pub fn is_plugged_in(&self, display: &str) -> bool {
        let kept = self.0.lock().expect("nothing panics holding it");
        let mut sockets = kept.keys().flat_map(|at| sockets(&at.0));
        sockets.any(|socket| socket.name == display)
    }
}

/// Where a display is plugged in to a card, as `/sys` says without the card being asked.
struct Socket {
    name: String,
    /// Whether the card shows something there.
    lit: bool,
}

/// The sockets of a card that have a display in them, or that may and are lit.
fn sockets(card: &str) -> Vec<Socket> {
    let entries = fs::read_dir(CLASS).into_iter().flatten().flatten();
    let mut sockets: Vec<_> = entries
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let name = file.strip_prefix(card)?.strip_prefix('-')?.to_owned();
            let says = |what: &str| fs::read_to_string(entry.path().join(what)).ok();
            let lit = says("enabled")?.trim() == "enabled";
            let plugged_in = match says("status")?.trim() {
                "connected" => true,
                // An old monitor can't always be told from none.
                "unknown" => lit,
                _ => false,
            };
            plugged_in.then_some(Socket { name, lit })
        })
        .collect();
    sockets.sort_by(|one, other| one.name.cmp(&other.name));
    sockets
}

impl Socket {
    fn dark(self, card: &str) -> Display {
        Display {
            label: label(card, &self.name),
            size: Err("it is plugged in, and the computer shows nothing on it".to_owned()),
            name: self.name,
        }
    }
}

/// What a person knows a display by: its model, as it says itself, or else where it is plugged in.
fn label(card: &str, socket: &str) -> String {
    let edid = fs::read(
        Path::new(CLASS)
            .join(format!("{card}-{socket}"))
            .join("edid"),
    );
    let model = edid.ok().and_then(|edid| model(&edid));
    model.unwrap_or_else(|| socket.to_owned())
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
    fn open(name: &str, number: u64, hardware: Option<PathBuf>) -> Option<Self> {
        let path = Path::new("/dev/dri").join(name);
        let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
        let mut card = Self {
            name: name.to_owned(),
            number,
            file,
            plain: false,
            honest: false,
            hardware,
        };
        let _ = card.release_master_lock();
        if let Ok(driver) = card.get_driver() {
            let driver = driver.name().to_string_lossy().into_owned();
            let driver = driver.as_str();
            // One that draws on the computer that this one runs on keeps its pictures there.
            card.plain =
                PLAIN.contains(&driver) && !(driver == "virtio_gpu" && card.draws_elsewhere());
            // Nouveau says that a picture is in plain rows where it only wasn't told otherwise.
            card.honest = driver != "nouveau";
        }
        Some(card)
    }

    /// Whether a virtual machine's card has its drawing done by the computer the machine runs on.
    fn draws_elsewhere(&self) -> bool {
        /// `DRM_IOCTL_VIRTGPU_GETPARAM`, and `VIRTGPU_PARAM_3D_FEATURES`, from the kernel's
        /// `drm/virtgpu_drm.h`.
        const GET: libc::Ioctl = 0xc010_6443_u32 as libc::Ioctl;
        const DRAWS: u64 = 1;
        let mut draws: libc::c_int = 0;
        let mut ask = [DRAWS, (&raw mut draws) as u64];
        // SAFETY: the kernel reads the two numbers, and writes one int where the second says, all of which outlive
        // the call.
        #[allow(unsafe_code)]
        let asked = unsafe { libc::ioctl(self.file.as_raw_fd(), GET, ask.as_mut_ptr()) };
        asked != 0 || draws != 0
    }

    fn connected(&self) -> Vec<Connected> {
        let Ok(resources) = self.resource_handles() else {
            return Vec::new();
        };
        let connectors = resources.connectors().iter();
        connectors
            .filter_map(|handle| self.get_connector(*handle, false).ok())
            .filter(|connector| match connector.state() {
                connector::State::Connected => true,
                connector::State::Unknown => connector.current_encoder().is_some(),
                connector::State::Disconnected => false,
            })
            .map(|connector| Connected {
                name: name_of(&connector),
                crtc: connector
                    .current_encoder()
                    .and_then(|encoder| self.get_encoder(encoder).ok()?.crtc())
                    .and_then(|crtc| self.get_crtc(crtc).ok()),
            })
            .collect()
    }

    /// The displays it shows something on.
    pub fn displays(&self) -> Vec<Found> {
        let displays = self.connected().into_iter();
        displays
            .filter_map(|Connected { name, crtc }| {
                let crtc = crtc?;
                let (mode, picture) = (crtc.mode()?, crtc.framebuffer()?);
                Some(Found {
                    // It can't be told of a picture that is compressed.
                    place: self.size_of(picture).map(|whole| Place {
                        picture: (self.number, picture.into()),
                        whole,
                        at: crtc.position(),
                    }),
                    display: Display {
                        label: label(&self.name, &name),
                        size: Ok((mode.size().0.into(), mode.size().1.into())),
                        name,
                    },
                })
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
        // No program that this one starts is given it.
        let own = libc::O_CLOEXEC.cast_unsigned();
        let memory = shown.buffers()[0].map(|buffer| self.buffer_to_prime_fd(buffer, own));
        // Each part of the picture can be in a buffer of its own. One that holds several is closed once.
        let buffers: HashSet<_> = shown.buffers().into_iter().flatten().collect();
        for buffer in buffers {
            let _ = self.close_buffer(buffer);
        }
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
            Some(DrmModifier::Linear) if self.honest => {}
            None | Some(DrmModifier::Invalid) if self.plain => {}
            None | Some(DrmModifier::Invalid | DrmModifier::Linear) => {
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
    /// Nothing is shown on it, as for a moment while a program takes it over.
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
    // SAFETY: the memory is only read, by the kernel. The card may be drawing meanwhile, which can only leave part
    // of two pictures in the copy.
    #[allow(unsafe_code)]
    let map = unsafe { MmapOptions::new().len(first + length).map(memory) }?;
    // SAFETY: the name is a C string, and what is given back is a new file of this program's.
    #[allow(unsafe_code)]
    let mut file = unsafe {
        let file = libc::memfd_create(c"display".as_ptr(), libc::MFD_CLOEXEC);
        if file < 0 {
            return Err(std::io::Error::last_os_error());
        }
        File::from_raw_fd(file)
    };
    // Written to a file and read back, since the kernel answers with an error where the memory can't be reached,
    // and this program would be ended for reaching for it.
    sync(READ);
    let written = file.write_all(&map[first..]);
    sync(READ | END);
    written?;
    let mut bytes = vec![0; length];
    file.read_exact_at(&mut bytes, 0)?;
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
