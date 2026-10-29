//! udev / DRM-KMS backend — runs CanvasWM directly on a TTY.
//!
//! Pipeline:
//! - libseat opens a session (logind or seatd) and hands us device fds
//! - udev finds the primary GPU; we open it as a DRM device + GBM + EGL
//! - each connected connector gets a CRTC and a [`DrmCompositor`]
//! - frames are driven by page-flip (VBlank) events, with a timer fallback
//!   when nothing changed so animations keep ticking
//! - libinput delivers keyboard / mouse / touchpad events
//!
//! Only the first connected output is mapped to the canvas viewport; extra
//! outputs are lit with the same view (multi-monitor layout is future work).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Fourcc,
        },
        drm::{
            compositor::{DrmCompositor, FrameFlags},
            exporter::gbm::GbmFramebufferExporter,
            DrmDevice, DrmDeviceFd, DrmEvent, DrmNode, NodeType,
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::gles::GlesRenderer,
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{self, UdevBackend, UdevEvent},
    },
    output::{Mode as WlMode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            EventLoop, LoopHandle, RegistrationToken,
        },
        drm::control::{connector, crtc, Device as ControlDevice, ModeTypeFlags},
        input::Libinput,
        rustix::fs::OFlags,
        wayland_server::backend::GlobalId,
    },
    utils::{DeviceFd, Transform},
};

use crate::{render::RenderResources, CanvasWM};

type GbmDrmCompositor = DrmCompositor<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    (),
    DrmDeviceFd,
>;

/// Formats tried, in order, for the primary plane swapchain.
const COLOR_FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Xrgb8888];

/// Re-render interval when the last frame had no damage (≈60 Hz).
const IDLE_FRAME: Duration = Duration::from_millis(16);

struct OutputSurface {
    output: Output,
    connector: connector::Handle,
    compositor: GbmDrmCompositor,
    _global: GlobalId,
    /// A frame is queued and we're waiting for its VBlank.
    flip_pending: bool,
    /// When the last frame was rendered (for frame pacing).
    last_render: Instant,
    /// A timed re-render is already scheduled.
    timer_pending: bool,
}

struct Gpu {
    drm: DrmDevice,
    gbm: GbmDevice<DrmDeviceFd>,
    renderer: GlesRenderer,
    resources: RenderResources,
    surfaces: HashMap<crtc::Handle, OutputSurface>,
    /// CRTC of the output that drives the canvas viewport.
    primary: Option<crtc::Handle>,
    _token: RegistrationToken,
}

struct Udev {
    session: LibSeatSession,
    libinput: Libinput,
    gpu: Option<Gpu>,
    loop_handle: LoopHandle<'static, CanvasWM>,
}

type Shared = Rc<RefCell<Udev>>;

