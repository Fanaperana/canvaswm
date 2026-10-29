//! Composite render element for CanvasWM.
//!
//! Wraps all element types the compositor can produce into a single enum
//! so smithay's damage-tracked renderer can process them uniformly.
//! Lives in `canvaswm-render` because it is the render layer's concern.

use smithay::{
    backend::renderer::{
        element::{
            memory::MemoryRenderBufferRenderElement, solid::SolidColorRenderElement,
            surface::WaylandSurfaceRenderElement, utils::RescaleRenderElement, Element, Id, Kind,
            RenderElement, UnderlyingStorage,
        },
        gles::{element::PixelShaderElement, GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Rectangle, Scale, Transform},
};

use crate::clip::ClippedSurface;

/// Unified render element for all CanvasWM visual layers.
///
/// We implement `Element` and `RenderElement<GlesRenderer>` manually because
/// `PixelShaderElement` only supports `GlesRenderer`, preventing use of the
/// smithay `render_elements!` macro with a generic renderer.
pub enum CanvasRenderElement {
    /// Window surface scaled by the viewport zoom factor.
    Rescaled(RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>),
    /// Zoomed window surface drawn with rounded corners.
    Clipped(ClippedSurface),
    /// Unscaled surface (layer-shell surfaces, client cursors).
    Surface(WaylandSurfaceRenderElement<GlesRenderer>),
    /// Small solid-colour quads (dot grid, minimap rectangles).
    SolidColor(SolidColorRenderElement),
    /// GLSL pixel shader quads (background, decorations, dock).
    Shader(PixelShaderElement),
    /// CPU-side image buffers (wallpaper, cursor, text).
    MemoryBuf(MemoryRenderBufferRenderElement<GlesRenderer>),
}

/// Forward a call to whichever variant is active.
macro_rules! dispatch {
    ($self:expr, $e:ident => $body:expr) => {
        match $self {
            Self::Rescaled($e) => $body,
            Self::Clipped($e) => $body,
            Self::Surface($e) => $body,
            Self::SolidColor($e) => $body,
            Self::Shader($e) => $body,
            Self::MemoryBuf($e) => $body,
        }
    };
}

impl Element for CanvasRenderElement {
    fn id(&self) -> &Id {
        dispatch!(self, e => e.id())
    }
    fn current_commit(&self) -> CommitCounter {
        dispatch!(self, e => e.current_commit())
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        dispatch!(self, e => e.src())
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        dispatch!(self, e => e.geometry(scale))
    }
    fn transform(&self) -> Transform {
        dispatch!(self, e => e.transform())
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        dispatch!(self, e => e.damage_since(scale, commit))
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        dispatch!(self, e => e.opaque_regions(scale))
    }
    fn alpha(&self) -> f32 {
        dispatch!(self, e => e.alpha())
    }
    fn kind(&self) -> Kind {
        dispatch!(self, e => e.kind())
    }
}

impl RenderElement<GlesRenderer> for CanvasRenderElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        dispatch!(self, e => RenderElement::<GlesRenderer>::draw(e, frame, src, dst, damage, opaque_regions))
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        dispatch!(self, e => RenderElement::<GlesRenderer>::underlying_storage(e, renderer))
    }
}

// ---------------------------------------------------------------------------
// From conversions
// ---------------------------------------------------------------------------

impl From<RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>> for CanvasRenderElement {
    fn from(e: RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>) -> Self {
        Self::Rescaled(e)
    }
}

impl From<ClippedSurface> for CanvasRenderElement {
    fn from(e: ClippedSurface) -> Self {
        Self::Clipped(e)
    }
}

impl From<SolidColorRenderElement> for CanvasRenderElement {
    fn from(e: SolidColorRenderElement) -> Self {
        Self::SolidColor(e)
    }
}

impl From<PixelShaderElement> for CanvasRenderElement {
    fn from(e: PixelShaderElement) -> Self {
        Self::Shader(e)
    }
}

impl From<MemoryRenderBufferRenderElement<GlesRenderer>> for CanvasRenderElement {
    fn from(e: MemoryRenderBufferRenderElement<GlesRenderer>) -> Self {
        Self::MemoryBuf(e)
    }
}

impl From<WaylandSurfaceRenderElement<GlesRenderer>> for CanvasRenderElement {
    fn from(e: WaylandSurfaceRenderElement<GlesRenderer>) -> Self {
        Self::Surface(e)
    }
}
