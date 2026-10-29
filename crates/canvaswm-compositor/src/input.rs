use std::time::Instant;

use smithay::{
    backend::input::{
        Axis, AxisSource, ButtonState, Event, GesturePinchBeginEvent,
        GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
        GestureSwipeUpdateEvent, InputBackend, InputEvent, KeyState, KeyboardKeyEvent,
        AbsolutePositionEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        keyboard::{keysyms, FilterResult},
        pointer::{AxisFrame, ButtonEvent, Focus, GrabStartData, MotionEvent},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use canvaswm_input::{Action, Direction};

use crate::{
    grabs::{MoveSurfaceGrab, ResizeSurfaceGrab},
    state::CanvasWM,
};

/// Mouse button codes from linux/input-event-codes.h
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

impl CanvasWM {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                self.handle_keyboard(event);
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                // Tablets / VM pointers report positions normalised to the output.
                let size = self.viewport_size();
                let pos = event.position_transformed(size);
                self.handle_pointer_moved(pos, Event::time_msec(&event));
            }
            InputEvent::PointerMotion { event, .. } => {
                // Mice report deltas; accumulate and clamp to the screen.
                let size = self.viewport_size();
                let mut pos = self.cursor_pos + event.delta();
                pos.x = pos.x.clamp(0.0, (size.w - 1).max(0) as f64);
                pos.y = pos.y.clamp(0.0, (size.h - 1).max(0) as f64);
                self.handle_pointer_moved(pos, Event::time_msec(&event));
            }
            InputEvent::PointerButton { event, .. } => {
                self.handle_pointer_button(event);
            }
            InputEvent::PointerAxis { event, .. } => {
                self.handle_pointer_axis(event);
            }
            InputEvent::GestureSwipeBegin { event, .. } => {
                self.handle_gesture_swipe_begin(event);
            }
            InputEvent::GestureSwipeUpdate { event, .. } => {
                self.handle_gesture_swipe_update(event);
            }
            InputEvent::GestureSwipeEnd { event, .. } => {
                self.handle_gesture_swipe_end(event);
            }
            InputEvent::GesturePinchBegin { event, .. } => {
                self.handle_gesture_pinch_begin(event);
            }
            InputEvent::GesturePinchUpdate { event, .. } => {
                self.handle_gesture_pinch_update(event);
            }
            InputEvent::GesturePinchEnd { .. } => {
                self.gesture_pinch_last_scale = 1.0;
            }
            _ => {}
        }
    }

    fn handle_keyboard<I: InputBackend>(&mut self, event: impl KeyboardKeyEvent<I>) {
        let serial = SERIAL_COUNTER.next_serial();
        let time = Event::time_msec(&event);
        let key_code = event.key_code();
        let state = event.state();

        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };

        let action = keyboard.input::<Action, _>(
            self,
            key_code,
            state,
            serial,
            time,
            |_, modifiers, keysym| {
                let sym = keysym.modified_sym().raw();

                if state == KeyState::Pressed {
                    // Ctrl+Alt+F<n> produces XF86Switch_VT_<n> keysyms.
                    if (keysyms::KEY_XF86Switch_VT_1..=keysyms::KEY_XF86Switch_VT_12).contains(&sym)
                    {
                        let vt = (sym - keysyms::KEY_XF86Switch_VT_1 + 1) as i32;
                        return FilterResult::Intercept(Action::ChangeVt(vt));
                    }

                    // Alt-Tab cycling
                    if modifiers.alt && sym == keysyms::KEY_Tab {
                        if modifiers.shift {
                            return FilterResult::Intercept(Action::CycleBackward);
                        }
                        return FilterResult::Intercept(Action::CycleForward);
                    }

                    if modifiers.logo {
                        match sym {
                            keysyms::KEY_Return => {
                                return FilterResult::Intercept(Action::SpawnTerminal)
                            }
                            keysyms::KEY_d => {
                                return FilterResult::Intercept(Action::SpawnLauncher)
                            }
                            keysyms::KEY_q => return FilterResult::Intercept(Action::CloseWindow),
                            keysyms::KEY_0 => return FilterResult::Intercept(Action::ResetCanvas),
                            keysyms::KEY_equal => return FilterResult::Intercept(Action::ZoomIn),
                            keysyms::KEY_minus => return FilterResult::Intercept(Action::ZoomOut),
                            keysyms::KEY_w => return FilterResult::Intercept(Action::ZoomToFit),
                            keysyms::KEY_c => return FilterResult::Intercept(Action::CenterWindow),
                            keysyms::KEY_f => {
                                return FilterResult::Intercept(Action::ToggleFullscreen)
                            }
                            keysyms::KEY_Home => {
                                return FilterResult::Intercept(Action::HomeToggle)
                            }
                            keysyms::KEY_r => return FilterResult::Intercept(Action::ReloadConfig),
                            keysyms::KEY_Escape => return FilterResult::Intercept(Action::Quit),
                            // Jump to canvas anchors
                            keysyms::KEY_1 => {
                                return FilterResult::Intercept(Action::GoToAnchor(0))
                            }
                            keysyms::KEY_2 => {
                                return FilterResult::Intercept(Action::GoToAnchor(1))
                            }
                            keysyms::KEY_3 => {
                                return FilterResult::Intercept(Action::GoToAnchor(2))
                            }
                            keysyms::KEY_4 => {
                                return FilterResult::Intercept(Action::GoToAnchor(3))
                            }
                            // Lock screen
                            keysyms::KEY_l => {
                                return FilterResult::Intercept(Action::LockScreen)
                            }
                            // Directional navigation: Super+Arrow
                            keysyms::KEY_Left => {
                                return FilterResult::Intercept(Action::NavigateDirection(
                                    Direction::Left,
                                ))
                            }
                            keysyms::KEY_Right => {
                                return FilterResult::Intercept(Action::NavigateDirection(
                                    Direction::Right,
                                ))
                            }
                            keysyms::KEY_Up => {
                                return FilterResult::Intercept(Action::NavigateDirection(
                                    Direction::Up,
                                ))
                            }
                            keysyms::KEY_Down => {
                                return FilterResult::Intercept(Action::NavigateDirection(
                                    Direction::Down,
                                ))
                            }
                            _ => {}
                        }

                        // Super+Shift+Arrow = nudge window
                        if modifiers.shift {
                            match sym {
                                keysyms::KEY_Left => {
                                    return FilterResult::Intercept(Action::NudgeWindow(
                                        Direction::Left,
                                    ))
                                }
                                keysyms::KEY_Right => {
                                    return FilterResult::Intercept(Action::NudgeWindow(
                                        Direction::Right,
                                    ))
                                }
                                keysyms::KEY_Up => {
                                    return FilterResult::Intercept(Action::NudgeWindow(
                                        Direction::Up,
                                    ))
                                }
                                keysyms::KEY_Down => {
                                    return FilterResult::Intercept(Action::NudgeWindow(
                                        Direction::Down,
                                    ))
                                }
                                _ => {}
                            }
                        }
                    }
                }

                // End Alt-Tab cycle on Alt release
                if state == KeyState::Released {
                    // Alt released while cycling — commit selection
                    if (sym == keysyms::KEY_Alt_L || sym == keysyms::KEY_Alt_R) && !modifiers.alt {
                        // We can't intercept on release easily; handle in main
                    }
                }

                FilterResult::Forward
            },
        );

        // End cycle when Alt is released
        if state == KeyState::Released {
            let modifiers = keyboard.modifier_state();
            if !modifiers.alt && self.cycle_state.is_some() {
                self.end_cycle();
            }
        }

        if let Some(action) = action {
            self.execute_action(action);
        }
    }

    fn execute_action(&mut self, action: Action) {
        match action {
            Action::SpawnTerminal => {
                for term in &["alacritty", "foot", "kitty", "gnome-terminal"] {
                    if std::process::Command::new(term).spawn().is_ok() {
                        break;
                    }
                }
            }
            Action::SpawnLauncher => {
                for launcher in &["fuzzel", "wofi", "rofi -show drun", "bemenu-run"] {
                    let parts: Vec<&str> = launcher.split_whitespace().collect();
                    let mut cmd = std::process::Command::new(parts[0]);
                    for arg in &parts[1..] {
                        cmd.arg(arg);
                    }
                    if cmd.spawn().is_ok() {
                        break;
                    }
                }
            }
            Action::CloseWindow => {
                // Close focused window (most recent in focus history)
                if let Some(window) = self.focus_history.first().cloned() {
                    if let Some(toplevel) = window.toplevel() {
                        toplevel.send_close();
                    }
                } else if let Some(window) = self.space.elements().last().cloned() {
                    if let Some(toplevel) = window.toplevel() {
                        toplevel.send_close();
                    }
                }
            }
            Action::ResetCanvas => {
                self.viewport.reset();
                self.pan_momentum.stop();
            }
            Action::ZoomIn => {
                let (sx, sy) = (self.cursor_pos.x, self.cursor_pos.y);
                self.viewport.zoom_at(sx, sy, 1.15);
            }
            Action::ZoomOut => {
                let (sx, sy) = (self.cursor_pos.x, self.cursor_pos.y);
                self.viewport.zoom_at(sx, sy, 1.0 / 1.15);
            }
            Action::ZoomToFit => {
                if let Some((x, y, w, h)) = self.all_windows_bbox() {
                    self.viewport.zoom_to_fit(x, y, w, h, 50.0);
                }
            }
            Action::CenterWindow => {
                // Center on focused or most-recently-focused window
                if let Some(window) = self.focus_history.first().cloned() {
                    if let Some(loc) = self.space.element_location(&window) {
                        let size = window.geometry().size;
                        let cx = loc.x as f64 + size.w as f64 / 2.0;
                        let cy = loc.y as f64 + size.h as f64 / 2.0;
                        self.viewport.animate_to(cx, cy);
                    }
                }
            }
            Action::ToggleFullscreen => {
                self.toggle_fullscreen();
            }
            Action::FitWindow => {
                if let Some(window) = self.focus_history.first().cloned() {
                    if let Some(loc) = self.space.element_location(&window) {
                        let size = window.geometry().size;
                        let w = size.w as f64;
                        let h = size.h as f64;
                        let cx = loc.x as f64 + w / 2.0;
                        let cy = loc.y as f64 + h / 2.0;
                        let target_zoom = self.viewport.fit_zoom(w, h, 50.0);
                        self.viewport.animate_to_window(cx, cy, target_zoom);
                    }
                }
            }
            Action::NavigateDirection(dir) => {
                self.navigate_direction(dir.to_unit_vec());
            }
            Action::PanDirection(dir) => {
                let (dx, dy) = dir.to_unit_vec();
                let step = self.config.navigation.pan_step;
                self.viewport.pan(dx * step, dy * step);
            }
            Action::NudgeWindow(dir) => {
                let (dx, dy) = dir.to_unit_vec();
                let step = self.config.navigation.nudge_step;
                if let Some(window) = self.focus_history.first().cloned() {
                    if let Some(loc) = self.space.element_location(&window) {
                        let new_loc = smithay::utils::Point::<i32, Logical>::from((
                            loc.x + (dx * step) as i32,
                            loc.y + (dy * step) as i32,
                        ));
                        self.space.map_element(window, new_loc, false);
                    }
                }
            }
            Action::HomeToggle => {
                self.viewport.home_toggle();
            }
            Action::CycleForward => {
                self.cycle_forward();
            }
            Action::CycleBackward => {
                self.cycle_backward();
            }
            Action::ReloadConfig => {
                self.reload_config();
            }
            Action::Exec(cmd) => {
                if let Err(e) = std::process::Command::new("sh").arg("-c").arg(&cmd).spawn() {
                    tracing::warn!("Failed to exec '{}': {}", cmd, e);
                }
            }
            Action::Quit => {
                self.loop_signal.stop();
            }
            Action::GoToAnchor(idx) => {
                self.go_to_anchor(idx);
            }
            Action::LockScreen => {
                // Spawn the configured locker (swaylock is the default).
                let locker = std::env::var("CANVASWM_LOCKER")
                    .unwrap_or_else(|_| "swaylock".to_string());
                if let Err(e) = std::process::Command::new(&locker).spawn() {
                    tracing::warn!("Failed to spawn locker '{}': {}", locker, e);
                }
            }
            Action::ChangeVt(vt) => {
                use smithay::backend::session::Session;
                if let Some(session) = self.session.as_mut() {
                    if let Err(e) = session.change_vt(vt) {
                        tracing::warn!("VT switch to {vt} failed: {e}");
                    }
                }
            }
            Action::SendToOutput(_dir) => {
                // Multi-output: move focused window to adjacent output.
                // Requires multi-output support (REQ-06); no-op until then.
            }
        }
    }

    /// Toggle fullscreen for the focused window.
    fn toggle_fullscreen(&mut self) {
        use crate::state::FullscreenState;

        // If already fullscreen, restore
        if let Some(fs) = self.fullscreen.take() {
            self.space
                .map_element(fs.window.clone(), fs.saved_location, false);
            self.viewport.camera_x = fs.saved_camera.0;
            self.viewport.camera_y = fs.saved_camera.1;
            self.viewport.zoom = fs.saved_zoom;
            // Restore window size
            if let Some(toplevel) = fs.window.toplevel() {
                toplevel.with_pending_state(|s| {
                    s.size = Some((fs.saved_size.0, fs.saved_size.1).into());
                });
                toplevel.send_pending_configure();
            }
            return;
        }

        // Fullscreen the focused window
        if let Some(window) = self.focus_history.first().cloned() {
            let saved_location = self.space.element_location(&window).unwrap_or_default();
            let saved_camera = (self.viewport.camera_x, self.viewport.camera_y);
            let saved_zoom = self.viewport.zoom;
            let size = window.geometry().size;
            let saved_size = (size.w, size.h);

            // Set fullscreen state
            self.fullscreen = Some(FullscreenState {
                window: window.clone(),
                saved_location,
                saved_camera,
                saved_zoom,
                saved_size,
            });

            // Position at viewport origin and resize to fill
            let canvas_x = self.viewport.camera_x as i32;
            let canvas_y = self.viewport.camera_y as i32;
            let screen_w = (self.viewport.width / self.viewport.zoom) as i32;
            let screen_h = (self.viewport.height / self.viewport.zoom) as i32;

            self.space.map_element(
                window.clone(),
                smithay::utils::Point::<i32, Logical>::from((canvas_x, canvas_y)),
                true,
            );

            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|s| {
                    s.size = Some((screen_w, screen_h).into());
                });
                toplevel.send_pending_configure();
            }
        }
    }

    /// Surface under the pointer, checking screen-fixed layer surfaces above
    /// and below the canvas. The returned origin is in canvas coordinates
    /// (the pointer location space), so layer surfaces get unscaled local
    /// coordinates even when the canvas is zoomed.
    fn pointer_target(
        &self,
        screen: Point<f64, Logical>,
        canvas: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        use smithay::wayland::shell::wlr_layer::Layer;
        if self.over_ui(screen.x, screen.y) {
            return None;
        }
        let to_canvas =
            |(s, origin, _): (WlSurface, Point<f64, Logical>, _)| (s, canvas - (screen - origin));
        self.layer_surface_under(screen, &[Layer::Overlay, Layer::Top])
            .map(to_canvas)
            .or_else(|| self.surface_under(canvas))
            .or_else(|| {
                self.layer_surface_under(screen, &[Layer::Bottom, Layer::Background])
                    .map(to_canvas)
            })
    }

    /// Whether a screen point is on the dock or the minimap.
    fn over_ui(&self, x: f64, y: f64) -> bool {
        (self.config.panel.enabled
            && canvaswm_render::dock::hit(&self.dock_layout(), x, y).is_some())
            || self.minimap_layout().is_some_and(|l| l.contains(x, y))
    }

    /// Screen size in logical pixels (the canvas viewport).
    fn viewport_size(&self) -> smithay::utils::Size<i32, Logical> {
        (self.viewport.width as i32, self.viewport.height as i32).into()
    }

    /// Shared pointer-motion path; `pos` is in screen coordinates.
    fn handle_pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        let (screen_x, screen_y) = (pos.x, pos.y);
        let old_cursor = self.cursor_pos;
        self.cursor_pos = Point::from((screen_x, screen_y));

        // Dragging on the minimap keeps the camera centred under the pointer.
        if let Some(layout) = self.minimap_drag {
            let (cx, cy) = layout.to_canvas(screen_x, screen_y);
            self.viewport.center_on(cx, cy);
            return;
        }

        // Canvas drag-pan: the canvas follows the pointer.
        if self.panning {
            let dx = self.cursor_pos.x - old_cursor.x;
            let dy = self.cursor_pos.y - old_cursor.y;
            self.viewport.pan(dx, dy);
            self.pan_momentum.accumulate(dx, dy, Instant::now());
            return;
        }

        let serial = SERIAL_COUNTER.next_serial();
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };

        // Convert screen position to canvas position for focus
        let (cx, cy) = self.viewport.screen_to_canvas(screen_x, screen_y);
        let canvas_pos: Point<f64, Logical> = Point::from((cx, cy));

        let under = self.pointer_target(pos, canvas_pos);

        pointer.motion(
            self,
            under,
            &MotionEvent {
                location: canvas_pos,
                serial,
                time,
            },
        );
        pointer.frame(self);

        // Focus-follows-mouse: focus hovered window without click.
        if self.config.focus_follows_mouse {
            if let Some((window, _)) = self
                .space
                .element_under(canvas_pos)
                .map(|(w, l)| (w.clone(), l))
            {
                if self.focus_history.first() != Some(&window) && !self.is_widget(&window) {
                    self.space.raise_element(&window, true);
                    let kbd_serial = SERIAL_COUNTER.next_serial();
                    if let Some(keyboard) = self.seat.get_keyboard() {
                        if let Some(surface) = window.toplevel().map(|t| t.wl_surface().clone()) {
                            keyboard.set_focus(self, Some(surface), kbd_serial);
                        }
                    }
                    self.update_focus_history(&window);
                }
            }
        }
    }

    fn handle_pointer_button<I: InputBackend>(&mut self, event: impl PointerButtonEvent<I>) {
        let serial = SERIAL_COUNTER.next_serial();
        let button = event.button_code();
        let button_state = event.state();

        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let modifiers = keyboard.modifier_state();
        let pressed = button_state == ButtonState::Pressed;
        tracing::trace!(
            "button {button:#x} pressed={pressed} at {:?}",
            (self.cursor_pos.x, self.cursor_pos.y)
        );

        // Releasing LMB ends any canvas pan or minimap drag, whichever
        // modifiers are still held.
        if button == BTN_LEFT && !pressed {
            if self.minimap_drag.take().is_some() {
                return;
            }
            if self.panning {
                self.panning = false;
                self.pan_momentum.launch();
                return;
            }
        }

        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };

        if button == BTN_LEFT && pressed && !pointer.is_grabbed() {
            let (x, y) = (self.cursor_pos.x, self.cursor_pos.y);

            // Dock: click a tile to jump to that window.
            if self.config.panel.enabled {
                match canvaswm_render::dock::hit(&self.dock_layout(), x, y) {
                    Some(canvaswm_render::dock::DockHit::Tile(i)) => {
                        if let Some(window) = self.dock_windows().get(i).cloned() {
                            self.focus_and_center(&window);
                        }
                        return;
                    }
                    Some(_) => return,
                    None => {}
                }
            }

            // Minimap: click or drag to move the camera there.
            if let Some(layout) = self.minimap_layout().filter(|l| l.contains(x, y)) {
                let (cx, cy) = layout.to_canvas(x, y);
                self.pan_momentum.stop();
                self.viewport.camera_target = None;
                self.viewport.center_on(cx, cy);
                self.minimap_drag = Some(layout);
                return;
            }

            // Super+LMB anywhere, or LMB on empty canvas = pan the canvas.
            let (cx, cy) = self.viewport.screen_to_canvas(x, y);
            let on_window = self.space.element_under((cx, cy)).is_some();
            let on_layer = self
                .layer_surface_under(
                    self.cursor_pos,
                    &[
                        smithay::wayland::shell::wlr_layer::Layer::Overlay,
                        smithay::wayland::shell::wlr_layer::Layer::Top,
                    ],
                )
                .is_some();
            if modifiers.logo || (!on_window && !on_layer && !modifiers.alt) {
                self.panning = true;
                self.pan_momentum.stop();
                self.viewport.camera_target = None;
                if !on_window {
                    // Clicking empty canvas also drops keyboard focus.
                    for window in self.space.elements() {
                        window.set_activated(false);
                        if let Some(toplevel) = window.toplevel() {
                            toplevel.send_pending_configure();
                        }
                    }
                    keyboard.set_focus(self, Option::<WlSurface>::None, serial);
                    self.active_focus = false;
                }
                return;
            }
        }

        // Alt+LMB = move window, Alt+RMB = resize window
        // Also: MMB = move window (works in nested compositors where Alt is intercepted)
        let wants_move = button_state == ButtonState::Pressed
            && !pointer.is_grabbed()
            && ((modifiers.alt && button == BTN_LEFT) || button == BTN_MIDDLE);
        let wants_resize = button_state == ButtonState::Pressed
            && !pointer.is_grabbed()
            && modifiers.alt
            && button == BTN_RIGHT;

        if wants_move || wants_resize {
            let (cx, cy) = self
                .viewport
                .screen_to_canvas(self.cursor_pos.x, self.cursor_pos.y);
            let canvas_pos: Point<f64, Logical> = Point::from((cx, cy));

            if let Some((window, _loc)) = self
                .space
                .element_under(canvas_pos)
                .map(|(w, l)| (w.clone(), l))
            {
                let Some(initial_window_location) = self.space.element_location(&window) else {
                    return;
                };

                let start_data = GrabStartData {
                    focus: self
                        .surface_under(canvas_pos)
                        .map(|(s, loc)| (s, loc.to_i32_round())),
                    button,
                    location: canvas_pos,
                };

                if wants_move {
                    let grab = MoveSurfaceGrab {
                        start_data,
                        window: window.clone(),
                        initial_window_location,
                    };
                    if let Some(toplevel) = window.toplevel() {
                        keyboard.set_focus(self, Some(toplevel.wl_surface().clone()), serial);
                    }
                    pointer.set_grab(self, grab, serial, Focus::Clear);
                } else if wants_resize {
                    use crate::grabs::resize_grab::ResizeEdge;
                    use smithay::utils::Rectangle;

                    let initial_window_size = window.geometry().size;
                    let edges = ResizeEdge::BOTTOM_RIGHT;

                    let grab = ResizeSurfaceGrab::start(
                        start_data,
                        window.clone(),
                        edges,
                        Rectangle::new(initial_window_location, initial_window_size),
                    );
                    if let Some(toplevel) = window.toplevel() {
                        keyboard.set_focus(self, Some(toplevel.wl_surface().clone()), serial);
                    }
                    pointer.set_grab(self, grab, serial, Focus::Clear);
                }
                return;
            }
        }

        if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
            // Click focus
            let (cx, cy) = self
                .viewport
                .screen_to_canvas(self.cursor_pos.x, self.cursor_pos.y);
            let canvas_pos: Point<f64, Logical> = Point::from((cx, cy));

            use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};
            let layer_hit =
                self.layer_surface_under(self.cursor_pos, &[Layer::Overlay, Layer::Top]);
            if let Some((surface, _, interactivity)) = layer_hit {
                // Clicks on bars/launchers don't change window focus.
                if interactivity != KeyboardInteractivity::None {
                    keyboard.set_focus(self, Some(surface), serial);
                }
            } else if let Some((window, _loc)) = self
                .space
                .element_under(canvas_pos)
                .map(|(w, l)| (w.clone(), l))
            {
                self.space.raise_element(&window, true);
                if let Some(toplevel) = window.toplevel() {
                    keyboard.set_focus(self, Some(toplevel.wl_surface().clone()), serial);
                }
                self.update_focus_history(&window);
                self.space.elements().for_each(|window| {
                    if let Some(toplevel) = window.toplevel() {
                        toplevel.send_pending_configure();
                    }
                });
            } else {
                self.space.elements().for_each(|window| {
                    window.set_activated(false);
                    if let Some(toplevel) = window.toplevel() {
                        toplevel.send_pending_configure();
                    }
                });
                keyboard.set_focus(self, Option::<WlSurface>::None, serial);
                self.active_focus = false;
            }
        }

        pointer.button(
            self,
            &ButtonEvent {
                button,
                state: button_state,
                serial,
                time: Event::time_msec(&event),
            },
        );
        pointer.frame(self);
    }

    fn handle_pointer_axis<I: InputBackend>(&mut self, event: impl PointerAxisEvent<I>) {
        let source = event.source();

        let horizontal_amount = event
            .amount(Axis::Horizontal)
            .unwrap_or_else(|| event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.);
        let vertical_amount = event
            .amount(Axis::Vertical)
            .unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.);

        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let modifiers = keyboard.modifier_state();

        let (cx, cy) = self
            .viewport
            .screen_to_canvas(self.cursor_pos.x, self.cursor_pos.y);
        let canvas_pos: Point<f64, Logical> = Point::from((cx, cy));
        let over_window = self.space.element_under(canvas_pos).is_some();

        // Zoom at the cursor: Super/Alt + scroll anywhere, Ctrl + scroll on
        // empty canvas (over a window Ctrl+scroll belongs to the app).
        if modifiers.logo || modifiers.alt || (modifiers.ctrl && !over_window) {
            // Proportional so wheels (15/notch) and touchpads both feel right.
            let factor = (-vertical_amount * 0.008).exp().clamp(0.7, 1.4);
            self.pan_momentum.stop();
            self.viewport.zoom_target = None;
            self.viewport
                .zoom_at(self.cursor_pos.x, self.cursor_pos.y, factor);
            return;
        }

        // Scroll over the dock/minimap does nothing; on empty canvas it pans.
        if self.over_ui(self.cursor_pos.x, self.cursor_pos.y) {
            return;
        }

        if !over_window {
            // Pan the viewport
            self.viewport.pan(-horizontal_amount, -vertical_amount);
            self.pan_momentum
                .accumulate(-horizontal_amount, -vertical_amount, Instant::now());

            // If finger lifted, launch momentum
            if source == AxisSource::Finger {
                let h_stopped = event.amount(Axis::Horizontal) == Some(0.0);
                let v_stopped = event.amount(Axis::Vertical) == Some(0.0);
                if h_stopped && v_stopped {
                    self.pan_momentum.launch();
                }
            }
            return;
        }

        // Normal scroll — forward to focused client
        let horizontal_amount_discrete = event.amount_v120(Axis::Horizontal);
        let vertical_amount_discrete = event.amount_v120(Axis::Vertical);

        let mut frame = AxisFrame::new(Event::time_msec(&event)).source(source);
        if horizontal_amount != 0.0 {
            frame = frame.value(Axis::Horizontal, horizontal_amount);
            if let Some(discrete) = horizontal_amount_discrete {
                frame = frame.v120(Axis::Horizontal, discrete as i32);
            }
        }
        if vertical_amount != 0.0 {
            frame = frame.value(Axis::Vertical, vertical_amount);
            if let Some(discrete) = vertical_amount_discrete {
                frame = frame.v120(Axis::Vertical, discrete as i32);
            }
        }

        if source == AxisSource::Finger {
            if event.amount(Axis::Horizontal) == Some(0.0) {
                frame = frame.stop(Axis::Horizontal);
            }
            if event.amount(Axis::Vertical) == Some(0.0) {
                frame = frame.stop(Axis::Vertical);
            }
        }

        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    // ------------------------------------------------------------------
    // Trackpad gesture handlers
    // ------------------------------------------------------------------

    fn handle_gesture_swipe_begin<I: InputBackend>(
        &mut self,
        event: impl GestureSwipeBeginEvent<I>,
    ) {
        self.pan_momentum.stop();
        self.gesture_swipe_fingers = event.fingers();
    }

    fn handle_gesture_swipe_update<I: InputBackend>(
        &mut self,
        event: impl GestureSwipeUpdateEvent<I>,
    ) {
        // 3-finger swipe → pan the canvas.
        // 2-finger scroll is reported separately as pointer axis events.
        if self.gesture_swipe_fingers >= 3 {
            let speed = self.config.scroll.speed;
            let dx = event.delta().x * speed;
            let dy = event.delta().y * speed;
            self.viewport.pan(dx, dy);
            self.pan_momentum.accumulate(dx, dy, Instant::now());
        }
    }

    fn handle_gesture_swipe_end<I: InputBackend>(
        &mut self,
        _event: impl GestureSwipeEndEvent<I>,
    ) {
        self.pan_momentum.launch();
    }

    fn handle_gesture_pinch_begin<I: InputBackend>(
        &mut self,
        _event: impl GesturePinchBeginEvent<I>,
    ) {
        self.gesture_pinch_last_scale = 1.0;
    }

    fn handle_gesture_pinch_update<I: InputBackend>(
        &mut self,
        event: impl GesturePinchUpdateEvent<I>,
    ) {
        // scale() is the cumulative scale since gesture began.
        // Compute relative factor compared to previous frame.
        let cumulative = event.scale();
        let relative = if self.gesture_pinch_last_scale > 0.001 {
            cumulative / self.gesture_pinch_last_scale
        } else {
            1.0
        };
        self.gesture_pinch_last_scale = cumulative;

        // Clamp to avoid wild jumps (e.g. first frame from 0)
        let factor = relative.max(0.9).min(1.1);
        self.viewport
            .zoom_at(self.cursor_pos.x, self.cursor_pos.y, factor);
    }
}
