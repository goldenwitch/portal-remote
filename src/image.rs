// SPDX-License-Identifier: BUSL-1.1
//! A display's picture, and the tiles it travels in.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

/// The side of a tile, in pixels. Those at the right and bottom edges can be smaller.
const TILE: usize = 64;

/// The bytes a pixel takes.
const PIXEL: usize = 4;

/// The most pixels an image has, which is as many as an 8K display's and a few more: what a peer says of its size
/// takes memory.
const MOST: u64 = 1 << 25;

/// What a display shows, in RGBA, by rows from the top left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Image {
    /// An image of `pixels`, whose alpha is taken as opaque, or none if they are not `width` by `height` of them, or there are none or
    /// more than 33,554,432.
    #[must_use]
    pub fn new(width: u64, height: u64, mut pixels: Vec<u8>) -> Option<Self> {
        let (width, height, length) = sizes(width, height)?;
        // Many displays leave a pixel's fourth byte unset.
        for pixel in pixels.as_chunks_mut::<PIXEL>().0 {
            pixel[PIXEL - 1] = u8::MAX;
        }
        (pixels.len() == length).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    /// An image with nothing drawn, or none for a size [`Image::new`] does not take.
    pub(crate) fn blank(width: u64, height: u64) -> Option<Self> {
        let (width, height, length) = sizes(width, height)?;
        Some(Self {
            width,
            height,
            pixels: vec![0; length],
        })
    }

    /// A black image, or none for a size [`Image::new`] does not take.
    #[must_use]
    pub fn black(width: u64, height: u64) -> Option<Self> {
        let (_, _, length) = sizes(width, height)?;
        Self::new(width, height, vec![0; length])
    }

    /// Its width, in pixels.
    #[must_use]
    pub fn width(&self) -> u64 {
        self.width as u64
    }

    /// Its height, in pixels.
    #[must_use]
    pub fn height(&self) -> u64 {
        self.height as u64
    }

    /// Its pixels: a red, green, blue and alpha byte for each.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub(crate) fn same_size(&self, other: &Self) -> bool {
        (self.width, self.height) == (other.width, other.height)
    }

    pub(crate) fn size(&self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    fn rows(&self, x: u64, y: u64) -> Option<impl Iterator<Item = std::ops::Range<usize>> + use<>> {
        self.size().rows(x, y)
    }

    /// The tiles that differ from `before`, by how many are left of each and above it, or every tile where there is
    /// no image before or it has another size. A tile is 64 by 64 pixels, or smaller at the right and bottom edges.
    /// An application whose page is drawn over a connection of its own sends it these.
    #[must_use]
    pub fn changed(&self, before: Option<&Self>) -> Vec<(u64, u64)> {
        let across = self.width.div_ceil(TILE) as u64;
        let down = self.height.div_ceil(TILE) as u64;
        let before = before.filter(|before| self.same_size(before));
        (0..down)
            .flat_map(|y| (0..across).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                before.is_none_or(|before| {
                    self.rows(x, y)
                        .into_iter()
                        .flatten()
                        .any(|row| before.pixels[row.clone()] != self.pixels[row])
                })
            })
            .collect()
    }

    /// Tile `x`, `y`'s pixels by rows, as [`Image::pixels`] has them, in zlib's format, which a page's
    /// `DecompressionStream("deflate")` reads. It is empty for a tile past the edges.
    #[must_use]
    pub fn tile(&self, x: u64, y: u64) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        for row in self.rows(x, y).into_iter().flatten() {
            encoder
                .write_all(&self.pixels[row])
                .expect("writing to memory");
        }
        encoder.finish().expect("writing to memory")
    }

    /// Draws tile `x`, `y`, from the pixels [`Size::inflate`] gave.
    pub(crate) fn draw(&mut self, x: u64, y: u64, pixels: &[u8]) {
        let mut from = pixels;
        for row in self.rows(x, y).into_iter().flatten() {
            let (now, rest) = from.split_at(row.len());
            self.pixels[row].copy_from_slice(now);
            from = rest;
        }
    }
}

/// How large an image is, which is all that says where its tiles are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Size {
    width: usize,
    height: usize,
}

impl Size {
    /// Where the rows of tile `x`, `y` lie among the pixels, or none past the edges.
    fn rows(self, x: u64, y: u64) -> Option<impl Iterator<Item = std::ops::Range<usize>> + use<>> {
        let left = usize::try_from(x).ok()?.checked_mul(TILE)?;
        let top = usize::try_from(y).ok()?.checked_mul(TILE)?;
        if left >= self.width || top >= self.height {
            return None;
        }
        let across = TILE.min(self.width - left);
        let (width, bottom) = (self.width, self.height.min(top + TILE));
        Some((top..bottom).map(move |row| {
            let start = (row * width + left) * PIXEL;
            start..start + across * PIXEL
        }))
    }

