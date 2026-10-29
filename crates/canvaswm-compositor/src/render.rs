//! Backend-agnostic frame composition.
//!
//! Both the winit (nested) and udev (DRM/KMS) backends call
//! [`compose_frame`] to build the element list for one output, then hand it
//! to their own damage tracker / DRM compositor. Everything visual lives
//! here so the two backends can never drift apart.
//!
//! Stacking, front to back:
//! cursor › overlay layer › top layer › dock › minimap ›
//! windows (each: content, then its border + shadow) › bottom layer ›
//! background layer › canvas background (dots / shader / image)

use smithay::{
    backend::renderer::{
        element::{
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            utils::RescaleRenderElement,
            AsRenderElements, Kind,
        },
        gles::{GlesRenderer, GlesTexProgram},
    },
    desktop::{layer_map_for_output, LayerSurface},
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::wayland_server::Resource,
    utils::{Physical, Point, Rectangle, Scale, Transform},
    wayland::{compositor::with_states, shell::wlr_layer::Layer},
};

use canvaswm_render::{
    clip::ClippedSurface,
    decorations::{self, DecorationParams, DecorationShaders, WindowInfo},
    dock, minimap, Background, CanvasRenderElement,
};

use crate::{ui::window_id, CanvasWM};

/// GPU resources created once per renderer.
pub struct RenderResources {
    pub background: Background,
    pub deco_shaders: Option<DecorationShaders>,
    pub clip_shader: Option<GlesTexProgram>,
    pub cursor: MemoryRenderBuffer,
}

impl RenderResources {
    pub fn new(renderer: &mut GlesRenderer, state: &CanvasWM) -> Self {
        let background = Background::init(
            renderer,
            &state.config.background.mode,
            state.config.background.shader_path.as_deref(),
            state.config.background.image_path.as_deref(),
        );
        let deco_shaders = DecorationShaders::compile(renderer)
            .map_err(|e| tracing::error!("decoration shaders: {e}"))
            .ok();
        let clip_shader = canvaswm_render::clip::compile(renderer)
            .map_err(|e| tracing::error!("clip shader: {e:?}"))
            .ok();
        Self {
            background,
            deco_shaders,
            clip_shader,
            cursor: crate::cursor::default_cursor_buffer(),
        }
    }
}

/// Build all render elements for one frame, front-to-back.
///
/// `draw_cursor` is false for the winit backend (the host draws its own
/// cursor) and true for DRM, where we are the only thing on screen.
pub fn compose_frame(
    state: &mut CanvasWM,
    renderer: &mut GlesRenderer,
    output: &Output,
    size: (i32, i32),
    res: &RenderResources,
    draw_cursor: bool,
) -> Vec<CanvasRenderElement> {
    let mut all = Vec::new();

    if draw_cursor {
        all.extend(cursor_elements(state, renderer, res));
    }

    let (layer_top, layer_overlay) =
        render_layer_surfaces(renderer, output, &[Layer::Top, Layer::Overlay]);
    all.extend(layer_overlay.into_iter().map(CanvasRenderElement::Surface));
    all.extend(layer_top.into_iter().map(CanvasRenderElement::Surface));

    if let Some(ref shaders) = res.deco_shaders {
        if state.config.panel.enabled {
            let layout = state.dock_layout();
            let entries = state.dock_entries();
            all.extend(dock::dock_elements(renderer, shaders, &layout, &entries));
        }
        let mm_windows = state.minimap_windows();
        if let Some(layout) = minimap::layout(&state.viewport, size, &mm_windows) {
            all.extend(minimap::minimap_elements(
                shaders,
                &state.viewport,
                &layout,
                &mm_windows,
            ));
        }
    }

    all.extend(window_elements(state, renderer, output, size, res));

    let (layer_background, layer_bottom) =
        render_layer_surfaces(renderer, output, &[Layer::Background, Layer::Bottom]);
    all.extend(layer_bottom.into_iter().map(CanvasRenderElement::Surface));
    all.extend(layer_background.into_iter().map(CanvasRenderElement::Surface));

    let bg_time = if state.config.background.animate {
        state.start_time.elapsed().as_secs_f32()
    } else {
        0.0
    };
    all.extend(res.background.render_elements(
        renderer,
        &state.viewport,
        size,
        bg_time,
        state.config.background.dot_color,
        state.config.background.grid_spacing,
        state.config.background.dot_size,
    ));

    canvaswm_render::end_frame();
    all
}

