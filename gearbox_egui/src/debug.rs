//! The window added by the `dbg-schedules` feature.

use anarchy::Res;
use gearbox_core::{RenderDeltaTime, UpdateDeltaTime, system};

use crate::{EguiCtx, EguiPlugin};

/// Shows the update and render rates in an egui window.
#[system(EguiPlugin, Render)]
fn dbg_schedules(
    egui: Res<EguiCtx>,
    update: Res<UpdateDeltaTime>,
    render: Res<RenderDeltaTime>
) {
    egui::Window::new("Schedules Debug").show(&egui.context, |ui| {
        ui.label("FPS Counters");
        ui.label(format!(" - Update -> {} FPS", 1.0 / update.0));
        ui.label(format!(" - Render -> {} FPS", 1.0 / render.0));
    });
}
