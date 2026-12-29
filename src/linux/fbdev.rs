// SPDX-License-Identifier: BUSL-1.1
//! Framebuffer devices, `/dev/fb0` and on: the memory the text console is drawn in.

use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use super::pixels::{Format, Raw};
use crate::{Display, Layout};

const CLASS: &str = "/sys/class/graphics";

/// One device, as the kernel describes it.
pub struct Device {
    name: String,
    /// The hardware it is of.
    of: Option<PathBuf>,
    width: usize,
    height: usize,
    stride: usize,
    bits: usize,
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
fn console_is_shown() -> bool {
    /// `KDGETMODE`, and `KD_TEXT`, from the kernel's `linux/kd.h`.
    const GET_MODE: libc::Ioctl = 0x4b3b;
    const TEXT: libc::c_int = 0;
    let Ok(console) = File::open("/dev/tty0") else {
        return false;
    };
    let mut mode: libc::c_int = -1;
    // SAFETY: the kernel writes one int where it is told to, which outlives the call.
    #[allow(unsafe_code)]
    let asked = unsafe {
        libc::ioctl(
            std::os::fd::AsRawFd::as_raw_fd(&console),
            GET_MODE,
            &raw mut mode,
        )
    };
    asked == 0 && mode == TEXT
}

impl Device {
    fn named(name: String) -> Option<Self> {
        let class = Path::new(CLASS).join(&name);
        let read = |field: &str| fs::read_to_string(class.join(field)).ok();
        let number = |field: &str| read(field)?.trim().parse().ok();
        let size = read("virtual_size")?;
        let (width, height) = size.trim().split_once(',')?;
        Some(Self {
            of: hardware(&class),
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            stride: number("stride")?,
            bits: number("bits_per_pixel")?,
            name,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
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

    pub fn display(&self) -> Display {
        Display {
            name: self.name.clone(),
            label: "The console".to_owned(),
            size: Ok((self.width as u64, self.height as u64)),
        }
    }

    /// The layout it says it has.
    pub fn layout(&self) -> Option<Layout> {
        Some(Layout {
            width: self.width as u64,
            height: self.height as u64,
            stride: self.stride as u64,
            format: Format::of_bits(self.bits)?.name().to_owned(),
        })
    }

    /// What `layout` reads of it: how wide and high, its stride and format, and the bytes that takes.
    pub fn fits(&self, layout: &Layout) -> Result<(usize, usize, usize, Format, usize), String> {
        let format = Format::named(&layout.format)
            .ok_or_else(|| format!("{} is not a format this computer reads", layout.format))?;
        let size = |value: u64| usize::try_from(value).unwrap_or(usize::MAX);
        let (width, height, stride) =
            (size(layout.width), size(layout.height), size(layout.stride));
        let length = Raw::length(width, height, stride, format)
            .ok_or("a row is longer than its stride, or there are none")?;
        let holds = self.stride.saturating_mul(self.height);
        if length > holds {
            return Err(format!(
                "the display holds {holds} bytes, fewer than the {length} of this layout"
            ));
        }
        Ok((width, height, stride, format, length))
    }

    /// What it shows, read as `corrected` says, or else as it says itself.
    pub fn read(&self, corrected: Option<&Layout>) -> Result<Raw, String> {
        if !console_is_shown() {
            return Err(
                "another program shows something on this display that can't be read".to_owned(),
            );
        }
        let own = self.layout();
        let layout = corrected
            .or(own.as_ref())
            .ok_or("the display's format isn't known")?;
        let (width, height, stride, format, length) = self.fits(layout)?;
        let mut bytes = vec![0; length];
        File::open(Path::new("/dev").join(&self.name))
            .and_then(|file| file.read_exact_at(&mut bytes, 0))
            .map_err(|error| format!("the display can't be read: {error}"))?;
        Ok(Raw {
            width,
            height,
            stride,
            format,
            bytes,
        })
    }
}
