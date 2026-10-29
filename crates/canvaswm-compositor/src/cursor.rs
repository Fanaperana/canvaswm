//! Built-in software cursor.
//!
//! On DRM there is no host compositor drawing a pointer for us, so we
//! rasterise a classic arrow once at startup. Clients that set their own
//! cursor surface (wl_pointer.set_cursor) override this.

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::Transform,
};

const SIZE: i32 = 24;

/// Hotspot of the default arrow, in pixels from its top-left corner.
pub const DEFAULT_HOTSPOT: (i32, i32) = (1, 1);

/// Arrow outline in a 12x19 design grid (scaled to [`SIZE`]).
const ARROW: &[(f32, f32)] = &[
    (0.0, 0.0),
    (0.0, 16.0),
    (4.0, 12.5),
    (7.0, 19.0),
    (9.5, 18.0),
    (6.5, 11.5),
    (11.5, 11.5),
];

fn inside(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut hit = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            hit = !hit;
        }
        j = i;
    }
    hit
}

/// Rasterise the default arrow: white fill, 1px dark outline.
pub fn default_cursor_buffer() -> MemoryRenderBuffer {
    let scale = SIZE as f32 / 20.0;
    let shape: Vec<(f32, f32)> = ARROW.iter().map(|&(x, y)| (x * scale, y * scale)).collect();
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];

    const T: f32 = 1.2; // outline thickness in px
    for y in 0..SIZE {
        for x in 0..SIZE {
            // 2x2 supersampling: a sample deep inside the arrow is white
            // fill, a sample near its edge is dark outline.
            let (mut white, mut covered) = (0u32, 0u32);
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (fx, fy) = (x as f32 + sx, y as f32 + sy);
                if !inside(&shape, fx, fy) {
                    continue;
                }
                covered += 1;
                let deep = [(T, 0.0), (-T, 0.0), (0.0, T), (0.0, -T)]
                    .iter()
                    .all(|(dx, dy)| inside(&shape, fx + dx, fy + dy));
                if deep {
                    white += 1;
                }
            }
            // Premultiplied ARGB8888, stored little-endian as B, G, R, A.
            let i = ((y * SIZE + x) * 4) as usize;
            let c = (white * 255 / 4) as u8;
            px[i..i + 4].copy_from_slice(&[c, c, c, (covered * 255 / 4) as u8]);
        }
    }

    MemoryRenderBuffer::from_slice(&px, Fourcc::Argb8888, (SIZE, SIZE), 1, Transform::Normal, None)
}