/// Every visible window, topmost first: its (rounded) content followed by
/// its border and shadow, so decorations stack correctly between windows.
fn window_elements(
    state: &mut CanvasWM,
    renderer: &mut GlesRenderer,
    output: &Output,
    size: (i32, i32),
    res: &RenderResources,
) -> Vec<CanvasRenderElement> {
    let zoom = state.viewport.zoom;
    // Whole canvas pixels; windows and their decorations both use this so
    // they always line up exactly.
    let cam_x = state.viewport.camera_x.floor() as i32;
    let cam_y = state.viewport.camera_y.floor() as i32;
    state.space.map_output(output, (cam_x, cam_y));

    let params = deco_params(state);
    let radius = params.screen_radius(zoom);
    // Nested GL draws into a y-up framebuffer (see winit's Flipped180).
    let flip_height = if output.current_transform() == Transform::Flipped180 {
        size.1 as f32
    } else {
        0.0
    };
    let focused = state.focused_window().cloned();
    let screen = Rectangle::<i32, Physical>::from_size(size.into());
    let zoom_scale = Scale::from(zoom);
    let origin = Point::<i32, Physical>::from((0, 0));

    let windows: Vec<_> = state.space.elements().rev().cloned().collect();
    let mut out = Vec::new();
    for window in windows {
        let Some(loc) = state.space.element_location(&window) else {
            continue;
        };
        let geo = window.geometry();
        let bbox = window.bbox();

        // Cull windows (including shadow margin) that are off-screen.
        let margin = (params.shadow_radius as f64 + 8.0) * zoom;
        let vis = Rectangle::<f64, Physical>::new(
            (
                (loc.x - geo.loc.x + bbox.loc.x - cam_x) as f64 * zoom - margin,
                (loc.y - geo.loc.y + bbox.loc.y - cam_y) as f64 * zoom - margin,
            )
                .into(),
            (
                bbox.size.w as f64 * zoom + margin * 2.0,
                bbox.size.h as f64 * zoom + margin * 2.0,
            )
                .into(),
        );
        if !vis.to_i32_round().overlaps(screen) {
            continue;
        }

        // Content: render at scale 1 relative to the camera, then zoom.
        let surface_origin = Point::<i32, Physical>::from((
            loc.x - geo.loc.x - cam_x,
            loc.y - geo.loc.y - cam_y,
        ));
        let alpha = state.window_opacity(&window);
        let content: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            window.render_elements(renderer, surface_origin, Scale::from(1.0), alpha);

        let rect = Rectangle::<f64, Physical>::new(
            (
                (loc.x - cam_x) as f64 * zoom,
                (loc.y - cam_y) as f64 * zoom,
            )
                .into(),
            (geo.size.w as f64 * zoom, geo.size.h as f64 * zoom).into(),
        );
        for e in content {
            let scaled = RescaleRenderElement::from_element(e, origin, zoom_scale);
            out.push(match (&res.clip_shader, radius > 0.5) {
                (Some(program), true) => {
                    ClippedSurface::new(scaled, program.clone(), rect, radius, flip_height).into()
                }
                _ => scaled.into(),
            });
        }

        if let Some(ref shaders) = res.deco_shaders {
            let info = WindowInfo {
                key: window_id(&window),
                screen_x: rect.loc.x,
                screen_y: rect.loc.y,
                screen_w: rect.size.w,
                screen_h: rect.size.h,
                focused: focused.as_ref() == Some(&window),
            };
            out.extend(decorations::window_decorations(shaders, &info, &params, zoom));
        }
    }
    out
}

/// Software cursor: either the client-provided surface or our default arrow.
fn cursor_elements(
    state: &mut CanvasWM,
    renderer: &mut GlesRenderer,
    res: &RenderResources,
) -> Vec<CanvasRenderElement> {
    let pos = state.cursor_pos;

    // Drop dead cursor surfaces so we fall back to the default arrow.
    if let CursorImageStatus::Surface(ref surface) = state.cursor_status {
        if !surface.is_alive() {
            state.cursor_status = CursorImageStatus::default_named();
        }
    }

    match &state.cursor_status {
        CursorImageStatus::Hidden => Vec::new(),
        CursorImageStatus::Surface(surface) => {
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<CursorImageSurfaceData>()
                    .map(|d| d.lock().unwrap().hotspot)
                    .unwrap_or_default()
            });
            let loc = Point::<i32, Physical>::from((
                pos.x.round() as i32 - hotspot.x,
                pos.y.round() as i32 - hotspot.y,
            ));
            render_elements_from_surface_tree(renderer, surface, loc, 1.0, 1.0, Kind::Cursor)
                .into_iter()
                .map(CanvasRenderElement::Surface)
                .collect()
        }
        CursorImageStatus::Named(_) => {
            let (hx, hy) = crate::cursor::DEFAULT_HOTSPOT;
            let loc = Point::<f64, Physical>::from((pos.x - hx as f64, pos.y - hy as f64));
            match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                loc,
                &res.cursor,
                None,
                None,
                None,
                Kind::Cursor,
            ) {
                Ok(e) => vec![CanvasRenderElement::MemoryBuf(e)],
                Err(e) => {
                    tracing::warn!("cursor upload failed: {e:?}");
                    Vec::new()
                }
            }
        }
    }
}

fn deco_params(state: &CanvasWM) -> DecorationParams {
    let cfg = &state.config;
    DecorationParams {
        shadow_enabled: cfg.effects.shadows,
        shadow_radius: cfg.effects.shadow_radius as f32,
        corner_radius: if cfg.effects.corner_rounding {
            cfg.effects.corner_radius as f32
        } else {
            0.0
        },
        border_width: cfg.decorations.border_width as f32,
        ssd_mode: cfg.decorations.mode == "server",
        title_height: cfg.decorations.title_bar_height,
        focused_color: cfg.decorations.focused_color,
        unfocused_color: cfg.decorations.unfocused_color,
        title_bar_color: cfg.decorations.title_bar_color,
    }
}

/// Render layer-shell surfaces, returning one group per entry in `layers`.
fn render_layer_surfaces(
    renderer: &mut GlesRenderer,
    output: &Output,
    layers: &[Layer; 2],
) -> (
    Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
    Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
) {
    let layer_map = layer_map_for_output(output);
    let mut groups = [Vec::new(), Vec::new()];
    for (idx, &layer) in layers.iter().enumerate() {
        // layers_on() yields back-to-front; we need front-to-back.
        let surfaces: Vec<&LayerSurface> = layer_map.layers_on(layer).collect();
        for surface in surfaces.into_iter().rev() {
            let Some(geo) = layer_map.layer_geometry(surface) else {
                continue;
            };
            let location = Point::<i32, Physical>::from((geo.loc.x, geo.loc.y));
            groups[idx].extend(render_elements_from_surface_tree(
                renderer,
                surface.wl_surface(),
                location,
                1.0,
                1.0,
                Kind::Unspecified,
            ));
        }
    }
    let [a, b] = groups;
    (a, b)
}
