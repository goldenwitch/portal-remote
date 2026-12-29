// SPDX-License-Identifier: BUSL-1.1
//! Framebuffer devices, `/dev/fb0` and on: the memory the text console is drawn in.

use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use super::pixels::{Format, Raw};
use crate::{Display, Layout};

const CLASS: &str = "/sys/class/graphics";

/// Has the text console drawn again, if it is what is shown. The kernel can put it back on a display with nothing
/// drawn on it.
pub fn draw_console() {
    /// `TIOCLINUX`, and what it is asked: to blank the console and to show it, from `linux/tiocl.h`.
    const ASK: libc::Ioctl = 0x541c;
    const BLANK: u8 = 14;
    const SHOW: u8 = 4;
    if !console_is_shown() {
        return;
    }
    let Ok(console) = File::open("/dev/tty0") else {
        return;
    };
    for ask in [BLANK, SHOW] {
        // SAFETY: the kernel reads one byte where it is told to, which outlives the call.
        #[allow(unsafe_code)]
        unsafe {
            libc::ioctl(console.as_raw_fd(), ASK, &raw const ask)
        };
    }
}

/// One device, as the kernel describes it.
pub struct Device {
    name: String,
    /// The hardware it is of.
    of: Option<PathBuf>,
    /// The bytes from the start of one row to the next.
    stride: usize,
    shown: Shown,
}

/// What a device shows of its memory: `fb_var_screeninfo`, from the kernel's `linux/fb.h`, as far as is used.
#[derive(Clone, Copy)]
struct Shown {
    width: usize,
    height: usize,
    /// The rows its memory holds, which can be more than it shows.
    rows: usize,
    /// Where in its memory what it shows starts.
    left: usize,
    top: usize,
    bits: usize,
    /// How far up a pixel its red and its blue are, and how wide its red is.
    red: u32,
    blue: u32,
    red_width: u32,
}

impl Shown {
    fn of(device: &File) -> Option<Self> {
        /// `FBIOGET_VSCREENINFO`, from the kernel's `linux/fb.h`, and how many numbers it fills in.
        const GET_SHOWN: libc::Ioctl = 0x4600;
        let mut all = [0u32; 40];
        // SAFETY: the kernel writes one `fb_var_screeninfo`, which is 160 bytes, where it is told to, which
        // outlives the call.
        #[allow(unsafe_code)]
        let asked = unsafe { libc::ioctl(device.as_raw_fd(), GET_SHOWN, all.as_mut_ptr()) };
        let size = |at: usize| all[at] as usize;
        (asked == 0).then(|| Self {
            width: size(0),
            height: size(1),
            rows: size(3),
            left: size(4),
            top: size(5),
            bits: size(6),
            red: all[8],
            red_width: all[9],
            blue: all[14],
        })
    }

    /// The format it says it has, or the usual one for its bits where it doesn't.
    fn format(&self) -> Option<Format> {
        let blue_first = self.red >= self.blue;
        match (self.bits, self.red_width, blue_first) {
            (32, 0 | 8, true) => Some(Format::Xrgb8888),
            (32, 8, false) => Some(Format::Xbgr8888),
            (32, 10, true) => Some(Format::Xrgb2101010),
            (32, 10, false) => Some(Format::Xbgr2101010),
            (24, _, true) => Some(Format::Rgb888),
            (24, _, false) => Some(Format::Bgr888),
            (16, _, true) if self.red_width == 0 || self.red == 11 => Some(Format::Rgb565),
            (16, _, false) if self.blue == 11 => Some(Format::Bgr565),
            _ => None,
        }
    }
}

/// Every framebuffer device.
pub fn devices() -> Vec<Device> {
    let entries = fs::read_dir(CLASS).into_iter().flatten().flatten();
    let names = entries.filter_map(|entry| entry.file_name().into_string().ok());
    // Not fbcon, the console that is drawn on them.
    let mut names: Vec<_> = names
        .filter(|name| {
            name.strip_prefix("fb")
                .is_some_and(|number| number.parse::<u32>().is_ok())
        })
        .collect();
    names.sort();
    names.into_iter().filter_map(Device::named).collect()
}

/// The hardware a device in `/sys` is of.
pub fn hardware(class: &Path) -> Option<PathBuf> {
    fs::canonicalize(class.join("device")).ok()
}

/// Whether the text console is what the displays show, and not a program that has taken them over.
pub fn console_is_shown() -> bool {
    /// `KDGETMODE`, and `KD_TEXT`, from the kernel's `linux/kd.h`.
    const GET_MODE: libc::Ioctl = 0x4b3b;
    const TEXT: libc::c_int = 0;
    let Ok(console) = File::open("/dev/tty0") else {
        return false;
    };
    let mut mode: libc::c_int = -1;
    // SAFETY: the kernel writes one int where it is told to, which outlives the call.
    #[allow(unsafe_code)]
    let asked = unsafe { libc::ioctl(console.as_raw_fd(), GET_MODE, &raw mut mode) };
    asked == 0 && mode == TEXT
}

