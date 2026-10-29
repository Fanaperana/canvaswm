//! Winit backend — runs CanvasWM as a window inside another compositor.
//!
//! Handy for development (`cargo run` from a desktop session, including
//! WSLg). The host compositor draws the mouse cursor, so we don't.

use smithay::{
    backend::{
        renderer::damage::OutputDamageTracker,
        winit::{self, WinitEvent},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::calloop::EventLoop,
    utils::{Rectangle, Transform},
};

use crate::{render, CanvasWM};

/// Output refresh rate hint (milli-Hz).
const REFRESH_RATE: i32 = 60_000;

pub fn init(
    event_loop: &mut EventLoop<'static, CanvasWM>,
    state: &mut CanvasWM,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut backend, winit) = winit::init()?;

    let mode = Mode {
        size: backend.window_size(),
        refresh: REFRESH_RATE,
    };
    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "CanvasWM".into(),
            model: "Winit".into(),
        },
    );
    let _global = output.create_global::<CanvasWM>(&state.display_handle);
    // GL renders upside-down relative to the winit window; Flipped180 fixes it.
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));
    state
        .viewport
        .resize(mode.size.w as f64, mode.size.h as f64);

    let resources = {
        let (renderer, _) = backend.bind()?;
        render::RenderResources::new(renderer, state)
    };
    let mut damage_tracker = OutputDamageTracker::from_output(&output);

    event_loop
        .handle()
        .insert_source(winit, move |event, _, state| match event {
            WinitEvent::Resized { size, .. } => {
                output.change_current_state(
                    Some(Mode {
                        size,
                        refresh: REFRESH_RATE,
                    }),
                    None,
                    None,
                    None,
                );
                state.viewport.resize(size.w as f64, size.h as f64);
            }
            WinitEvent::Input(event) => state.process_input_event(event),
            WinitEvent::Redraw => {
                state.tick_frame();

                let size = backend.window_size();
                {
                    let Ok((renderer, mut framebuffer)) = backend.bind() else {
                        tracing::error!("winit: failed to bind renderer");
                        return;
                    };
                    let elements = render::compose_frame(
                        state,
                        renderer,
                        &output,
                        (size.w, size.h),
                        &resources,
                        false,
                    );
                    if let Err(e) = damage_tracker.render_output(
                        renderer,
                        &mut framebuffer,
                        0,
                        &elements,
                        state.config.background.color,
                    ) {
                        tracing::error!("winit: render failed: {e:?}");
                    }
                }
                if let Err(e) = backend.submit(Some(&[Rectangle::from_size(size)])) {
                    tracing::error!("winit: submit failed: {e}");
                }

                state.post_frame(&output);
                backend.window().request_redraw();
            }
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            _ => (),
        })?;

    Ok(())
}
