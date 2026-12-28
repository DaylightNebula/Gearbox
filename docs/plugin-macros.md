# Building plugins with macros

Gearbox plugins used to be written as one `Plugin::build` function that listed every resource
and system. They are now built with two attribute macros: `#[plugin]` on the plugin struct and
`#[system]` on each system. This document covers what changed, how the macros work, and what to
watch for when changing a plugin. The README's "Plugins from macros" section is the short
usage guide.

## What changed

Before, a system's schedule and order were set far from the system itself:

```rust
pub struct PhysicsPlugin;
impl Plugin for PhysicsPlugin {
    fn build(self, app: App) -> App {
        app.add_resource(PhysicsEngine::new())
            .add_resource(PhysicsQueries::default())
            .on_update_with(update_engine_side, pin(SystemPin::End))
    }
}
```

Now they sit on the system:

```rust
#[plugin(resources(PhysicsEngine::new(), PhysicsQueries::default()))]
pub struct PhysicsPlugin;

#[system(PhysicsPlugin, Update, pin(SystemPin::End))]
fn update_engine_side(/* ... */) { /* ... */ }
```

- **All 13 built-in plugins were converted.** Each registers the same systems, order and
  resources as before.
- **Using a plugin is unchanged.** Apps still call `add_plugin`, and handwritten `Plugin`
  impls still work.
- **New public API:** `gearbox::plugin`, `gearbox::system` and `App::add_plugin_systems`.
- **New dependencies:** the `gearbox_core/macros/` crate (`gearbox_macros`) and `inventory`.

## How it works

A macro on a struct can't see functions defined elsewhere, so the systems register themselves:

1. `#[system]` leaves the function as it is, and submits a `PluginSystem` next to it with
   [`inventory`](https://docs.rs/inventory). It holds the plugin's type and a function that adds
   the system to an `App` through `App::add_system_raw`.
2. `#[plugin]` implements `Plugin`. Its `build` adds the `plugins(..)`, then the
   `resources(..)`, then calls the `build(..)` function if there is one, and finally calls
   `App::add_plugin_systems`.
3. `App::add_plugin_systems::<P>()` goes through everything submitted in the program and adds
   the systems whose plugin is `P`.

Systems of a plugin that is never added are never run. On wasm, `inventory` relies on
constructors that the linker calls, which needed no extra setup in Node or in a browser.

| Part | Where |
| --- | --- |
| Parsing and code generation | `gearbox_core/macros/src/plugin.rs`, `gearbox_core/macros/src/system.rs` |
| `PluginSystem` and `add_plugin_systems` | `gearbox_core/src/plugin.rs` |
| Tests, native and wasm | `gearbox_core/src/app.rs` |

The generated code names `::gearbox`, which is the facade crate in an app. Gearbox's own crates
sit below the facade, so each one that uses the macros has `extern crate gearbox_core as gearbox;`
in its `lib.rs`, and `gearbox_core` itself has `extern crate self as gearbox;`. Everything the
generated code uses must therefore be exported by `gearbox_core`.

## Things to watch for

- **Only instructions set the order.** Systems are collected in no particular order, so where
  a function sits in a file means nothing. Use `before`, `after`, `pin` or tags.
- **Names in the attribute must be in scope.** `after(pick_ui)` needs `pick_ui` and `after`
  imported in that file.
- **A system runs once per schedule.** Repeating `#[system]` with another schedule adds it to
  both. Repeating it with the same schedule replaces the first.
- **Cycles and pin conflicts** are still reported by `App::run`, not at compile time.

## When to write it by hand

The macros don't cover everything:

- **Setup that uses the plugin's fields** goes in a `build(..)` function, as `WidgetPlugin` does
  for its theme and fonts.
- **Systems in `MainRenderPassSchedule`** can't be added with `#[system]`, which only knows the
  `AppSchedule` variants. `MainRenderPassPlugin` adds its system in a `build(..)` function.
- **Generic plugins** need a handwritten `Plugin` impl, and **generic systems** must be added in
  a `build` function, since neither has one type to register.

## UI frame order

The cost of this design is that a plugin's order is no longer listed in one place. That matters
most for the UI, whose systems are spread over `gearbox_ui/src/`. This is what `UIPlugin`,
`UiWidgetsPlugin` and `WidgetPlugin` run in the `Render` schedule. Update it when one of their
`#[system]` attributes changes.

| Pin | System | Plugin | Runs |
| --- | --- | --- | --- |
| `Start` | `read_ui_input` | `UIPlugin` | first |
| `Start` | `widgets_begin` | `WidgetPlugin` | after `read_ui_input`, before `pick_ui` |
| `Start` | `pick_ui` | `UIPlugin` | after `read_ui_input` |
| `Start` | `hover_text_spans`, `scroll_nodes` | `UIPlugin` | after `pick_ui` |
| `Start` | `press_buttons`, `flip_checkboxes`, `drag_sliders`, `select_radios`, `edit_text_inputs`, `toggle_collapsibles`, `drag_handles`, `run_menus` | `UiWidgetsPlugin` | after `pick_ui` |
| `Normal` | the app's own UI systems, and the main render pass | | |
| `End` | `restyle_themed` | `WidgetPlugin` | before `show_text_inputs` and `layout_entity_ui` |
| `End` | `show_text_inputs` | `UiWidgetsPlugin` | before `layout_entity_ui` |
| `End` | `layout_entity_ui` | `UIPlugin` | before `ui_render_pass` |
| `End` | `widgets_end` | `WidgetPlugin` | before `ui_render_pass` |
| `End` | `ui_render_pass` | `UIPlugin` | last of these |

Systems in the same row, and any others without an instruction between them, can run in either
order.
