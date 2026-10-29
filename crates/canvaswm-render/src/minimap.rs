//! Minimap overlay (bottom-right): every window plus the current viewport,
//! scaled to fit. Clicking or dragging on it moves the camera.
//!
//! [`layout`] is shared with input handling so a click maps back to the
//! exact canvas point that is drawn there.

use canvaswm_canvas::Viewport;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{
    decorations::{rounded_rect, DecorationShaders, RectStyle},
    element::CanvasRenderElement,
    stable_key,
};

pub const WIDTH: i32 = 220;
pub const HEIGHT: i32 = 150;
pub const MARGIN: i32 = 16;
/// Canvas-space padding around everything shown.
const BBOX_PADDING: f64 = 200.0;
/// Inner padding of the minimap panel.
const INSET: f64 = 10.0;
const MIN_RECT_PX: i32 = 3;

const BG: [f32; 4] = [0.08, 0.08, 0.11, 0.88];
const BG_STROKE: [f32; 4] = [1.0, 1.0, 1.0, 0.08];
const WINDOW: [f32; 4] = [0.42, 0.44, 0.56, 0.85];
const WINDOW_FOCUSED: [f32; 4] = [0.55, 0.62, 1.0, 0.95];
const VIEWPORT: [f32; 4] = [1.0, 1.0, 1.0, 0.55];

/// A window rect in canvas coordinates.
pub struct MinimapWindow {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub focused: bool,
}

/// Placement of the minimap and its canvas↔screen mapping.
#[derive(Debug, Clone, Copy)]
pub struct MinimapLayout {
    pub rect: Rectangle<i32, Logical>,
    origin_x: f64,
    origin_y: f64,
    min_x: f64,
    min_y: f64,
    scale: f64,
}

impl MinimapLayout {
    pub fn to_screen(&self, cx: f64, cy: f64) -> (f64, f64) {
        (
            self.origin_x + (cx - self.min_x) * self.scale,
            self.origin_y + (cy - self.min_y) * self.scale,
        )
    }

    pub fn to_canvas(&self, sx: f64, sy: f64) -> (f64, f64) {
        (
            (sx - self.origin_x) / self.scale + self.min_x,
            (sy - self.origin_y) / self.scale + self.min_y,
        )
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        let r = self.rect;
        x >= r.loc.x as f64
            && y >= r.loc.y as f64
            && x < (r.loc.x + r.size.w) as f64
            && y < (r.loc.y + r.size.h) as f64
    }
}

/// Compute the minimap layout; `None` when there are no windows.
pub fn layout(
    viewport: &Viewport,
    screen: (i32, i32),
    windows: &[MinimapWindow],
) -> Option<MinimapLayout> {
    if windows.is_empty() {
        return None;
    }
    let (cam_x, cam_y, vis_w, vis_h) = viewport.visible_rect();
    let (mut min_x, mut min_y) = (cam_x, cam_y);
    let (mut max_x, mut max_y) = (cam_x + vis_w, cam_y + vis_h);
    for w in windows {
        min_x = min_x.min(w.x);
        min_y = min_y.min(w.y);
        max_x = max_x.max(w.x + w.w);
        max_y = max_y.max(w.y + w.h);
    }
    min_x -= BBOX_PADDING;
    min_y -= BBOX_PADDING;
    max_x += BBOX_PADDING;
    max_y += BBOX_PADDING;

    let inner_w = WIDTH as f64 - INSET * 2.0;
    let inner_h = HEIGHT as f64 - INSET * 2.0;
    let scale = (inner_w / (max_x - min_x)).min(inner_h / (max_y - min_y));
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }

    let rect = Rectangle::new(
        Point::from((screen.0 - WIDTH - MARGIN, screen.1 - HEIGHT - MARGIN)),
        Size::from((WIDTH, HEIGHT)),
    );
    // Centre the content inside the panel.
    let origin_x = rect.loc.x as f64 + INSET + (inner_w - (max_x - min_x) * scale) / 2.0;
    let origin_y = rect.loc.y as f64 + INSET + (inner_h - (max_y - min_y) * scale) / 2.0;
    Some(MinimapLayout {
        rect,
        origin_x,
        origin_y,
        min_x,
        min_y,
        scale,
    })
}

/// Minimap elements, front-to-back.
pub fn minimap_elements(
    shaders: &DecorationShaders,
    viewport: &Viewport,
    layout: &MinimapLayout,
    windows: &[MinimapWindow],
) -> Vec<CanvasRenderElement> {
    let mut out = Vec::with_capacity(windows.len() + 2);
    let rect_of = |x: f64, y: f64, w: f64, h: f64| -> Rectangle<i32, Logical> {
        let (sx, sy) = layout.to_screen(x, y);
        let sw = ((w * layout.scale).round() as i32).max(MIN_RECT_PX);
        let sh = ((h * layout.scale).round() as i32).max(MIN_RECT_PX);
        Rectangle::new(Point::from((sx.round() as i32, sy.round() as i32)), Size::from((sw, sh)))
    };

    // Viewport indicator (outline only) on top.
    let (cam_x, cam_y, vis_w, vis_h) = viewport.visible_rect();
    out.push(rounded_rect(
        shaders,
        stable_key!(),
        rect_of(cam_x, cam_y, vis_w, vis_h),
        RectStyle {
            radius: 3.0,
            fill: [0.0; 4],
            stroke: VIEWPORT,
            stroke_width: 1.5,
        },
    ));

    // Windows, topmost first.
    for (i, w) in windows.iter().enumerate().rev() {
        out.push(rounded_rect(
            shaders,
            stable_key!(i),
            rect_of(w.x, w.y, w.w, w.h),
            RectStyle {
                radius: 2.0,
                fill: if w.focused { WINDOW_FOCUSED } else { WINDOW },
                stroke: [0.0; 4],
                stroke_width: 0.0,
            },
        ));
    }

    out.push(rounded_rect(
        shaders,
        stable_key!(),
        layout.rect,
        RectStyle {
            radius: 12.0,
            fill: BG,
            stroke: BG_STROKE,
            stroke_width: 1.0,
        },
    ));
    out
}