pub fn init(
    event_loop: &mut EventLoop<'static, CanvasWM>,
    state: &mut CanvasWM,
) -> Result<(), Box<dyn std::error::Error>> {
    let handle = event_loop.handle();

    // --- session ---
    let (session, notifier) =
        LibSeatSession::new().map_err(|e| format!("could not open a seat session: {e}"))?;
    tracing::info!("session opened on seat {}", session.seat());
    state.session = Some(session.clone());

    // --- input ---
    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&session.seat())
        .map_err(|_| "libinput: failed to assign seat")?;
    handle.insert_source(LibinputInputBackend::new(libinput.clone()), |event, _, state| {
        state.process_input_event(event);
    })?;

    let udev = Rc::new(RefCell::new(Udev {
        session: session.clone(),
        libinput,
        gpu: None,
        loop_handle: handle.clone(),
    }));

    // --- GPU ---
    let gpu_path = udev::primary_gpu(session.seat())
        .ok()
        .flatten()
        .or_else(|| {
            udev::all_gpus(session.seat())
                .ok()
                .and_then(|g| g.into_iter().next())
        })
        .ok_or("no GPU found")?;
    tracing::info!("primary GPU: {}", gpu_path.display());
    open_gpu(&udev, state, &gpu_path)?;

    // --- session pause / resume (VT switching) ---
    let u = udev.clone();
    handle.insert_source(notifier, move |event, _, state| match event {
        SessionEvent::PauseSession => {
            tracing::info!("session paused");
            let mut u = u.borrow_mut();
            u.libinput.suspend();
            if let Some(gpu) = u.gpu.as_mut() {
                gpu.drm.pause();
            }
        }
        SessionEvent::ActivateSession => {
            tracing::info!("session resumed");
            let crtcs = {
                let mut ub = u.borrow_mut();
                if ub.libinput.resume().is_err() {
                    tracing::error!("libinput: failed to resume");
                }
                let Some(gpu) = ub.gpu.as_mut() else { return };
                if let Err(e) = gpu.drm.activate(false) {
                    tracing::error!("DRM: failed to re-activate: {e}");
                }
                for s in gpu.surfaces.values_mut() {
                    if let Err(e) = s.compositor.reset_state() {
                        tracing::warn!("DRM: reset_state failed: {e}");
                    }
                    s.flip_pending = false;
                }
                gpu.surfaces.keys().copied().collect::<Vec<_>>()
            };
            for crtc in crtcs {
                render(&u, state, crtc);
            }
        }
    })?;

    // --- hotplug: re-read modes when a connector changes (QEMU window resize) ---
    let u = udev.clone();
    handle.insert_source(UdevBackend::new(session.seat())?, move |event, _, state| {
        if let UdevEvent::Changed { .. } = event {
            on_connectors_changed(&u, state);
        }
    })?;

    // Kick off the first frame on every output.
    let crtcs: Vec<_> = udev
        .borrow()
        .gpu
        .as_ref()
        .map(|g| g.surfaces.keys().copied().collect())
        .unwrap_or_default();
    if crtcs.is_empty() {
        return Err("no connected display found".into());
    }
    for crtc in crtcs {
        render(&udev, state, crtc);
    }
    Ok(())
}

fn open_gpu(udev: &Shared, state: &mut CanvasWM, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut u = udev.borrow_mut();
    let fd = u.session.open(
        path,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
    )?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    use_legacy_kms_on_virtio(&fd);
    let (drm, notifier) = DrmDevice::new(fd.clone(), true)?;
    let gbm = GbmDevice::new(fd)?;

    // SAFETY: the GBM device outlives the EGL display (both live in `Gpu`).
    let egl = unsafe { EGLDisplay::new(gbm.clone())? };
    let ctx = EGLContext::new(&egl)?;
    // SAFETY: context is current-able on this thread only; we never share it.
    let mut renderer = unsafe { GlesRenderer::new(ctx)? };
    if let Ok(node) = DrmNode::from_path(path) {
        let render_node = node.node_with_type(NodeType::Render).and_then(Result::ok);
        tracing::info!("GPU nodes: primary={node} render={render_node:?}");
    }
    let resources = RenderResources::new(&mut renderer, state);

    let u2 = udev.clone();
    let token = u.loop_handle.insert_source(notifier, move |event, _meta, state| match event {
        DrmEvent::VBlank(crtc) => on_vblank(&u2, state, crtc),
        DrmEvent::Error(e) => tracing::error!("DRM error: {e}"),
    })?;

    let mut gpu = Gpu {
        drm,
        gbm,
        renderer,
        resources,
        surfaces: HashMap::new(),
        primary: None,
        _token: token,
    };
    setup_outputs(&mut gpu, state)?;
    u.gpu = Some(gpu);
    Ok(())
}

