use gtk::prelude::*;
use gtk::{gdk, glib};

const MAX_WIDTH: usize = 360;
const MAX_HEIGHT: usize = 96;
const BYTES_PER_PIXEL: usize = 4;
const MAX_PIXELS: u64 = 100_000_000;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const PNG_WIDTH_OFFSET: usize = 16;
const PNG_HEIGHT_OFFSET: usize = 20;

pub struct Thumbnail {
    pub png: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

impl Thumbnail {
    pub fn new(image: &[u8]) -> Option<Thumbnail> {
        // A few bytes of PNG can expand to gigabytes, so check before decoding.
        if png_pixels(image).is_some_and(|pixels| pixels > MAX_PIXELS) {
            return None;
        }
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from(image)).ok()?;
        let (width, height) = (texture.width(), texture.height());
        Some(Thumbnail {
            png: shrink(&texture).save_to_png_bytes().to_vec(),
            width,
            height,
        })
    }
}

fn png_pixels(image: &[u8]) -> Option<u64> {
    let read = |offset: usize| {
        let bytes = image.get(offset..offset + 4)?;
        Some(u64::from(u32::from_be_bytes(bytes.try_into().ok()?)))
    };
    if !image.starts_with(PNG_SIGNATURE) {
        return None;
    }
    Some(read(PNG_WIDTH_OFFSET)? * read(PNG_HEIGHT_OFFSET)?)
}

/// Averages each block of source pixels into one. `Texture::download` returns
/// premultiplied alpha, so channels can be averaged independently.
fn shrink(texture: &gdk::Texture) -> gdk::Texture {
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let scale = (width as f64 / MAX_WIDTH as f64)
        .max(height as f64 / MAX_HEIGHT as f64)
        .max(1.0);
    if scale == 1.0 {
        return texture.clone();
    }
    let source_stride = width * BYTES_PER_PIXEL;
    let mut source = vec![0u8; source_stride * height];
    texture.download(&mut source, source_stride);

    let new_width = ((width as f64 / scale) as usize).max(1);
    let new_height = ((height as f64 / scale) as usize).max(1);
    let mut target = Vec::with_capacity(new_width * new_height * BYTES_PER_PIXEL);
    for y in 0..new_height {
        let rows = y * height / new_height..(y + 1) * height / new_height;
        for x in 0..new_width {
            let columns = x * width / new_width..(x + 1) * width / new_width;
            let mut sum = [0usize; BYTES_PER_PIXEL];
            for row in rows.clone() {
                let start = row * source_stride;
                let block = &source[start + columns.start * BYTES_PER_PIXEL
                    ..start + columns.end * BYTES_PER_PIXEL];
                for pixel in block.as_chunks::<BYTES_PER_PIXEL>().0 {
                    for (total, channel) in sum.iter_mut().zip(pixel) {
                        *total += usize::from(*channel);
                    }
                }
            }
            let count = rows.len() * columns.len();
            target.extend(sum.map(|total| (total / count) as u8));
        }
    }
    gdk::MemoryTexture::new(
        new_width as i32,
        new_height as i32,
        native_format(),
        &glib::Bytes::from_owned(target),
        new_width * BYTES_PER_PIXEL,
    )
    .upcast()
}

fn native_format() -> gdk::MemoryFormat {
    if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    }
}
