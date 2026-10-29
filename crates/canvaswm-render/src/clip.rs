//! Rounded-corner clipping for window contents.
//!
//! Instead of painting background-coloured triangles over window corners
//! (which breaks as soon as a window overlaps the dot grid or another
//! window), we draw each window surface through a custom texture shader that
//! fades out pixels lying in the rounded-off corners of the window rect.
//! Pixels outside the window rect (popups, menus) are left untouched.
//!
//! Opaque handling matters: clients that declare an opaque region (most
//! terminals) don't keep their alpha bytes meaningful, and other compositors
//! never blend them. So we keep reporting their opaque region (minus the
//! four corner squares, which must blend) and force alpha to 1 inside fully
//! opaque windows.

use smithay::{
    backend::renderer::{
        element::{
            surface::WaylandSurfaceRenderElement, utils::RescaleRenderElement, Element, Id, Kind,
            RenderElement, UnderlyingStorage,
        },
        gles::{
            GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform, UniformName, UniformType,
        },
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform},
};

const CLIP_SHADER: &str = r#"
#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// Window rect in output pixels, top-left origin: x, y, w, h.
uniform vec4 u_rect;
uniform float u_radius;
// Framebuffer height when GL's y axis points up relative to the output
// (nested/winit); 0.0 when rows already run top-down (DRM).
uniform float u_flip_height;
// 1.0 when the surface declared itself fully opaque.
uniform float u_opaque;

void main() {
    vec4 color = texture2D(tex, v_coords);

#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif

    vec2 pos = gl_FragCoord.xy;
    if (u_flip_height > 0.0) {
        pos.y = u_flip_height - pos.y;
    }
    vec2 rel = pos - u_rect.xy;
    if (rel.x >= 0.0 && rel.y >= 0.0 && rel.x <= u_rect.z && rel.y <= u_rect.w) {
        if (u_opaque > 0.5) {
            color = vec4(color.rgb, 1.0);
        }
        vec2 c = clamp(rel, vec2(u_radius), u_rect.zw - vec2(u_radius));
        float d = length(rel - c);
        color *= 1.0 - smoothstep(u_radius - 0.75, u_radius + 0.25, d);
    }
    color *= alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
"#;

/// Compile the clip shader. Call once per renderer.
pub fn compile(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    renderer.compile_custom_texture_shader(
        CLIP_SHADER,
        &[
            UniformName::new("u_rect", UniformType::_4f),
            UniformName::new("u_radius", UniformType::_1f),
            UniformName::new("u_flip_height", UniformType::_1f),
            UniformName::new("u_opaque", UniformType::_1f),
        ],
    )
}

type Inner = RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>;

/// A window surface element drawn with rounded corners.
pub struct ClippedSurface {
    inner: Inner,
    program: GlesTexProgram,
    uniforms: Vec<Uniform<'static>>,
    rect: Rectangle<f64, Physical>,
    radius: f32,
}

impl ClippedSurface {
    /// `rect` is the window's geometry on screen (output pixels, top-left
    /// origin); `flip_height` is the output height for y-up framebuffers
    /// (nested backend) and 0 otherwise.
    pub fn new(
        inner: Inner,
        program: GlesTexProgram,
        rect: Rectangle<f64, Physical>,
        radius: f32,
        flip_height: f32,
    ) -> Self {
        // "Fully opaque" = one opaque rect covering (almost) the whole surface.
        let scale = Scale::from(1.0);
        let geo = inner.geometry(scale);
        let area = |r: &Rectangle<i32, Physical>| r.size.w as i64 * r.size.h as i64;
        let opaque = inner
            .opaque_regions(scale)
            .iter()
            .any(|r| area(r) * 100 >= area(&geo) * 98);

        let uniforms = vec![
            Uniform::new(
                "u_rect",
                [
                    rect.loc.x as f32,
                    rect.loc.y as f32,
                    rect.size.w as f32,
                    rect.size.h as f32,
                ],
            ),
            Uniform::new("u_radius", radius),
            Uniform::new("u_flip_height", flip_height),
            Uniform::new("u_opaque", if opaque { 1.0f32 } else { 0.0 }),
        ];
        Self {
            inner,
            program,
            uniforms,
            rect,
            radius,
        }
    }
}

impl Element for ClippedSurface {
    fn id(&self) -> &Id {
        self.inner.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }
    fn transform(&self) -> Transform {
        self.inner.transform()
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let inner = self.inner.opaque_regions(scale);
        let r = self.radius.ceil() as i32;
        if r <= 0 || inner.is_empty() {
            return inner;
        }
        // Corner squares (element-local) are transparent after rounding.
        let geo = self.inner.geometry(scale);
        let x = self.rect.loc.x.round() as i32 - geo.loc.x;
        let y = self.rect.loc.y.round() as i32 - geo.loc.y;
        let w = self.rect.size.w.round() as i32;
        let h = self.rect.size.h.round() as i32;
        let size = Size::from((r, r));
        let corners = [
            Rectangle::new(Point::from((x, y)), size),
            Rectangle::new(Point::from((x + w - r, y)), size),
            Rectangle::new(Point::from((x, y + h - r)), size),
            Rectangle::new(Point::from((x + w - r, y + h - r)), size),
        ];
        Rectangle::subtract_rects_many(inner.iter().copied(), corners)
            .into_iter()
            .collect()
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for ClippedSurface {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        frame.override_default_tex_program(self.program.clone(), self.uniforms.clone());
        let res = self.inner.draw(frame, src, dst, damage, opaque_regions);
        frame.clear_tex_program_override();
        res
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        // Never scan out directly: that would bypass the clip shader.
        None
    }
}
