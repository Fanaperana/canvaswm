pub mod background;
pub mod blur;
pub mod clip;
pub mod decorations;
pub mod dock;
pub mod dot_grid;
pub mod element;
pub mod font;
pub mod image_bg;
pub mod minimap;
pub mod shader_bg;
pub mod stable;

pub use background::Background;
pub use decorations::{DecorationParams, DecorationShaders, WindowInfo};
pub use element::CanvasRenderElement;
pub use minimap::MinimapWindow;

/// Call once after composing each frame: frees cached elements and text
/// labels that were not used this frame.
pub fn end_frame() {
    stable::end_frame();
    font::end_frame();
}
