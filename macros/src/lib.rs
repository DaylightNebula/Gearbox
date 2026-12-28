//! Attribute macros for building [`gearbox`](https://github.com/DaylightNebula/Gearbox) plugins.
//!
//! The generated code refers to `::gearbox`, so use these through the re-exports in
//! `gearbox` rather than depending on this crate directly.

use proc_macro::TokenStream;
use syn::{ItemFn, ItemStruct, parse_macro_input};

mod plugin;
mod system;

/// Implements `Plugin` for a struct, adding every [`#[system]`](macro@system) that names it.
///
/// Takes these options in any order, each a list in parentheses:
///
/// - `plugins(EguiPlugin, ..)`: plugins to add first.
/// - `resources(Score::default(), ..)`: resources to add next.
/// - `build(function)`: a `fn(Self, App) -> App` called after that, for anything else, such
///   as setup that uses the plugin's fields.
///
/// The plugin's systems are added last. The struct can't be generic.
#[proc_macro_attribute]
pub fn plugin(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(args as plugin::PluginArgs);
    let item = parse_macro_input!(item as ItemStruct);
    plugin::expand(args, item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Adds a function to a plugin as a system: `#[system(plugin, schedule, [tags], order, ..)]`.
///
/// - `plugin`: the plugin type. It must be built with [`#[plugin]`](macro@plugin), or call
///   `App::add_plugin_systems` itself.
/// - `schedule`: an `AppSchedule` variant, such as `Update` or `Render`.
/// - `[tags]`: optional types to tag the system with, for `before_meta` and `after_meta`.
/// - `order`: any number of `SystemInstruction`s, such as `after(other)` or
///   `pin(SystemPin::End)`, which all apply.
///
/// The function itself is left as it is. Repeat the attribute to add it to more than one
/// schedule or plugin. It can't be generic, or a method.
#[proc_macro_attribute]
pub fn system(args: TokenStream, item: TokenStream) -> TokenStream {
    let args = parse_macro_input!(args as system::SystemArgs);
    let item = parse_macro_input!(item as ItemFn);
    system::expand(args, item)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