/// Light up every connected connector.
fn setup_outputs(gpu: &mut Gpu, state: &mut CanvasWM) -> Result<(), Box<dyn std::error::Error>> {
    let res = gpu.drm.resource_handles()?;
    let mut used: HashSet<crtc::Handle> = gpu.surfaces.keys().copied().collect();

    for &conn in res.connectors() {
        let Ok(info) = gpu.drm.get_connector(conn, false) else { continue };
        if info.state() != connector::State::Connected {
            continue;
        }
        let Some(mode) = preferred_mode(&info) else { continue };

        let crtc = info
            .encoders()
            .iter()
            .filter_map(|&e| gpu.drm.get_encoder(e).ok())
            .flat_map(|enc| res.filter_crtcs(enc.possible_crtcs()))
            .find(|c| !used.contains(c));
        let Some(crtc) = crtc else {
            tracing::warn!("no free CRTC for connector {:?}", info.interface());
            continue;
        };
        used.insert(crtc);

        let name = format!("{}-{}", info.interface().as_str(), info.interface_id());
        let (w_mm, h_mm) = info.size().unwrap_or((0, 0));
        let output = Output::new(
            name.clone(),
            PhysicalProperties {
                size: (w_mm as i32, h_mm as i32).into(),
                subpixel: Subpixel::Unknown,
                make: "CanvasWM".into(),
                model: name.clone(),
            },
        );
        let wl_mode = WlMode::from(mode);
        output.change_current_state(Some(wl_mode), Some(Transform::Normal), None, Some((0, 0).into()));
        output.set_preferred(wl_mode);
        let global = output.create_global::<CanvasWM>(&state.display_handle);

        let surface = gpu.drm.create_surface(crtc, mode, &[conn])?;
        let allocator = GbmAllocator::new(
            gpu.gbm.clone(),
            GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
        );
        let exporter = GbmFramebufferExporter::new(gpu.gbm.clone(), None);
        let renderer_formats = gpu.renderer.egl_context().dmabuf_render_formats().clone();
        let compositor = DrmCompositor::new(
            &output,
            surface,
            None,
            allocator,
            exporter,
            COLOR_FORMATS,
            renderer_formats,
            gpu.drm.cursor_size(),
            Some(gpu.gbm.clone()),
        )?;

        // The first output drives the canvas viewport size.
        if gpu.primary.is_none() {
            gpu.primary = Some(crtc);
            state
                .viewport
                .resize(wl_mode.size.w as f64, wl_mode.size.h as f64);
        }
        state.space.map_output(&output, (0, 0));
        tracing::info!(
            "output {name}: {}x{}@{:.2}Hz on {crtc:?}",
            wl_mode.size.w,
            wl_mode.size.h,
            wl_mode.refresh as f64 / 1000.0
        );

        gpu.surfaces.insert(
            crtc,
            OutputSurface {
                output,
                connector: conn,
                compositor,
                _global: global,
                flip_pending: false,
                timer_pending: false,
                last_render: Instant::now(),
            },
        );
    }
    Ok(())
}

fn preferred_mode(info: &connector::Info) -> Option<smithay::reexports::drm::control::Mode> {
    info.modes()
        .iter()
        .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| info.modes().first())
        .copied()
}

/// A connector changed (e.g. QEMU window resized): switch to its new
/// preferred mode.
fn on_connectors_changed(udev: &Shared, state: &mut CanvasWM) {
    let crtcs = {
        let mut u = udev.borrow_mut();
        let Some(gpu) = u.gpu.as_mut() else { return };
        let mut changed = Vec::new();
        let first = gpu.primary;
        for (crtc, s) in gpu.surfaces.iter_mut() {
            let Ok(info) = gpu.drm.get_connector(s.connector, true) else { continue };
            let Some(mode) = preferred_mode(&info) else { continue };
            if s.compositor.pending_mode() == mode {
                continue;
            }
            if let Err(e) = s.compositor.use_mode(mode) {
                tracing::warn!("mode switch failed: {e}");
                continue;
            }
            let wl_mode = WlMode::from(mode);
            s.output.change_current_state(Some(wl_mode), None, None, None);
            s.output.set_preferred(wl_mode);
            if Some(*crtc) == first {
                state
                    .viewport
                    .resize(wl_mode.size.w as f64, wl_mode.size.h as f64);
            }
            tracing::info!("output {}: now {}x{}", s.output.name(), wl_mode.size.w, wl_mode.size.h);
            changed.push(*crtc);
        }
        changed
    };
    for crtc in crtcs {
        render(udev, state, crtc);
    }
}

