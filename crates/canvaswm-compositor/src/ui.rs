//! Screen-space UI shared by rendering and input: the left dock and the
//! minimap. Both sides call the same layout functions, so what you click
//! is exactly what was drawn.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::atomic::{AtomicU64, Ordering},
};

use smithay::desktop::Window;

use canvaswm_render::{
    dock::{self, DockEntry, DockLayout},
    minimap::{self, MinimapLayout, MinimapWindow},
};

use crate::{state::window_app_id_title, CanvasWM};

/// Stable per-window id, assigned on first use.
struct WindowId(u64);

pub fn window_id(window: &Window) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    window
        .user_data()
        .get_or_insert(|| WindowId(NEXT.fetch_add(1, Ordering::Relaxed)))
        .0
}

impl CanvasWM {
    pub fn screen_size(&self) -> (i32, i32) {
        (self.viewport.width as i32, self.viewport.height as i32)
    }

    pub fn focused_window(&self) -> Option<&Window> {
        if self.active_focus {
            self.focus_history.first()
        } else {
            None
        }
    }

    /// Windows in dock order (creation order, so tiles don't jump around
    /// when focus changes).
    pub fn dock_windows(&self) -> Vec<Window> {
        let mut windows: Vec<Window> = self.space.elements().cloned().collect();
        windows.sort_by_key(window_id);
        windows
    }

    pub fn dock_layout(&self) -> DockLayout {
        dock::layout(self.screen_size(), self.space.elements().count())
    }

    pub fn dock_entries(&self) -> Vec<DockEntry> {
        let focused = self.focused_window();
        self.dock_windows()
            .iter()
            .map(|w| {
                let (app_id, title) = window_app_id_title(w);
                let name = if app_id.is_empty() { title } else { app_id };
                // Use the last dotted segment: "org.gnome.Nautilus" -> "N".
                let short = name.rsplit('.').next().unwrap_or(&name);
                let label = short
                    .chars()
                    .find(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_uppercase())
                    .unwrap_or('?');
                let mut h = DefaultHasher::new();
                name.hash(&mut h);
                DockEntry {
                    label,
                    color_seed: h.finish(),
                    focused: focused == Some(w),
                }
            })
            .collect()
    }

    pub fn minimap_windows(&self) -> Vec<MinimapWindow> {
        let focused = self.focused_window();
        self.space
            .elements()
            .filter_map(|w| {
                let loc = self.space.element_location(w)?;
                let size = w.geometry().size;
                Some(MinimapWindow {
                    x: loc.x as f64,
                    y: loc.y as f64,
                    w: size.w as f64,
                    h: size.h as f64,
                    focused: focused == Some(w),
                })
            })
            .collect()
    }

    pub fn minimap_layout(&self) -> Option<MinimapLayout> {
        minimap::layout(&self.viewport, self.screen_size(), &self.minimap_windows())
    }

    /// Focus `window`, raise it and fly the camera to it.
    pub fn focus_and_center(&mut self, window: &Window) {
        self.space.raise_element(window, true);
        if let Some(toplevel) = window.toplevel() {
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            if let Some(keyboard) = self.seat.get_keyboard() {
                keyboard.set_focus(self, Some(toplevel.wl_surface().clone()), serial);
            }
        }
        self.update_focus_history(window);
        if let Some(loc) = self.space.element_location(window) {
            let size = window.geometry().size;
            self.viewport.animate_to(
                loc.x as f64 + size.w as f64 / 2.0,
                loc.y as f64 + size.h as f64 / 2.0,
            );
        }
    }
}
