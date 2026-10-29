#![allow(irrefutable_let_patterns)]

mod backend;
mod cursor;
mod grabs;
mod handlers;
mod input;
mod ipc;
mod render;
mod state;
mod ui;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
pub use state::CanvasWM;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();

    // Handle --check-config flag
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--check-config") {
        match canvaswm_config::Config::validate(None) {
            Ok(()) => {
                println!("Config is valid.");
                return Ok(());
            }
            Err(e) => {
                eprintln!("Config error: {e}");
                std::process::exit(1);
            }
        }
    }

    let mut event_loop: EventLoop<CanvasWM> = EventLoop::try_new()?;
    let display: Display<CanvasWM> = Display::new()?;
    let mut state = CanvasWM::new(&mut event_loop, display);

    let kind = backend::Kind::select(&args);
    tracing::info!("starting {kind:?} backend");
    match kind {
        backend::Kind::Udev => backend::udev::init(&mut event_loop, &mut state)?,
        backend::Kind::Winit => backend::winit::init(&mut event_loop, &mut state)?,
    }

    // Start XWayland for X11 application compatibility.
    start_xwayland(&mut event_loop, &mut state);

    // Set WAYLAND_DISPLAY so child processes connect to us
    std::env::set_var("WAYLAND_DISPLAY", &state.socket_name);

    // Ensure terminals get proper color support (standard Wayland compositor practice)
    if std::env::var_os("TERM").is_none() {
        std::env::set_var("TERM", "xterm-256color");
    }
    if std::env::var_os("COLORTERM").is_none() {
        std::env::set_var("COLORTERM", "truecolor");
    }

    // Force Wayland backend for toolkit apps (prevents them falling back to X11)
    std::env::set_var("GDK_BACKEND", "wayland");
    std::env::set_var("QT_QPA_PLATFORM", "wayland");
    std::env::set_var("SDL_VIDEODRIVER", "wayland");
    std::env::set_var("MOZ_ENABLE_WAYLAND", "1");
    // Remove DISPLAY so X11 apps don't try to connect to host X server
    std::env::remove_var("DISPLAY");

    // Set env vars from config (can override the defaults above)
    for (k, v) in &state.config.env {
        std::env::set_var(k, v);
    }

    println!("╔════════════════════════════════════════════════════════╗");
    println!("║           CanvasWM — Infinite Canvas Compositor       ║");
    println!("╠════════════════════════════════════════════════════════╣");
    println!("║  Super+Return       Open terminal                     ║");
    println!("║  Super+D            Open app launcher                 ║");
    println!("║  Super+Q            Close focused window              ║");
    println!("║  Super+LMB drag     Pan viewport                      ║");
    println!("║  Super+Scroll       Zoom at cursor                    ║");
    println!("║  Super+=/-          Zoom in / out                     ║");
    println!("║  Super+W            Zoom-to-fit (overview)            ║");
    println!("║  Super+C            Center focused window             ║");
    println!("║  Super+F            Toggle fullscreen                 ║");
    println!("║  Super+Arrow        Navigate to window                ║");
    println!("║  Super+Home         Home toggle                       ║");
    println!("║  Super+R            Reload config                     ║");
    println!("║  Super+1..4         Jump to canvas anchor             ║");
    println!("║  Super+L            Lock screen                       ║");
    println!("║  Alt+Tab            Cycle windows                     ║");
    println!("║  Super+0            Reset viewport                    ║");
    println!("║  Alt+LMB drag       Move window                       ║");
    println!("║  MMB drag           Move window (nested mode)         ║");
    println!("║  Alt+RMB drag       Resize window                     ║");
    println!("║  3-finger swipe     Pan canvas (trackpad)             ║");
    println!("║  2-finger pinch     Zoom canvas (trackpad)            ║");
    println!("║  Super+Escape       Quit                              ║");
    println!("╚════════════════════════════════════════════════════════╝");
    println!();
    println!("Wayland socket: {:?}", state.socket_name);

    // Run autostart commands from config
    for cmd in &state.config.autostart {
        if let Err(e) = std::process::Command::new("sh").arg("-c").arg(cmd).spawn() {
            tracing::warn!("Autostart failed for '{}': {}", cmd, e);
        }
    }

    // Spawn a default client if requested via CLI (or auto-spawn terminal)
    spawn_client();

    event_loop.run(None, &mut state, |state| {
        // Deliver replies to clients promptly, not just after a render.
        let _ = state.display_handle.flush_clients();
    })?;

    crate::ipc::cleanup();
    Ok(())
}

fn init_logging() {
    if let Ok(env_filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    } else {
        tracing_subscriber::fmt().init();
    }
}

fn spawn_client() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--no-spawn") {
        return;
    }
    let command = args
        .iter()
        .position(|a| a == "-c" || a == "--command")
        .and_then(|i| args.get(i + 1));

    match command {
        Some(command) => {
            if let Err(e) = std::process::Command::new("sh").arg("-c").arg(command).spawn() {
                tracing::warn!("failed to spawn '{command}': {e}");
            }
        }
        None => {
            for term in &["alacritty", "foot", "kitty"] {
                if std::process::Command::new(term).spawn().is_ok() {
                    return;
                }
            }
        }
    }
}

/// Start XWayland and register its event source with the event loop.
///
/// When XWayland is ready, the `XWaylandEvent::Ready` callback creates an
/// `X11Wm` and stores it in `state.xwm`. X11 applications then go through
/// the `XwmHandler` impl in `handlers/xwayland.rs`.
fn start_xwayland(event_loop: &mut EventLoop<'static, CanvasWM>, state: &mut CanvasWM) {
    use smithay::xwayland::{XWayland, XWaylandEvent};

    let (xwayland, client) = match XWayland::spawn(
        &state.display_handle,
        None,
        std::iter::empty::<(String, String)>(),
        true,
        std::process::Stdio::null(),
        std::process::Stdio::null(),
        |_user_data| {},
    ) {
        Ok(pair) => pair,
        Err(e) => {
            tracing::warn!("Failed to start XWayland: {e}");
            return;
        }
    };

    let loop_handle = event_loop.handle();
    if let Err(e) = loop_handle.insert_source(xwayland, move |event, _, state| match event {
        XWaylandEvent::Ready {
            x11_socket,
            display_number,
        } => {
            std::env::set_var("DISPLAY", format!(":{display_number}"));
            match smithay::xwayland::X11Wm::start_wm(
                state.loop_handle.clone(),
                x11_socket,
                client.clone(),
            ) {
                Ok(wm) => {
                    tracing::info!("X11Wm started for DISPLAY=:{display_number}");
                    state.xwm = Some(wm);
                }
                Err(e) => {
                    tracing::error!("Failed to start X11Wm: {e}");
                }
            }
        }
        XWaylandEvent::Error => {
            tracing::error!("XWayland crashed");
            state.xwm = None;
        }
    }) {
        tracing::error!("Failed to register XWayland event source: {e}");
    }
}