    pub(crate) fn has(self, x: u64, y: u64) -> bool {
        self.rows(x, y).is_some()
    }

    /// The pixels of tile `x`, `y`, from what [`Image::tile`] gave, or none if it is not a tile of an
    /// image this large.
    pub(crate) fn inflate(self, x: u64, y: u64, data: &[u8]) -> Option<Vec<u8>> {
        let length = self.rows(x, y)?.map(|row| row.len()).sum();
        // One byte past a tile is enough to refuse it, however much it would inflate to.
        let mut pixels = Vec::with_capacity(length + 1);
        let inflated = ZlibDecoder::new(data)
            .take(length as u64 + 1)
            .read_to_end(&mut pixels);
        for pixel in pixels.as_chunks_mut::<PIXEL>().0 {
            pixel[PIXEL - 1] = u8::MAX;
        }
        (inflated.is_ok() && pixels.len() == length).then_some(pixels)
    }

    /// How many tiles it is cut into.
    pub(crate) fn tiles(self) -> usize {
        self.width.div_ceil(TILE) * self.height.div_ceil(TILE)
    }
}

/// An image's sides, and the bytes it takes, if it can be one.
fn sizes(width: u64, height: u64) -> Option<(usize, usize, usize)> {
    let pixels = width.checked_mul(height)?;
    if pixels == 0 || pixels > MOST {
        return None;
    }
    let length = usize::try_from(pixels).ok()?.checked_mul(PIXEL)?;
    Some((
        usize::try_from(width).ok()?,
        usize::try_from(height).ok()?,
        length,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image whose every pixel differs from its neighbours, with edge tiles that are not square.
    fn image() -> Image {
        let pixels = (0..100 * 70 * 4).map(|at| (at % 251) as u8).collect();
        Image::new(100, 70, pixels).expect("an image")
    }

    #[test]
    fn tiles_carry_an_image_exactly() {
        let sent = image();
        let mut drawn = Image::blank(100, 70).expect("an image");
        let tiles = sent.changed(None);
        assert_eq!(tiles, [(0, 0), (1, 0), (0, 1), (1, 1)]);
        for (x, y) in tiles {
            let pixels = drawn
                .size()
                .inflate(x, y, &sent.tile(x, y))
                .expect("a tile");
            drawn.draw(x, y, &pixels);
        }
        assert_eq!(drawn, sent);
    }

    #[test]
    fn black_is_opaque() {
        let black = Image::black(2, 1).expect("an image");
        assert_eq!(black.pixels(), [0, 0, 0, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn only_the_tiles_that_differ_are_changed() {
        let before = image();
        let mut now = before.clone();
        now.pixels[(69 * 100 + 99) * 4] ^= 1;
        assert_eq!(now.changed(Some(&before)), [(1, 1)]);
        assert_eq!(before.changed(Some(&before)), []);
        let smaller = Image::blank(64, 64).expect("an image");
        assert_eq!(before.changed(Some(&smaller)).len(), 4);
        assert_eq!(smaller.changed(Some(&before)), [(0, 0)]);
    }

    #[test]
    fn what_is_not_a_tile_of_the_image_is_refused() {
        let sent = image();
        let drawn = Image::blank(100, 70).expect("an image");
        // Past the edges, of another tile's size, and not deflated.
        assert_eq!(drawn.size().inflate(2, 0, &sent.tile(0, 0)), None);
        assert_eq!(drawn.size().inflate(u64::MAX, 0, &sent.tile(0, 0)), None);
        assert_eq!(drawn.size().inflate(1, 0, &sent.tile(0, 0)), None);
        assert_eq!(drawn.size().inflate(0, 0, &sent.tile(1, 0)), None);
        assert_eq!(drawn.size().inflate(0, 0, b"tile"), None);
    }

    #[test]
    fn a_size_that_would_exhaust_memory_is_refused() {
        assert!(Image::blank(0, 10).is_none());
        assert!(Image::blank(u64::MAX, 2).is_none());
        assert!(Image::blank(1 << 13, 1 << 13).is_none());
        assert!(Image::blank(7680, 4320).is_some());
        assert!(Image::new(2, 2, vec![0; 15]).is_none());
    }
}
