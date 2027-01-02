use gtk::prelude::*;
use gtk::{gdk, glib};

/// Size of the area for images in a row of the history, in logical pixels.
pub const MAX_WIDTH: i32 = 320;
pub const MAX_HEIGHT: i32 = 180;
const MAX_SCALE: i32 = 3;
const BYTES_PER_PIXEL: usize = 4;
const MAX_PIXELS: u64 = 100_000_000;

pub struct Thumbnail {
    pub png: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

impl Thumbnail {
    /// `scale` is how many pixels of the screen a logical pixel takes.
    pub fn new(image: &[u8], scale: i32) -> Option<Thumbnail> {
        // A small file can expand to gigabytes, so check before decoding.
        let (width, height) = dimensions(image)?;
        if u64::from(width) * u64::from(height) > MAX_PIXELS {
            return None;
        }
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from(image)).ok()?;
        let (width, height) = (texture.width(), texture.height());
        Some(Thumbnail {
            png: shrink(&texture, scale.clamp(1, MAX_SCALE))
                .save_to_png_bytes()
                .to_vec(),
            width,
            height,
        })
    }
}

/// Largest size with the same proportions that fits the limits, never enlarged.
pub fn fit(width: i32, height: i32, max_width: i32, max_height: i32) -> (i32, i32) {
    let ratio = (f64::from(max_width) / f64::from(width))
        .min(f64::from(max_height) / f64::from(height))
        .min(1.0);
    let scaled = |length: i32| ((f64::from(length) * ratio).round() as i32).max(1);
    (scaled(width), scaled(height))
}

/// Reads the size from the header. Returns `None` for unknown formats.
pub fn dimensions(image: &[u8]) -> Option<(u32, u32)> {
    let be16 = |at: usize| Some(u32::from(u16::from_be_bytes(array(image, at)?)));
    let le16 = |at: usize| Some(u32::from(u16::from_le_bytes(array(image, at)?)));
    let le24 = |at: usize| Some(le16(at)? | u32::from(*image.get(at + 2)?) << 16);
    let be32 = |at: usize| Some(u32::from_be_bytes(array(image, at)?));
    let le32 = |at: usize| Some(u32::from_le_bytes(array(image, at)?));

    if image.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((be32(16)?, be32(20)?));
    }
    if image.starts_with(b"GIF8") {
        return Some((le16(6)?, le16(8)?));
    }
    if image.starts_with(b"BM") {
        if le32(14)? == 12 {
            return Some((le16(18)?, le16(20)?));
        }
        // A negative height means that the rows go from top to bottom.
        let size = |at| Some((le32(at)? as i32).unsigned_abs());
        return Some((size(18)?, size(22)?));
    }
    if image.starts_with(b"RIFF") && image.get(8..12)? == b"WEBP" {
        return match image.get(12..16)? {
            b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
            b"VP8L" => {
                let bits = le32(21)?;
                Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1))
            }
            b"VP8 " => Some((le16(26)? & 0x3fff, le16(28)? & 0x3fff)),
            _ => None,
        };
    }
    if image.starts_with(b"\xff\xd8") {
        let mut at = 2;
        loop {
            if *image.get(at)? != 0xff {
                return None;
            }
            match *image.get(at + 1)? {
                0xff => at += 1,
                0x01 | 0xd0..=0xd8 => at += 2,
                0xc4 | 0xc8 | 0xcc => at += 2 + be16(at + 2)? as usize,
                0xc0..=0xcf => return Some((be16(at + 7)?, be16(at + 5)?)),
                0xd9 | 0xda => return None,
                _ => at += 2 + be16(at + 2)? as usize,
            }
        }
    }
    let is_little = image.starts_with(b"II*\0");
    if is_little || image.starts_with(b"MM\0*") {
        let short = |at| if is_little { le16(at) } else { be16(at) };
        let long = |at| if is_little { le32(at) } else { be32(at) };
        let directory = long(4)? as usize;
        let tag = |wanted: u32| {
            (0..short(directory)? as usize)
                .map(|index| directory + 2 + index * 12)
                .find(|at| short(*at) == Some(wanted))
                .and_then(|at| match short(at + 2)? {
                    3 => short(at + 8),
                    _ => long(at + 8),
                })
        };
        return Some((tag(256)?, tag(257)?));
    }
    None
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

/// `Texture::download` returns premultiplied alpha, so channels can be averaged
/// independently.
fn shrink(texture: &gdk::Texture, scale: i32) -> gdk::Texture {
    let size = (texture.width(), texture.height());
    let target = fit(size.0, size.1, MAX_WIDTH * scale, MAX_HEIGHT * scale);
    if target == size {
        return texture.clone();
    }
    let (width, height) = (size.0 as usize, size.1 as usize);
    let (new_width, new_height) = (target.0 as usize, target.1 as usize);
    let stride = width * BYTES_PER_PIXEL;
    let mut source = vec![0u8; stride * height];
    texture.download(&mut source, stride);
    let pixels = resample(&source, width, height, new_width, new_height);
    gdk::MemoryTexture::new(
        target.0,
        target.1,
        native_format(),
        &glib::Bytes::from_owned(pixels),
        new_width * BYTES_PER_PIXEL,
    )
    .upcast()
}

/// Each new pixel is the average of the exact area it covers. Counting whole
/// pixels only would give some of them twice the weight and look jagged.
pub fn resample(
    source: &[u8],
    width: usize,
    height: usize,
    new_width: usize,
    new_height: usize,
) -> Vec<u8> {
    let columns = coverage(width, new_width);
    let mut target = Vec::with_capacity(new_width * new_height * BYTES_PER_PIXEL);
    for rows in coverage(height, new_height) {
        let mut line = vec![[0f32; BYTES_PER_PIXEL]; new_width];
        for (row, row_weight) in rows {
            let start = row * width * BYTES_PER_PIXEL;
            let pixels = source[start..start + width * BYTES_PER_PIXEL]
                .as_chunks::<BYTES_PER_PIXEL>()
                .0;
            for (sum, columns) in line.iter_mut().zip(&columns) {
                for (column, weight) in columns {
                    for (total, channel) in sum.iter_mut().zip(pixels[*column]) {
                        *total += f32::from(channel) * weight * row_weight;
                    }
                }
            }
        }
        target.extend(line.iter().flatten().map(|total| total.round() as u8));
    }
    target
}

/// The source positions under each new one and their weights, which add up to 1.
fn coverage(length: usize, new_length: usize) -> Vec<Vec<(usize, f32)>> {
    let ratio = length as f64 / new_length as f64;
    (0..new_length)
        .map(|index| {
            let (start, end) = (index as f64 * ratio, (index + 1) as f64 * ratio);
            (start as usize..(end.ceil() as usize).min(length))
                .map(|at| {
                    let covered = end.min((at + 1) as f64) - start.max(at as f64);
                    (at, (covered / ratio) as f32)
                })
                .collect()
        })
        .collect()
}

fn native_format() -> gdk::MemoryFormat {
    if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    }
}
