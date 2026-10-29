//! Window decorations (shadow, border ring, optional SSD title bar) and a
//! general rounded-rectangle primitive used by the dock and minimap.
//!
//! Everything is drawn with small GLSL pixel shaders. Window content itself
//! is rounded by [`crate::clip`]; the elements here sit *behind* it.

use smithay::{
    backend::renderer::{
        element::Kind,
        gles::{GlesPixelProgram, GlesRenderer, Uniform, UniformName, UniformType},
    },
    utils::{Logical, Point, Rectangle, Size},
};

use crate::element::CanvasRenderElement;

// ---------------------------------------------------------------------------
// Style constants
// ---------------------------------------------------------------------------

/// Shadow colour/opacity — deliberately light ("slight shadow").
const SHADOW_FOCUSED: [f32; 4] = [0.0, 0.0, 0.0, 0.32];
const SHADOW_UNFOCUSED: [f32; 4] = [0.0, 0.0, 0.0, 0.20];
/// Shadows sit a little lower than the window for a sense of light from above.
const SHADOW_OFFSET_Y: f64 = 4.0;

// ---------------------------------------------------------------------------
// Shaders
// ---------------------------------------------------------------------------

const SDF: &str = r#"
float roundedBoxSDF(vec2 p, vec2 b, float r) {
    vec2 d = abs(p) - b + vec2(r);
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - r;
}
"#;

/// Soft drop shadow around a rounded rect (window size + spread).
const SHADOW_SHADER: &str = r#"
precision mediump float;
varying vec2 v_coords;
uniform float alpha;
uniform vec4 u_shadow_color;
uniform float u_radius;
uniform vec2 u_window_size;
uniform float u_spread;
//_SDF_
void main() {
    vec2 size = u_window_size + u_spread * 2.0;
    vec2 p = (v_coords - 0.5) * size;
    float d = roundedBoxSDF(p, u_window_size * 0.5, u_radius);
    // Fade from the window edge outwards; nothing under the window itself.
    float t = clamp(d / u_spread, 0.0, 1.0);
    float shadow = step(0.0, d) * (1.0 - t) * (1.0 - t);
    float a = u_shadow_color.a * shadow * alpha;
    gl_FragColor = vec4(u_shadow_color.rgb * a, a);
}
"#;

/// Ring of `u_border_width` px inside a rounded rect of `u_size`.
const BORDER_SHADER: &str = r#"
precision mediump float;
varying vec2 v_coords;
uniform float alpha;
uniform vec4 u_color;
uniform float u_radius;
uniform float u_border_width;
uniform vec2 u_size;
//_SDF_
void main() {
    vec2 p = (v_coords - 0.5) * u_size;
    vec2 halfSize = u_size * 0.5;
    float outer = roundedBoxSDF(p, halfSize, u_radius);
    float inner = roundedBoxSDF(p, halfSize - vec2(u_border_width),
                                max(u_radius - u_border_width, 0.0));
    float ring = (1.0 - smoothstep(-0.5, 0.5, outer)) * smoothstep(-0.5, 0.5, inner);
    float a = u_color.a * ring * alpha;
    gl_FragColor = vec4(u_color.rgb * a, a);
}
"#;

/// SSD title bar: rounded on top only.
const TITLE_BAR_SHADER: &str = r#"
precision mediump float;
varying vec2 v_coords;
uniform float alpha;
uniform vec4 u_color;
uniform float u_radius;
uniform vec2 u_size;
//_SDF_
void main() {
    // Extend the box downwards so only the top corners are rounded.
    vec2 size = vec2(u_size.x, u_size.y + u_radius * 2.0);
    vec2 p = (v_coords - 0.5) * u_size + vec2(0.0, u_radius);
    float d = roundedBoxSDF(p, size * 0.5, u_radius);
    float a = u_color.a * (1.0 - smoothstep(-0.5, 0.5, d)) * alpha;
    gl_FragColor = vec4(u_color.rgb * a, a);
}
"#;

