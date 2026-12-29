// SPDX-License-Identifier: BUSL-1.1
//! A display's memory, and the pixels in it.

use crate::Image;

/// How a pixel's bytes are its colors, by Linux's DRM names. An `xrgb8888` pixel is one little-endian word,
/// so its bytes are blue, green, red, and one unused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Xrgb8888,
    Xbgr8888,
    Rgb888,
    Bgr888,
    Rgb565,
    Bgr565,
    Xrgb2101010,
    Xbgr2101010,
}

impl Format {
    /// Each, by its name and DRM's four letters for it. One with alpha is read as the one without.
    const ALL: [(Self, &str, [&[u8; 4]; 2]); 8] = [
        (Self::Xrgb8888, "xrgb8888", [b"XR24", b"AR24"]),
        (Self::Xbgr8888, "xbgr8888", [b"XB24", b"AB24"]),
        (Self::Rgb888, "rgb888", [b"RG24", b"RG24"]),
        (Self::Bgr888, "bgr888", [b"BG24", b"BG24"]),
        (Self::Rgb565, "rgb565", [b"RG16", b"RG16"]),
        (Self::Bgr565, "bgr565", [b"BG16", b"BG16"]),
        (Self::Xrgb2101010, "xrgb2101010", [b"XR30", b"AR30"]),
        (Self::Xbgr2101010, "xbgr2101010", [b"XB30", b"AB30"]),
    ];

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|format| format.1 == name)
            .map(|format| format.0)
    }

    pub fn of_letters(letters: [u8; 4]) -> Option<Self> {
        let found = Self::ALL.iter().find(|format| format.2.contains(&&letters));
        found.map(|format| format.0)
    }

    /// The one framebuffer devices use for `bits` a pixel.
    pub fn of_bits(bits: usize) -> Option<Self> {
        match bits {
            32 => Some(Self::Xrgb8888),
            24 => Some(Self::Rgb888),
            16 => Some(Self::Rgb565),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|format| format.0 == self)
            .expect("each is there")
            .1
    }

    /// The bytes a pixel takes.
    pub fn bytes(self) -> usize {
        match self {
            Self::Rgb888 | Self::Bgr888 => 3,
            Self::Rgb565 | Self::Bgr565 => 2,
            _ => 4,
        }
    }

    /// A pixel's red, green and blue.
    fn colors(self, pixel: &[u8]) -> [u8; 3] {
        let word = pixel
            .iter()
            .rev()
            .fold(0u32, |word, byte| (word << 8) | u32::from(*byte));
        // From the lowest bit: how wide each color is, and whether blue comes first.
        let (widths, blue_first) = match self {
            Self::Xrgb8888 | Self::Rgb888 => ([8, 8, 8], true),
            Self::Xbgr8888 | Self::Bgr888 => ([8, 8, 8], false),
            Self::Rgb565 => ([5, 6, 5], true),
            Self::Bgr565 => ([5, 6, 5], false),
            Self::Xrgb2101010 => ([10, 10, 10], true),
            Self::Xbgr2101010 => ([10, 10, 10], false),
        };
        let mut from = 0;
        let [low, middle, high] = widths.map(|width: u32| {
            let color = (word >> from) & ((1 << width) - 1);
            from += width;
            // A narrower color is widened by repeating its high bits in the low ones, as graphics cards do.
            let wide = if width < 8 {
                (color << (8 - width)) | (color >> (2 * width - 8))
            } else {
                color >> (width - 8)
            };
            wide as u8
        });
        if blue_first {
            [high, middle, low]
        } else {
            [low, middle, high]
        }
    }
}

/// A display's memory, as it was read.
#[derive(PartialEq, Eq)]
pub struct Raw {
    pub width: usize,
    pub height: usize,
    /// The bytes from the start of one row to the next.
    pub stride: usize,
    pub format: Format,
    /// From the first pixel, at least as far as the last.
    pub bytes: Vec<u8>,
}

impl Raw {
    /// The bytes from the first pixel to the last, for a display of this size, if it can have one.
    pub fn length(width: usize, height: usize, stride: usize, format: Format) -> Option<usize> {
        let row = width.checked_mul(format.bytes())?;
        if width == 0 || height == 0 || stride < row {
            return None;
        }
        stride.checked_mul(height - 1)?.checked_add(row)
    }

    /// The picture it is.
    pub fn image(&self) -> Result<Image, String> {
        let row = self.width * self.format.bytes();
        let mut pixels = Vec::with_capacity(self.width * self.height * 4);
        for line in self.bytes.chunks(self.stride).take(self.height) {
            for pixel in line[..row].chunks_exact(self.format.bytes()) {
                pixels.extend_from_slice(&self.format.colors(pixel));
                pixels.push(u8::MAX);
            }
        }
        Image::new(self.width as u64, self.height as u64, pixels)
            .ok_or_else(|| "the display is too large to show".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each format's bytes for one orange: red full, green half, blue none.
    #[test]
    fn a_color_is_the_same_in_every_format() {
        let orange = [
            ("xrgb8888", vec![0, 128, 255, 9]),
            ("xbgr8888", vec![255, 128, 0, 9]),
            ("rgb888", vec![0, 128, 255]),
            ("bgr888", vec![255, 128, 0]),
            ("rgb565", 0xfc00_u16.to_le_bytes().to_vec()),
            ("bgr565", 0x041f_u16.to_le_bytes().to_vec()),
            (
                "xrgb2101010",
                ((1023u32 << 20) | (512 << 10)).to_le_bytes().to_vec(),
            ),
            (
                "xbgr2101010",
                ((512u32 << 10) | 1023).to_le_bytes().to_vec(),
            ),
        ];
        assert_eq!(orange.len(), Format::ALL.len());
        for (name, bytes) in orange {
            let format = Format::named(name).expect("a format");
            assert_eq!(format.name(), name);
            let [red, green, blue] = format.colors(&bytes);
            assert!(
                red == 255 && (128..=130).contains(&green) && blue == 0,
                "{name}"
            );
        }
    }

    #[test]
    fn a_picture_leaves_out_what_is_past_each_row() {
        // Two rows of one pixel, each followed by a pixel that is not shown.
        let bytes = vec![1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0];
        let length = Raw::length(1, 2, 8, Format::Xrgb8888);
        assert_eq!(length, Some(bytes.len()));
        let raw = Raw {
            width: 1,
            height: 2,
            stride: 8,
            format: Format::Xrgb8888,
            bytes,
        };
        let image = raw.image().expect("a picture");
        assert_eq!(image.pixels(), [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn a_row_longer_than_its_stride_is_not_a_display() {
        assert_eq!(Raw::length(100, 10, 399, Format::Xrgb8888), None);
        assert_eq!(Raw::length(0, 10, 400, Format::Xrgb8888), None);
        assert_eq!(Raw::length(usize::MAX, 2, usize::MAX, Format::Rgb888), None);
    }
}
