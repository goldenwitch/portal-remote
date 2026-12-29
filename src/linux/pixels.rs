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
    /// Each, by DRM's four letters for it. One with alpha is read as the one without.
    const ALL: [(Self, [&[u8; 4]; 2]); 8] = [
        (Self::Xrgb8888, [b"XR24", b"AR24"]),
        (Self::Xbgr8888, [b"XB24", b"AB24"]),
        (Self::Rgb888, [b"RG24", b"RG24"]),
        (Self::Bgr888, [b"BG24", b"BG24"]),
        (Self::Rgb565, [b"RG16", b"RG16"]),
        (Self::Bgr565, [b"BG16", b"BG16"]),
        (Self::Xrgb2101010, [b"XR30", b"AR30"]),
        (Self::Xbgr2101010, [b"XB30", b"AB30"]),
    ];

    pub fn of_letters(letters: [u8; 4]) -> Option<Self> {
        let found = Self::ALL.iter().find(|format| format.1.contains(&&letters));
        found.map(|format| format.0)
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

    pub fn is_as_large_as(&self, other: &Self) -> bool {
        (self.width, self.height) == (other.width, other.height)
    }

    /// Whether it differs from `before` by no more than a character of the console does.
    pub fn is_a_character_from(&self, before: &Self) -> bool {
        /// More pixels than a character is wide or high.
        const MOST: usize = 64;
        if (self.stride, self.bytes.len()) != (before.stride, before.bytes.len()) {
            return false;
        }
        let mut differ = (self.bytes.chunks(self.stride))
            .zip(before.bytes.chunks(before.stride))
            .filter(|(now, before)| now != before);
        let is_narrow = |(now, before): (&[u8], &[u8])| {
            let bytes = now.iter().zip(before).filter(|(now, before)| now != before);
            bytes.count() <= MOST * self.format.bytes()
        };
        differ.by_ref().take(MOST).all(is_narrow) && differ.next().is_none()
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

    #[test]
    fn a_blinking_cursor_is_told_from_a_program_that_draws() {
        let drawn = |width: usize, height: usize| {
            let mut bytes = vec![0; 640 * 480 * 4];
            for row in bytes.chunks_mut(640 * 4).skip(100).take(height) {
                row[400..400 + width * 4].fill(255);
            }
            Raw {
                width: 640,
                height: 480,
                stride: 640 * 4,
                format: Format::Xrgb8888,
                bytes,
            }
        };
        let blank = drawn(0, 0);
        assert!(drawn(8, 16).is_a_character_from(&blank));
        assert!(blank.is_a_character_from(&drawn(32, 64)));
        assert!(!drawn(200, 16).is_a_character_from(&blank));
        assert!(!drawn(8, 200).is_a_character_from(&blank));
    }

    /// Each format's bytes for one orange: red full, green half, blue none.
    #[test]
    fn a_color_is_the_same_in_every_format() {
        let orange = [
            (Format::Xrgb8888, vec![0, 128, 255, 9]),
            (Format::Xbgr8888, vec![255, 128, 0, 9]),
            (Format::Rgb888, vec![0, 128, 255]),
            (Format::Bgr888, vec![255, 128, 0]),
            (Format::Rgb565, 0xfc00_u16.to_le_bytes().to_vec()),
            (Format::Bgr565, 0x041f_u16.to_le_bytes().to_vec()),
            (
                Format::Xrgb2101010,
                ((1023u32 << 20) | (512 << 10)).to_le_bytes().to_vec(),
            ),
            (
                Format::Xbgr2101010,
                ((512u32 << 10) | 1023).to_le_bytes().to_vec(),
            ),
        ];
        assert_eq!(orange.len(), Format::ALL.len());
        for (format, bytes) in orange {
            let [red, green, blue] = format.colors(&bytes);
            assert!(
                red == 255 && (128..=130).contains(&green) && blue == 0,
                "{format:?}"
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