/// Filled rounded rect with an optional inner stroke.
const ROUNDED_RECT_SHADER: &str = r#"
precision mediump float;
varying vec2 v_coords;
uniform float alpha;
uniform vec2 u_size;
uniform float u_radius;
uniform vec4 u_fill;
uniform vec4 u_stroke;
uniform float u_stroke_width;
//_SDF_
void main() {
    vec2 p = (v_coords - 0.5) * u_size;
    vec2 halfSize = u_size * 0.5;
    float d = roundedBoxSDF(p, halfSize, u_radius);
    float cover = 1.0 - smoothstep(-0.5, 0.5, d);
    float s = 0.0;
    if (u_stroke_width > 0.0) {
        float inner = roundedBoxSDF(p, halfSize - vec2(u_stroke_width),
                                    max(u_radius - u_stroke_width, 0.0));
        s = smoothstep(-0.5, 0.5, inner);
    }
    vec4 fill = vec4(u_fill.rgb * u_fill.a, u_fill.a);
    vec4 stroke = vec4(u_stroke.rgb * u_stroke.a, u_stroke.a);
    gl_FragColor = mix(fill, stroke, s) * cover * alpha;
}
"#;

fn with_sdf(src: &str) -> String {
    src.replace("//_SDF_", SDF)
}

/// Compiled shader programs.
pub struct DecorationShaders {
    pub shadow: GlesPixelProgram,
    pub border: GlesPixelProgram,
    pub title_bar: GlesPixelProgram,
    pub rounded_rect: GlesPixelProgram,
}

impl DecorationShaders {
    /// Compile all decoration shaders. Call once per renderer.
    pub fn compile(renderer: &mut GlesRenderer) -> Result<Self, String> {
        let mut compile = |name: &str, src: &str, uniforms: &[UniformName<'_>]| {
            renderer
                .compile_custom_pixel_shader(with_sdf(src), uniforms)
                .map_err(|e| format!("{name} shader: {e:?}"))
        };
        Ok(Self {
            shadow: compile(
                "shadow",
                SHADOW_SHADER,
                &[
                    UniformName::new("u_shadow_color", UniformType::_4f),
                    UniformName::new("u_radius", UniformType::_1f),
                    UniformName::new("u_window_size", UniformType::_2f),
                    UniformName::new("u_spread", UniformType::_1f),
                ],
            )?,
            border: compile(
                "border",
                BORDER_SHADER,
                &[
                    UniformName::new("u_color", UniformType::_4f),
                    UniformName::new("u_radius", UniformType::_1f),
                    UniformName::new("u_border_width", UniformType::_1f),
                    UniformName::new("u_size", UniformType::_2f),
                ],
            )?,
            title_bar: compile(
                "title bar",
                TITLE_BAR_SHADER,
                &[
                    UniformName::new("u_color", UniformType::_4f),
                    UniformName::new("u_radius", UniformType::_1f),
                    UniformName::new("u_size", UniformType::_2f),
                ],
            )?,
            rounded_rect: compile(
                "rounded rect",
                ROUNDED_RECT_SHADER,
                &[
                    UniformName::new("u_size", UniformType::_2f),
                    UniformName::new("u_radius", UniformType::_1f),
                    UniformName::new("u_fill", UniformType::_4f),
                    UniformName::new("u_stroke", UniformType::_4f),
                    UniformName::new("u_stroke_width", UniformType::_1f),
                ],
            )?,
        })
    }
}

/// Style for [`rounded_rect`].
#[derive(Debug, Clone, Copy)]
pub struct RectStyle {
    pub radius: f32,
    pub fill: [f32; 4],
    pub stroke: [f32; 4],
    pub stroke_width: f32,
}

/// A filled/stroked rounded rectangle in screen pixels.
pub fn rounded_rect(
    shaders: &DecorationShaders,
    key: crate::stable::Key,
    rect: Rectangle<i32, Logical>,
    style: RectStyle,
) -> CanvasRenderElement {
    let radius = style
        .radius
        .min(rect.size.w as f32 / 2.0)
        .min(rect.size.h as f32 / 2.0)
        .max(0.0);
    CanvasRenderElement::Shader(crate::stable::shader(
        key,
        &shaders.rounded_rect,
        rect,
        1.0,
        vec![
            Uniform::new("u_size", [rect.size.w as f32, rect.size.h as f32]),
            Uniform::new("u_radius", radius),
            Uniform::new("u_fill", style.fill),
            Uniform::new("u_stroke", style.stroke),
            Uniform::new("u_stroke_width", style.stroke_width),
        ],
        Kind::Unspecified,
    ))
}

// ---------------------------------------------------------------------------
// Window decorations
// ---------------------------------------------------------------------------