impl Device {
    fn named(name: String) -> Option<Self> {
        let class = Path::new(CLASS).join(&name);
        let stride = fs::read_to_string(class.join("stride")).ok()?;
        Some(Self {
            of: hardware(&class),
            stride: stride.trim().parse().ok()?,
            shown: Shown::of(&File::open(Path::new("/dev").join(&name)).ok()?)?,
            name,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The hardware it is of, in `/sys`.
    pub fn hardware(&self) -> Option<&Path> {
        self.of.as_deref()
    }

    /// Whether it is of the hardware at `card`, in `/sys`.
    pub fn is_of(&self, card: Option<&Path>) -> bool {
        self.of.is_some() && self.of.as_deref() == card
    }

    /// Whether a card that KMS shows the displays of has it.
    pub fn is_of_a_card(&self) -> bool {
        let drm = self.of.as_ref().map(|of| of.join("drm"));
        drm.is_some_and(|drm| drm.is_dir())
    }

    /// The display it is, of the size it says, or that a person has corrected.
    pub fn display(&self, corrected: Option<&Layout>) -> Display {
        let own = (self.shown.width as u64, self.shown.height as u64);
        Display {
            name: self.name.clone(),
            label: "The console".to_owned(),
            size: Ok(corrected.map_or(own, |layout| (layout.width, layout.height))),
        }
    }

    /// The layout it says it has.
    pub fn layout(&self) -> Option<Layout> {
        Some(Layout {
            width: self.shown.width as u64,
            height: self.shown.height as u64,
            stride: self.stride as u64,
            format: self.shown.format()?.name().to_owned(),
        })
    }

    /// What `layout` reads of it, with no bytes yet, and how many bytes that takes from what it shows now.
    pub fn fits(&self, layout: &Layout) -> Result<(Raw, usize), String> {
        let format = Format::named(&layout.format)
            .ok_or_else(|| format!("{} is not a format this computer reads", layout.format))?;
        let size = |value: u64| usize::try_from(value).unwrap_or(usize::MAX);
        let (width, height, stride) =
            (size(layout.width), size(layout.height), size(layout.stride));
        let length = Raw::length(width, height, stride, format)
            .ok_or("a row is longer than its stride, or there are none")?;
        let holds = self.stride.saturating_mul(self.shown.rows);
        let holds = holds.saturating_sub(self.first(self.shown));
        if length > holds {
            return Err(format!(
                "the display holds {holds} bytes, fewer than the {length} of this layout"
            ));
        }
        let raw = Raw {
            width,
            height,
            stride,
            format,
            bytes: Vec::new(),
        };
        Ok((raw, length))
    }

    /// Where in its memory the first byte of what it shows is.
    fn first(&self, shown: Shown) -> usize {
        shown.top * self.stride + shown.left * shown.bits / 8
    }

    /// What it shows, read as `corrected` says, or else as it says itself.
    pub fn read(&self, corrected: Option<&Layout>) -> Result<Raw, String> {
        let own = self.layout();
        let layout = corrected
            .or(own.as_ref())
            .ok_or("the display's format isn't known")?;
        let (mut raw, length) = self.fits(layout)?;
        let failed = |error: std::io::Error| format!("the display can't be read: {error}");
        let device = File::open(Path::new("/dev").join(&self.name)).map_err(failed)?;
        // The console scrolls some devices by moving where what they show starts.
        let shown = Shown::of(&device).unwrap_or(self.shown);
        raw.bytes = vec![0; length];
        device
            .read_exact_at(&mut raw.bytes, self.first(shown) as u64)
            .map_err(failed)?;
        Ok(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device of 1024 by 768 pixels that holds twice the rows it shows, scrolled down by 100.
    fn device() -> Device {
        Device {
            name: "fb0".to_owned(),
            of: None,
            stride: 4096,
            shown: Shown {
                width: 1024,
                height: 768,
                rows: 1536,
                left: 0,
                top: 100,
                bits: 32,
                red: 16,
                blue: 0,
                red_width: 8,
            },
        }
    }

    #[test]
    fn a_device_is_as_large_as_what_it_shows() {
        let device = device();
        assert_eq!(device.display(None).size, Ok((1024, 768)));
        assert_eq!(device.first(device.shown), 100 * 4096);
        let own = device.layout().expect("a layout");
        assert_eq!(own.format, "xrgb8888");
        assert!(device.fits(&own).is_ok());
        // What is left of its memory below where it is scrolled to.
        let rest = |height| Layout {
            height,
            ..own.clone()
        };
        assert!(device.fits(&rest(1436)).is_ok());
        assert!(device.fits(&rest(1437)).is_err());
    }

    #[test]
    fn a_corrected_device_is_as_large_as_its_layout() {
        let device = device();
        let corrected = Layout {
            width: 512,
            ..device.layout().expect("a layout")
        };
        assert_eq!(device.display(Some(&corrected)).size, Ok((512, 768)));
    }

    #[test]
    fn a_format_is_known_by_where_its_colors_are() {
        let of = |bits, red, blue, red_width| {
            let shown = Shown {
                bits,
                red,
                blue,
                red_width,
                ..device().shown
            };
            shown.format()
        };
        assert_eq!(of(32, 16, 0, 8), Some(Format::Xrgb8888));
        assert_eq!(of(32, 0, 16, 8), Some(Format::Xbgr8888));
        assert_eq!(of(16, 11, 0, 5), Some(Format::Rgb565));
        assert_eq!(of(16, 0, 11, 5), Some(Format::Bgr565));
        // Five bits of each color, which can't be read.
        assert_eq!(of(16, 10, 0, 5), None);
        assert_eq!(of(8, 0, 0, 8), None);
    }
}
