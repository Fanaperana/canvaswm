use crate::CanvasWM;
use smithay::{
    delegate_xdg_decoration,
    wayland::shell::xdg::{
        decoration::XdgDecorationHandler,
        ToplevelSurface,
    },
};

impl XdgDecorationHandler for CanvasWM {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;

        // If config says "server", prefer SSD; otherwise let client decide
        let mode = if self.config.decorations.mode == "server" {
            Mode::ServerSide
        } else {
            Mode::ClientSide
        };
        set_decoration_mode(&toplevel, mode);
    }

    fn request_mode(
        &mut self,
        toplevel: ToplevelSurface,
        mode: smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    ) {
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;

        // In SSD mode, always override to server-side
        let mode = if self.config.decorations.mode == "server" {
            Mode::ServerSide
        } else {
            mode
        };
        set_decoration_mode(&toplevel, mode);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;

        let mode = if self.config.decorations.mode == "server" {
            Mode::ServerSide
        } else {
            Mode::ClientSide
        };
        set_decoration_mode(&toplevel, mode);
    }
}

delegate_xdg_decoration!(CanvasWM);

/// Update the pending decoration mode, configuring only if the client has
/// already received its initial configure (sending one earlier is a
/// protocol violation and would swallow the real initial configure).
fn set_decoration_mode(
    toplevel: &ToplevelSurface,
    mode: smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
) {
    toplevel.with_pending_state(|state| {
        state.decoration_mode = Some(mode);
    });
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}
