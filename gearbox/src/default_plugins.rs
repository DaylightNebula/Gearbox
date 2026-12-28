use crate::{App, Plugin};

/// Adds the plugins of every default feature that is on: `GearboxRenderPlugin` (`render`),
/// `UIPlugin` (`ui`) and `EguiPlugin` (`egui`).
///
/// Adding one of these plugins as well is fine, since an [`App`] only builds each plugin once.
/// `SkeletalMeshPlugin`, `PhysicsPlugin` and `WidgetPlugin` (which needs a font) are always
/// added by hand.
pub struct DefaultPlugins;

impl Plugin for DefaultPlugins {
    /// Adds each plugin whose feature is on to `app`.
    fn build(self, app: App) -> App {
        #[cfg(feature = "render")]
        let app = app.add_plugin(crate::GearboxRenderPlugin);
        #[cfg(feature = "ui")]
        let app = app.add_plugin(crate::ui::UIPlugin);
        #[cfg(feature = "egui")]
        let app = app.add_plugin(crate::EguiPlugin);
        app
    }
}

#[cfg(all(test, feature = "render", feature = "ui"))]
mod tests {
    use super::*;

    /// Checks for a resource from each plugin, after adding one of them twice.
    #[test]
    fn default_plugins_add_the_renderer_and_ui() {
        let app = App::new()
            .add_plugin(crate::GearboxRenderPlugin)
            .add_plugin(DefaultPlugins);
        assert!(app.world().has_resource::<crate::ClearColor>());
        assert!(app.world().has_resource::<crate::ui::UiInput>());
    }
}
