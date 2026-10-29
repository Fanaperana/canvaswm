//! Left-side dock: an app counter on top and one tile per open window.
//!
//! [`layout`] is shared by rendering and input hit-testing so both always
//! agree on where things are.

use smithay::{
    backend::renderer::{element::Kind, gles::GlesRenderer},
    utils::{Logical, Physical, Point, Rectangle, Size},
};

use crate::{
    decorations::{rounded_rect, DecorationShaders, RectStyle},
    element::CanvasRenderElement,
    font, stable_key,
};

/// Gap between dock and screen edge.
pub const MARGIN: i32 = 12;
/// Dock width.
pub const WIDTH: i32 = 64;
const PAD: i32 = 10;
const TILE: i32 = 44;
const GAP: i32 = 8;
const HEADER_H: i32 = 52;
const COUNT_SCALE: i32 = 4;
const LETTER_SCALE: i32 = 3;

const DOCK_FILL: [f32; 4] = [0.10, 0.10, 0.13, 0.90];
const DOCK_STROKE: [f32; 4] = [1.0, 1.0, 1.0, 0.08];
const TEXT: [f32; 4] = [0.93, 0.93, 0.96, 1.0];
const TEXT_DIM: [f32; 4] = [0.60, 0.62, 0.70, 1.0];
const ACCENT: [f32; 4] = [0.55, 0.62, 1.0, 1.0];
const DIVIDER: [f32; 4] = [1.0, 1.0, 1.0, 0.08];

/// One dock tile.
pub struct DockEntry {
    /// Letter shown on the tile (usually the app's initial).
    pub label: char,
    /// Seed for the tile colour (e.g. a hash of the app id).
    pub color_seed: u64,
    pub focused: bool,
}

/// Screen-space layout of the dock.
#[derive(Debug, Clone)]
pub struct DockLayout {
    pub rect: Rectangle<i32, Logical>,
    pub header: Rectangle<i32, Logical>,
    /// Tile rects; tile `i` represents window `i`.
    pub tiles: Vec<Rectangle<i32, Logical>>,
    /// Extra "+N" tile when not every window fits.
    pub overflow: Option<(Rectangle<i32, Logical>, usize)>,
}

/// What a point on the dock refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockHit {
    Background,
    Tile(usize),
}

pub fn layout(screen: (i32, i32), count: usize) -> DockLayout {
    let avail = screen.1 - MARGIN * 2 - PAD * 2 - HEADER_H;
    let fit = ((avail + GAP) / (TILE + GAP)).max(0) as usize;
    let (shown, overflow) = if count > fit && fit > 0 {
        (fit - 1, count - (fit - 1))
    } else {
        (count.min(fit), 0)
    };
    let slots = shown + usize::from(overflow > 0);
    let tiles_h = if slots > 0 {
        slots as i32 * (TILE + GAP) - GAP + PAD
    } else {
        0
    };
    let h = PAD + HEADER_H + tiles_h + PAD / 2;
    let x = MARGIN;
    let y = ((screen.1 - h) / 2).max(MARGIN);
    let rect = Rectangle::new(Point::from((x, y)), Size::from((WIDTH, h)));
    let header = Rectangle::new(Point::from((x, y + PAD)), Size::from((WIDTH, HEADER_H)));

    let tile_x = x + (WIDTH - TILE) / 2;
    let tile_y = |i: usize| y + PAD + HEADER_H + PAD + i as i32 * (TILE + GAP);
    let tiles = (0..shown)
        .map(|i| Rectangle::new(Point::from((tile_x, tile_y(i))), Size::from((TILE, TILE))))
        .collect();
    let overflow = (overflow > 0).then(|| {
        (
            Rectangle::new(Point::from((tile_x, tile_y(shown))), Size::from((TILE, TILE))),
            overflow,
        )
    });
    DockLayout {
        rect,
        header,
        tiles,
        overflow,
    }
}

pub fn hit(layout: &DockLayout, x: f64, y: f64) -> Option<DockHit> {
    let inside = |r: &Rectangle<i32, Logical>| {
        x >= r.loc.x as f64
            && y >= r.loc.y as f64
            && x < (r.loc.x + r.size.w) as f64
            && y < (r.loc.y + r.size.h) as f64
    };
    if !inside(&layout.rect) {
        return None;
    }
    Some(
        layout
            .tiles
            .iter()
            .position(inside)
            .map_or(DockHit::Background, DockHit::Tile),
    )
}

