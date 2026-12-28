//! `egui` debug UI for Gearbox, see [`EguiPlugin`].

#![recursion_limit = "256"]

// the plugin macros generate `::gearbox` paths, which are all in `gearbox_core`
extern crate gearbox_core as gearbox;

use anarchy::{Event, Res, ResMut, Resource, SystemPin, World, pin};
use magician_vgpu::{LoadOp, PassAttachment, PassTarget, StoreOp};

use gearbox_core::{Frame, Graphics, WindowEvent, plugin, system};

pub use egui;

#[cfg(feature = "dbg-schedules")]
mod debug;

/// Plugin that wires up `egui` rendering. Sets up an [`EguiCtx`] resource on render startup,
/// then begins and ends an egui pass around every render frame so systems can draw egui UI
/// during the normal render schedule.
#[plugin]
pub struct EguiPlugin;

/// Resource bundling the `egui` context, `winit` integration state, and `wgpu` renderer used
/// to draw UI each frame. Inserted by [`EguiPlugin`]; use `context` to build UI in your own
/// render systems (see the crate-level example).
#[derive(Resource)]
pub struct EguiCtx {
    pub context: egui::Context,
    /// The `winit` integration, `None` in a headless app, which has no window or input.
    pub state: Option<egui_winit::State>,
    pub renderer: egui_wgpu::Renderer
}

impl std::fmt::Debug for EguiCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EguiCtx").finish_non_exhaustive()
    }
}

#[system(EguiPlugin, RenderStartup)]
fn setup_egui(
    world: World,
    graphics: Res<Graphics>
) {
    // setup egui context, state, and renderer
    let context = egui::Context::default();
    let state = graphics.window().map(|window| egui_winit::State::new(
        context.clone(),
        egui::ViewportId::ROOT,
        window,
        Some(window.scale_factor() as f32),
        None, None
    ));
    let renderer = egui_wgpu::Renderer::new(
        graphics.device(),
        graphics.render_format(),
        egui_wgpu::RendererOptions::default()
    );

    world.insert_resource(EguiCtx {
        context, state, renderer
    });
}

// Pinned to the start of the render schedule so the egui pass is open before any other render system.
#[system(EguiPlugin, Render, pin(SystemPin::Start))]
fn start_egui_frame(
    graphics: Res<Graphics>,
    mut ctx: ResMut<EguiCtx>,
    window_events: Event<WindowEvent>
) {
    let ctx = &mut *ctx;
    let raw_input = match (&mut ctx.state, graphics.window()) {
        (Some(state), Some(window)) => {
            for event in window_events.read() {
                let _ = state.on_window_event(window, &event);
            }
            state.take_egui_input(window)
        }
        // headless: no input, just the size of the render target
        _ => egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(graphics.config().width as f32, graphics.config().height as f32)
            )),
            ..Default::default()
        },
    };
    ctx.context.begin_pass(raw_input);
}

// Pinned to the end of the render schedule so it captures UI drawn by every other render system.
#[system(EguiPlugin, Render, pin(SystemPin::End))]
fn end_egui_frame(
    graphics: Res<Graphics>,
    mut ctx: ResMut<EguiCtx>,
    mut frame: ResMut<Frame>,
) {
    let ctx = &mut *ctx;
    let full_output = ctx.context.end_pass();
    if let (Some(state), Some(window)) = (&mut ctx.state, graphics.window()) {
        state.handle_platform_output(window, full_output.platform_output);
    }

    let screen_descriptor = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [graphics.config().width, graphics.config().height],
        pixels_per_point: graphics.window().map_or(1.0, |window| window.scale_factor() as f32),
    };

    let primitives = ctx.context.tessellate(
        full_output.shapes,
        screen_descriptor.pixels_per_point,
    );

    for (id, image_delta) in &full_output.textures_delta.set {
        ctx.renderer.update_texture(graphics.device(), graphics.queue(), *id, image_delta);
    }

    let encoder = frame.encoder_mut();
    ctx.renderer.update_buffers(graphics.device(), graphics.queue(), encoder, &primitives, &screen_descriptor);

    {
        let mut pass = frame.init_pass(
            &[
                PassAttachment {
                    target: PassTarget::PassOutput,
                    load_op: LoadOp::Load,
                    store_op: StoreOp::Store
                }
            ],
            None
        );

        ctx.renderer.render(pass.pass_mut(), &primitives, &screen_descriptor);
    }

    for id in &full_output.textures_delta.free {
        ctx.renderer.free_texture(id);
    }
}
