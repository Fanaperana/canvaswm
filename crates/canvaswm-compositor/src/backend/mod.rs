//! Display/input backends.
//!
//! - [`winit`]: nested inside another Wayland/X11 session (development).
//! - [`udev`]: native DRM/KMS on a TTY (real hardware, VMs).

pub mod udev;
pub mod winit;

/// Which backend to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Winit,
    Udev,
}

impl Kind {
    /// `--backend=<name>` wins; otherwise run nested when a parent display
    /// server is present, and natively on a bare TTY.
    pub fn select(args: &[String]) -> Self {
        for a in args {
            match a.as_str() {
                "--backend=udev" | "--backend=drm" | "--drm" | "--udev" => return Self::Udev,
                "--backend=winit" | "--winit" => return Self::Winit,
                _ => {}
            }
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some() {
            Self::Winit
        } else {
            Self::Udev
        }
    }
}
