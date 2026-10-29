//! Minimal 5x7 bitmap font for on-screen labels (dock counter, app initials).
//!
//! Text is rasterised once into a [`MemoryRenderBuffer`] and cached, so a
//! label keeps the same buffer (and render-element id) across frames.

use std::{cell::RefCell, collections::HashMap};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}, Kind},
            gles::GlesRenderer,
        },
    },
    utils::{Physical, Point, Transform},
};

pub const GLYPH_W: i32 = 5;
pub const GLYPH_H: i32 = 7;
/// Horizontal gap between glyphs, in font pixels.
const SPACING: i32 = 1;

/// Rows of a glyph, MSB = leftmost of 5 columns.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        ' ' => [0; 7],
        _ => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04], // '?'
    }
}

/// Size in screen pixels of `text` drawn at integer `scale`.
pub fn text_size(text: &str, scale: i32) -> (i32, i32) {
    let n = text.chars().count() as i32;
    if n == 0 {
        return (0, 0);
    }
    ((n * (GLYPH_W + SPACING) - SPACING) * scale, GLYPH_H * scale)
}

fn rasterize(text: &str, scale: i32, color: [f32; 4]) -> MemoryRenderBuffer {
    let (w, h) = text_size(text, scale);
    let (w, h) = (w.max(1), h.max(1));
    let mut px = vec![0u8; (w * h * 4) as usize];
    // Premultiplied ARGB8888, little-endian byte order B, G, R, A.
    let a = color[3];
    let pm = [
        (color[2] * a * 255.0) as u8,
        (color[1] * a * 255.0) as u8,
        (color[0] * a * 255.0) as u8,
        (a * 255.0) as u8,
    ];
    for (i, c) in text.chars().enumerate() {
        let rows = glyph(c);
        let ox = i as i32 * (GLYPH_W + SPACING) * scale;
        for (ry, row) in rows.iter().enumerate() {
            for rx in 0..GLYPH_W {
                if row & (0x10 >> rx) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = ox + rx * scale + dx;
                        let y = ry as i32 * scale + dy;
                        let idx = ((y * w + x) * 4) as usize;
                        px[idx..idx + 4].copy_from_slice(&pm);
                    }
                }
            }
        }
    }
    MemoryRenderBuffer::from_slice(&px, Fourcc::Argb8888, (w, h), 1, Transform::Normal, None)
}

type CacheKey = (String, i32, [u32; 4]);

thread_local! {
    static CACHE: RefCell<HashMap<CacheKey, (MemoryRenderBuffer, bool)>> = RefCell::new(HashMap::new());
}

/// Render element for `text` with its top-left at `loc` (screen pixels).
pub fn text_element(
    renderer: &mut GlesRenderer,
    text: &str,
    scale: i32,
    color: [f32; 4],
    loc: Point<i32, Physical>,
) -> Option<MemoryRenderBufferRenderElement<GlesRenderer>> {
    let key = (text.to_string(), scale, color.map(f32::to_bits));
    let buffer = CACHE.with_borrow_mut(|c| {
        let e = c
            .entry(key)
            .or_insert_with(|| (rasterize(text, scale, color), true));
        e.1 = true;
        e.0.clone()
    });
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        loc.to_f64(),
        &buffer,
        None,
        None,
        None,
        Kind::Unspecified,
    )
    .ok()
}

/// Drop labels not drawn since the previous call.
pub fn end_frame() {
    CACHE.with_borrow_mut(|c| c.retain(|_, e| std::mem::take(&mut e.1)));
}
