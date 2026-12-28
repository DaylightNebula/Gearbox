use std::any::TypeId;

use crate::App;

/// Represents a plugin that can be added to an `App`.  This is meant to allow
/// for condensing and standardizing sharing and adding functionality to an `App`.
///
/// Implement it by hand, or with [`#[plugin]`](macro@crate::plugin) and
/// [`#[system]`](macro@crate::system):
///
/// ```
/// # extern crate gearbox_core as gearbox;
/// use gearbox::{App, anarchy::*, plugin, system};
///
/// #[derive(Debug, Default, Resource)]
/// struct Score(u32);
///
/// /// Tags systems that change the score.
/// struct Scoring;
///
/// #[plugin(resources(Score::default()))]
/// struct ScorePlugin;
///
/// #[system(ScorePlugin, Update, [Scoring])]
/// fn add_point(mut score: ResMut<Score>) { score.0 += 1; }
///
/// #[system(ScorePlugin, Update, after(add_point))]
/// fn show_score(score: Res<Score>) { println!("score: {}", score.0); }
///
/// let app = App::new().add_plugin(ScorePlugin);
/// ```
pub trait Plugin {
    /// Consuming this plugin to add it to the given `App`.
    fn build(self, app: App) -> App;
}

/// A system submitted by [`#[system]`](macro@crate::system), collected with `inventory` by
/// [`App::add_plugin_systems`].
///
/// Fields:
/// * plugin: Gets the type of the plugin the system belongs to
/// * register: Adds the system to an app
#[doc(hidden)]
pub struct PluginSystem {
    pub plugin: fn() -> TypeId,
    pub register: fn(App) -> App
}

inventory::collect!(PluginSystem);

impl App {
    /// Add every system marked `#[system(P, ..)]`, wherever it is defined.
    ///
    /// [`#[plugin]`](macro@crate::plugin) calls this for you. Call it from a handwritten
    /// [`Plugin::build`] to use [`#[system]`](macro@crate::system) with that plugin. Systems
    /// are added in no particular order, so order them with instructions where it matters. A
    /// system that can't be added is reported by [`App::run`].
    pub fn add_plugin_systems<P: Plugin + 'static>(self) -> Self {
        inventory::iter::<PluginSystem>
            .into_iter()
            .filter(|system| (system.plugin)() == TypeId::of::<P>())
            .fold(self, |app, system| (system.register)(app))
    }
}