/// Muted, readable tile colour derived from a seed.
fn tile_color(seed: u64) -> [f32; 4] {
    let h = (seed % 360) as f32 / 60.0;
    let (s, v) = (0.42, 0.52);
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m, 1.0]
}

fn centered_text(
    renderer: &mut GlesRenderer,
    text: &str,
    scale: i32,
    color: [f32; 4],
    cx: i32,
    y: i32,
) -> Option<CanvasRenderElement> {
    let (w, _) = font::text_size(text, scale);
    font::text_element(renderer, text, scale, color, Point::<i32, Physical>::from((cx - w / 2, y)))
        .map(CanvasRenderElement::from)
}

/// Dock elements, front-to-back.
pub fn dock_elements(
    renderer: &mut GlesRenderer,
    shaders: &DecorationShaders,
    layout: &DockLayout,
    entries: &[DockEntry],
) -> Vec<CanvasRenderElement> {
    let mut front = Vec::new(); // text + indicators
    let mut tiles = Vec::new();
    let cx = layout.rect.loc.x + layout.rect.size.w / 2;

    // Header: big app count with a small caption.
    let count = entries.len().to_string();
    let hy = layout.header.loc.y;
    front.extend(centered_text(renderer, &count, COUNT_SCALE, TEXT, cx, hy + 4));
    let caption = if entries.len() == 1 { "APP" } else { "APPS" };
    front.extend(centered_text(
        renderer,
        caption,
        1,
        TEXT_DIM,
        cx,
        hy + 4 + font::GLYPH_H * COUNT_SCALE + 6,
    ));

    // Divider under the header.
    let div_y = hy + HEADER_H + PAD / 2;
    front.push(
        crate::stable::solid(
            stable_key!(),
            Rectangle::<i32, Physical>::new(
                Point::from((layout.rect.loc.x + PAD, div_y)),
                Size::from((WIDTH - PAD * 2, 1)),
            ),
            DIVIDER,
            Kind::Unspecified,
        )
        .into(),
    );

    for (i, (rect, entry)) in layout.tiles.iter().zip(entries).enumerate() {
        let label = entry.label.to_string();
        let (_, lh) = font::text_size(&label, LETTER_SCALE);
        front.extend(centered_text(
            renderer,
            &label,
            LETTER_SCALE,
            TEXT,
            rect.loc.x + rect.size.w / 2,
            rect.loc.y + (rect.size.h - lh) / 2,
        ));
        if entry.focused {
            // Indicator pill on the dock's left edge.
            front.push(rounded_rect(
                shaders,
                stable_key!(),
                Rectangle::new(
                    Point::from((layout.rect.loc.x + 2, rect.loc.y + 12)),
                    Size::from((3, rect.size.h - 24)),
                ),
                RectStyle {
                    radius: 1.5,
                    fill: ACCENT,
                    stroke: ACCENT,
                    stroke_width: 0.0,
                },
            ));
        }
        tiles.push(rounded_rect(
            shaders,
            stable_key!(i),
            *rect,
            RectStyle {
                radius: 11.0,
                fill: tile_color(entry.color_seed),
                stroke: if entry.focused {
                    ACCENT
                } else {
                    [1.0, 1.0, 1.0, 0.10]
                },
                stroke_width: if entry.focused { 2.0 } else { 1.0 },
            },
        ));
    }

    if let Some((rect, n)) = layout.overflow {
        let label = format!("+{n}");
        let (_, lh) = font::text_size(&label, 2);
        front.extend(centered_text(
            renderer,
            &label,
            2,
            TEXT_DIM,
            rect.loc.x + rect.size.w / 2,
            rect.loc.y + (rect.size.h - lh) / 2,
        ));
        tiles.push(rounded_rect(
            shaders,
            stable_key!(),
            rect,
            RectStyle {
                radius: 11.0,
                fill: [1.0, 1.0, 1.0, 0.05],
                stroke: [1.0, 1.0, 1.0, 0.10],
                stroke_width: 1.0,
            },
        ));
    }

    let mut out = front;
    out.extend(tiles);
    out.push(rounded_rect(
        shaders,
        stable_key!(),
        layout.rect,
        RectStyle {
            radius: 16.0,
            fill: DOCK_FILL,
            stroke: DOCK_STROKE,
            stroke_width: 1.0,
        },
    ));
    out
}
