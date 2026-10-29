use crate::CanvasWM;
use smithay::{
    delegate_layer_shell,
    desktop::{layer_map_for_output, LayerSurface as DesktopLayerSurface, WindowSurfaceType},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor::with_states,
        shell::wlr_layer::{
            KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceData, WlrLayerShellHandler,
            WlrLayerShellState,
        },
    },
};

impl WlrLayerShellHandler for CanvasWM {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        let output = output
            .as_ref()
            .and_then(Output::from_resource)
            .or_else(|| self.space.outputs().next().cloned());
        let Some(output) = output else {
            tracing::warn!("layer surface rejected: no output");
            return;
        };
        tracing::info!("new layer surface: namespace={namespace}, layer={layer:?}");

        let mut map = layer_map_for_output(&output);
        if let Err(e) = map.map_layer(&DesktopLayerSurface::new(surface, namespace)) {
            tracing::warn!("failed to map layer surface: {e}");
        }
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let mut refocus = false;
        for output in self.space.outputs() {
            let mut map = layer_map_for_output(output);
            let found = map
                .layers()
                .find(|l| l.layer_surface() == &surface)
                .cloned();
            if let Some(layer) = found {
                map.unmap_layer(&layer);
                refocus = true;
            }
        }
        // Give keyboard focus back to the last window (e.g. after a launcher closes).
        if refocus {
            if let Some(keyboard) = self.seat.get_keyboard() {
                if keyboard.current_focus().as_ref() == Some(surface.wl_surface()) {
                    let target = self
                        .focus_history
                        .first()
                        .and_then(|w| w.toplevel().map(|t| t.wl_surface().clone()));
                    keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
                }
            }
        }
    }
}

delegate_layer_shell!(CanvasWM);

/// Handle a commit on a layer surface: arrange, send the initial configure,
/// and grant keyboard focus to exclusive surfaces (launchers, lock screens).
pub fn handle_commit(state: &mut CanvasWM, surface: &WlSurface) {
    let Some(output) = state
        .space
        .outputs()
        .find(|o| {
            layer_map_for_output(o)
                .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
                .is_some()
        })
        .cloned()
    else {
        return;
    };

    let initial_configure_sent = with_states(surface, |states| {
        states
            .data_map
            .get::<LayerSurfaceData>()
            .map(|d| d.lock().unwrap().initial_configure_sent)
            .unwrap_or(true)
    });

    let exclusive = {
        let mut map = layer_map_for_output(&output);
        map.arrange();
        let layer = map
            .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            .cloned();
        if let Some(ref layer) = layer {
            if !initial_configure_sent {
                layer.layer_surface().send_configure();
            }
        }
        layer.is_some_and(|l| {
            l.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive
                && matches!(l.layer(), Layer::Top | Layer::Overlay)
        })
    };

    if exclusive {
        if let Some(keyboard) = state.seat.get_keyboard() {
            if keyboard.current_focus().as_ref() != Some(surface) {
                keyboard.set_focus(state, Some(surface.clone()), SERIAL_COUNTER.next_serial());
            }
        }
    }
}

impl CanvasWM {
    /// Find a layer surface under a **screen** position on the given layers.
    ///
    /// Returns the surface plus its origin in screen coordinates.
    pub fn layer_surface_under(
        &self,
        screen: Point<f64, Logical>,
        layers: &[Layer],
    ) -> Option<(WlSurface, Point<f64, Logical>, KeyboardInteractivity)> {
        let output = self.space.outputs().next()?;
        let map = layer_map_for_output(output);
        for &layer in layers {
            let Some(ls) = map.layer_under(layer, screen) else {
                continue;
            };
            let Some(geo) = map.layer_geometry(ls) else {
                continue;
            };
            if let Some((s, p)) = ls.surface_under(screen - geo.loc.to_f64(), WindowSurfaceType::ALL) {
                let interactivity = ls.cached_state().keyboard_interactivity;
                return Some((s, (p + geo.loc).to_f64(), interactivity));
            }
        }
        None
    }
}