/// Backend-agnostic description of a visible window for decoration rendering.
pub struct WindowInfo {
    /// Stable per-window id (keeps element identities across frames).
    pub key: u64,
    /// Window geometry on screen (output pixels, top-left origin).
    pub screen_x: f64,
    pub screen_y: f64,
    pub screen_w: f64,
    pub screen_h: f64,
    /// Whether this window currently has keyboard focus.
    pub focused: bool,
}

/// Decoration configuration extracted from the global config.
#[derive(Clone)]
pub struct DecorationParams {
    pub shadow_enabled: bool,
    /// Shadow spread in canvas pixels.
    pub shadow_radius: f32,
    /// Corner radius in canvas pixels.
    pub corner_radius: f32,
    /// Border width in screen pixels (stays crisp at any zoom).
    pub border_width: f32,
    pub ssd_mode: bool,
    pub title_height: i32,
    pub focused_color: [f32; 4],
    pub unfocused_color: [f32; 4],
    pub title_bar_color: [f32; 4],
}

impl DecorationParams {
    /// Corner radius on screen at `zoom`.
    pub fn screen_radius(&self, zoom: f64) -> f32 {
        (self.corner_radius as f64 * zoom) as f32
    }
}

/// Decorations for one window, front-to-back (title bar, border, shadow).
/// They are meant to be placed directly *behind* that window's content.
pub fn window_decorations(
    shaders: &DecorationShaders,
    win: &WindowInfo,
    params: &DecorationParams,
    zoom: f64,
) -> Vec<CanvasRenderElement> {
    let mut out = Vec::with_capacity(3);
    let radius = params.screen_radius(zoom);
    let k = win.key as i64;

    let (x, y) = (win.screen_x.round() as i32, win.screen_y.round() as i32);
    let (w, h) = (win.screen_w.round() as i32, win.screen_h.round() as i32);
    if w <= 0 || h <= 0 {
        return out;
    }

    // Title bar (SSD only, sits above the content rect).
    let th = if params.ssd_mode {
        (params.title_height as f64 * zoom).round() as i32
    } else {
        0
    };
    if th > 0 {
        let area = Rectangle::new(Point::from((x, y - th)), Size::from((w, th)));
        out.push(CanvasRenderElement::Shader(crate::stable::shader(
            crate::stable_key!(k),
            &shaders.title_bar,
            area,
            1.0,
            vec![
                Uniform::new("u_color", params.title_bar_color),
                Uniform::new("u_radius", radius),
                Uniform::new("u_size", [w as f32, th as f32]),
            ],
            Kind::Unspecified,
        )));
    }

    // Border ring just outside the window (and title bar).
    let bw = params.border_width.max(0.0).round() as i32;
    if bw > 0 {
        let area: Rectangle<i32, Logical> = Rectangle::new(
            Point::from((x - bw, y - th - bw)),
            Size::from((w + bw * 2, h + th + bw * 2)),
        );
        let color = if win.focused {
            params.focused_color
        } else {
            params.unfocused_color
        };
        out.push(CanvasRenderElement::Shader(crate::stable::shader(
            crate::stable_key!(k),
            &shaders.border,
            area,
            1.0,
            vec![
                Uniform::new("u_color", color),
                Uniform::new("u_radius", radius + bw as f32),
                Uniform::new("u_border_width", bw as f32),
                Uniform::new("u_size", [area.size.w as f32, area.size.h as f32]),
            ],
            Kind::Unspecified,
        )));
    }

    // Soft shadow.
    if params.shadow_enabled {
        let spread = (params.shadow_radius as f64 * zoom).max(4.0) as i32;
        let off = (SHADOW_OFFSET_Y * zoom).round() as i32;
        let (sw, sh) = (w + bw * 2, h + th + bw * 2);
        let area = Rectangle::new(
            Point::from((x - bw - spread, y - th - bw - spread + off)),
            Size::from((sw + spread * 2, sh + spread * 2)),
        );
        let color = if win.focused {
            SHADOW_FOCUSED
        } else {
            SHADOW_UNFOCUSED
        };
        out.push(CanvasRenderElement::Shader(crate::stable::shader(
            crate::stable_key!(k),
            &shaders.shadow,
            area,
            1.0,
            vec![
                Uniform::new("u_shadow_color", color),
                Uniform::new("u_radius", radius + bw as f32),
                Uniform::new("u_window_size", [sw as f32, sh as f32]),
                Uniform::new("u_spread", spread as f32),
            ],
            Kind::Unspecified,
        )));
    }
    out
}