fn on_vblank(udev: &Shared, state: &mut CanvasWM, crtc: crtc::Handle) {
    let delay = {
        let mut u = udev.borrow_mut();
        let Some(s) = u.gpu.as_mut().and_then(|g| g.surfaces.get_mut(&crtc)) else {
            return;
        };
        if let Err(e) = s.compositor.frame_submitted() {
            tracing::warn!("frame_submitted: {e}");
        }
        s.flip_pending = false;
        // Some drivers (virtio-gpu) complete flips instantly; never render
        // faster than the mode's refresh rate.
        let refresh = s.output.current_mode().map(|m| m.refresh).unwrap_or(60_000).max(1);
        let interval = Duration::from_micros(1_000_000_000 / refresh as u64);
        interval.saturating_sub(s.last_render.elapsed())
    };
    if delay.is_zero() {
        render(udev, state, crtc);
    } else {
        schedule_render(udev, crtc, delay);
    }
}

/// Render `crtc` after `delay`, unless a render is already scheduled.
fn schedule_render(udev: &Shared, crtc: crtc::Handle, delay: Duration) {
    {
        let mut u = udev.borrow_mut();
        let Some(s) = u.gpu.as_mut().and_then(|g| g.surfaces.get_mut(&crtc)) else {
            return;
        };
        if s.timer_pending {
            return;
        }
        s.timer_pending = true;
    }
    let u = udev.clone();
    let handle = udev.borrow().loop_handle.clone();
    let _ = handle.insert_source(Timer::from_duration(delay), move |_, _, state| {
        if let Some(s) = u.borrow_mut().gpu.as_mut().and_then(|g| g.surfaces.get_mut(&crtc)) {
            s.timer_pending = false;
        }
        render(&u, state, crtc);
        TimeoutAction::Drop
    });
}

/// Render one frame on `crtc` if no flip is outstanding.
fn render(udev: &Shared, state: &mut CanvasWM, crtc: crtc::Handle) {
    let queued = {
        let mut u = udev.borrow_mut();
        let Some(gpu) = u.gpu.as_mut() else { return };
        if !gpu.drm.is_active() {
            return;
        }
        let Gpu {
            renderer,
            resources,
            surfaces,
            ..
        } = gpu;
        let Some(s) = surfaces.get_mut(&crtc) else { return };
        if s.flip_pending {
            return;
        }
        s.last_render = Instant::now();

        state.tick_frame();
        let size = s
            .output
            .current_mode()
            .map(|m| (m.size.w, m.size.h))
            .unwrap_or((1280, 800));
        let elements =
            crate::render::compose_frame(state, renderer, &s.output, size, resources, true);

        let queued = match s.compositor.render_frame(
            renderer,
            &elements,
            state.config.background.color,
            FrameFlags::DEFAULT,
        ) {
            Ok(result) if !result.is_empty => match s.compositor.queue_frame(()) {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("queue_frame failed: {e}");
                    false
                }
            },
            Ok(_) => false,
            Err(e) => {
                tracing::warn!("render_frame failed: {e}");
                false
            }
        };
        tracing::trace!(
            "frame: {} elements in {:?}, queued={queued}",
            elements.len(),
            s.last_render.elapsed()
        );
        s.flip_pending = queued;
        state.post_frame(&s.output);
        queued
    };

    // Nothing changed: poll again shortly so animations / new commits show up.
    if !queued {
        schedule_render(udev, crtc, IDLE_FRAME);
    }
}

/// virtio-gpu (2D) only copies the FB_DAMAGE_CLIPS rectangles of a flipped
/// buffer to the host. With a multi-buffer swapchain that leaves stale or
/// black areas on screen, so on that driver we use the legacy KMS path,
/// which flips without damage clips (whole-buffer transfer).
fn use_legacy_kms_on_virtio(fd: &DrmDeviceFd) {
    use smithay::reexports::drm::Device as _;
    let driver = fd
        .get_driver()
        .map(|d| d.name().to_string_lossy().into_owned())
        .unwrap_or_default();
    tracing::info!("DRM driver: {driver}");
    if driver == "virtio_gpu" && std::env::var_os("SMITHAY_USE_LEGACY").is_none() {
        tracing::info!("virtio-gpu detected: using legacy KMS (full-buffer flips)");
        std::env::set_var("SMITHAY_USE_LEGACY", "1");
    }
}
