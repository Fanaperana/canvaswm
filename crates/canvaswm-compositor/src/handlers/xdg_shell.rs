use smithay::{
    delegate_xdg_shell,
    desktop::{
        find_popup_root_surface, get_popup_toplevel_coords, PopupKind, Window,
    },
    input::{
        pointer::{Focus, GrabStartData as PointerGrabStartData},
        Seat,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            protocol::{wl_seat, wl_surface::WlSurface},
            Resource,
        },
    },
    utils::{Rectangle, Serial},
    wayland::{
        compositor::with_states,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            XdgToplevelSurfaceData,
        },
    },
};

use crate::{
    grabs::{MoveSurfaceGrab, ResizeSurfaceGrab},
    CanvasWM,
};

impl XdgShellHandler for CanvasWM {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        tracing::debug!("new toplevel");
        let window = Window::new_wayland_window(surface);
        // Real placement happens on the first buffer commit, once the size is
        // known (see `place_new_window`); until then park it at the centre.
        let (cx, cy) = self
            .viewport
            .screen_to_canvas(self.viewport.width / 2.0, self.viewport.height / 2.0);
        window
            .user_data()
            .insert_if_missing(|| NeedsPlacement(std::cell::Cell::new(true)));
        self.space
            .map_element(window.clone(), (cx as i32, cy as i32), false);

        // Keyboard focus is given in `handle_commit` right after the initial
        // configure: entering an unconfigured surface crashes some clients.
        self.space.raise_element(&window, true);
        self.update_focus_history(&window);
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            let geometry = positioner.get_geometry();
            state.geometry = geometry;
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };
        let wl_surface = surface.wl_surface();

        if let Some(start_data) = check_grab(&seat, wl_surface, serial) {
            let Some(pointer) = seat.get_pointer() else {
                return;
            };
            let Some(window) = self
                .space
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == wl_surface))
                .cloned()
            else {
                return;
            };
            let Some(initial_window_location) = self.space.element_location(&window) else {
                return;
            };

            let grab = MoveSurfaceGrab {
                start_data,
                window,
                initial_window_location,
            };

            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };
        let wl_surface = surface.wl_surface();

        if let Some(start_data) = check_grab(&seat, wl_surface, serial) {
            let Some(pointer) = seat.get_pointer() else {
                return;
            };
            let Some(window) = self
                .space
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == wl_surface))
                .cloned()
            else {
                return;
            };
            let Some(initial_window_location) = self.space.element_location(&window) else {
                return;
            };
            let initial_window_size = window.geometry().size;

            surface.with_pending_state(|state| {
                state.states.set(xdg_toplevel::State::Resizing);
            });
            surface.send_pending_configure();

            let grab = ResizeSurfaceGrab::start(
                start_data,
                window,
                edges.into(),
                Rectangle::new(initial_window_location, initial_window_size),
            );

            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: wl_seat::WlSeat, _serial: Serial) {}
}

delegate_xdg_shell!(CanvasWM);

fn check_grab(
    seat: &Seat<CanvasWM>,
    surface: &WlSurface,
    serial: Serial,
) -> Option<PointerGrabStartData<CanvasWM>> {
    let pointer = seat.get_pointer()?;

    if !pointer.has_grab(serial) {
        return None;
    }

    let start_data = pointer.grab_start_data()?;
    let (focus, _) = start_data.focus.as_ref()?;
    if !focus.id().same_client_as(&surface.id()) {
        return None;
    }

    Some(start_data)
}

/// Handle XDG surface commits
pub fn handle_commit(state: &mut CanvasWM, surface: &WlSurface) {
    let window = state
        .space
        .elements()
        .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
        .cloned();
    if let Some(window) = window {
        let initial_configure_sent = with_states(surface, |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .is_none_or(|data| data.lock().unwrap().initial_configure_sent)
        });

        if !initial_configure_sent {
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_configure();
                // Focus the new window now that it knows its state.
                if state.focus_history.first() == Some(&window) {
                    if let Some(keyboard) = state.seat.get_keyboard() {
                        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                        keyboard.set_focus(state, Some(surface.clone()), serial);
                    }
                }
            }
        }
    }

    let popups = &mut state.popups;
    popups.commit(surface);
    if let Some(popup) = popups.find_popup(surface) {
        match popup {
            PopupKind::Xdg(ref xdg) => {
                if !xdg.is_initial_configure_sent() {
                    xdg.send_configure().expect("initial configure failed");
                }
            }
            PopupKind::InputMethod(ref _input_method) => {}
        }
    }
}

/// Marker: the window still needs its initial placement on the canvas.
pub struct NeedsPlacement(pub std::cell::Cell<bool>);

impl CanvasWM {
    /// Place a new window next to the existing ones, near the viewport
    /// centre, once its real size is known; then fly the camera to it.
    pub fn place_new_window(&mut self, window: &Window) {
        let Some(flag) = window.user_data().get::<NeedsPlacement>() else {
            return;
        };
        let size = window.geometry().size;
        if !flag.0.get() || size.w <= 0 || size.h <= 0 {
            return;
        }
        flag.0.set(false);

        let (cx, cy) = self
            .viewport
            .screen_to_canvas(self.viewport.width / 2.0, self.viewport.height / 2.0);
        let existing: Vec<(f64, f64, f64, f64)> = self
            .space
            .elements()
            .filter(|w| *w != window)
            .filter_map(|w| {
                let loc = self.space.element_location(w)?;
                let s = w.geometry().size;
                Some((loc.x as f64, loc.y as f64, s.w as f64, s.h as f64))
            })
            .collect();
        // Leave room for borders and shadows between windows.
        let gap = self.config.snap.gap.max(24.0);
        let (nx, ny) = canvaswm_canvas::find_free_position(
            cx,
            cy,
            size.w as f64,
            size.h as f64,
            &existing,
            gap,
        );
        self.space
            .map_element(window.clone(), (nx.round() as i32, ny.round() as i32), true);
        self.viewport
            .animate_to(nx + size.w as f64 / 2.0, ny + size.h as f64 / 2.0);
    }

    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == &root))
        else {
            return;
        };

        let Some(output) = self.space.outputs().next() else {
            return;
        };
        let Some(output_geo) = self.space.output_geometry(output) else {
            return;
        };
        let Some(window_geo) = self.space.element_geometry(window) else {
            return;
        };

        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}
