# Gearbox

A simple ECS based renderer and app framework for `Anarchy`, built on top of `winit` and
`wgpu` via `magician-vgpu`. It includes what used to be the separate `Cell` crate.

> **Status: work in progress.** This project is early and little of the API is
> set in stone. Expect breaking changes.

## Crates

Gearbox is a workspace of crates, each in its own folder. `gearbox` brings them together and
re-exports each one behind a feature, so most apps only need `gearbox`:

| Folder | Crate | Contains | Depends on |
|---|---|---|---|
| `gearbox/` | `gearbox` | re-exports, features and `DefaultPlugins` | every crate below except the editor |
| `gearbox_core/` | `gearbox_core` | `App`, schedules, `Plugin`, `Graphics`, `Transform` | `gearbox_macros` |
| `gearbox_core/macros/` | `gearbox_macros` | `#[plugin]` and `#[system]`, re-exported by `gearbox_core` | |
| `gearbox_asset/` | `gearbox_asset` | asset vaults, `Handle`, textures | core |
| `gearbox_render/` | `gearbox_render` | `Camera`, materials, meshes, shapes, the main render pass | core, asset |
| `gearbox_ui/` | `gearbox_ui` | signed-distance-field UI and widgets | core, asset |
| `gearbox_egui/` | `gearbox_egui` | `EguiPlugin` | core |
| `gearbox_skeletal/` | `gearbox_skeletal` | skinned models and animation | core, asset, render |
| `gearbox_rapier/` | `gearbox_rapier` | rapier3d physics | core |
| `editor/` | `gearbox_editor` | `EditorPlugin` | `gearbox` |

Each crate that draws something has its own shaders in `src/shaders`, and `gearbox::shaders`
brings the Rust ones together. A shader can only use types from its own crate, so one that takes
the camera, for example, declares `CameraInput` again as `gearbox_skeletal` does.

`gearbox_editor` is built on `gearbox` rather than re-exported by it, so add it as its own
dependency.

## What it does

`gearbox` provides:
- `App` — a builder that owns an `anarchy` `World` and the `winit` window/event loop. It
  runs a primary update graph at a fixed tick rate (`UpdateRate`), independent of rendering
  and on its own threads natively, and a render graph once per frame. Window and device
  events are sent into the ECS as `WindowEvent` and `DeviceEvent`, `UpdateDeltaTime` and
  `RenderDeltaTime` are kept up to date.
- `Plugin`s for packaging and sharing functionality, `EguiPlugin` for `egui` debug UI, and
  `DefaultPlugins` to add the renderer, UI and egui plugins at once.
- `GearboxRenderPlugin` — an `App` plugin that adds a main render pass and
  draws every entity carrying a `Transform`, `MaterialRef`, and `MeshRef`,
  as seen through the first entity found with a `Camera` component.
- `Transform` / `Camera` components.
- `BasicMesh`, plus `ShapeBuilder` for generating primitive meshes (cube,
  sphere, cylinder, cone, capsule).
- `BasicMaterial` (flat color) and `SimpleTexturedMaterial` (single albedo
  texture) materials.
- `vault` — a generic, not-yet-integrated asset-loading system for
  reference-counted GPU resources such as textures.
- `ui` — signed-distance-field UI drawn in one fullscreen pass: flexbox node trees, entity
  widgets and immediate mode widgets (formerly the `iso_ui` crate).
- `skeletal` (`skeletal` feature) — skinned glTF/FBX model loading, animation and GPU
  skinning (formerly the `skeletal` crate).
- `rapier` (`rapier` feature) — rapier3d physics driving and driven by `Transform`s
  (formerly the `anarchy_rapier` crate).

`gearbox` re-exports `anarchy`, `anyhow`, `magician_vgpu`, `glam` and `shaders`, so an app
only needs `gearbox` itself. The exception is `#[derive(Component)]` and
`#[derive(Resource)]`: their generated code names `::anarchy`, so an app that uses them
must also depend on `anarchy` directly.

## Features

| Feature | Enables |
|---|---|
| `render` (default) | The mesh renderer: cameras, materials, meshes and shapes. Implies `asset`. |
| `ui` (default) | The `ui` module. Implies `asset`. |
| `egui` (default) | `EguiPlugin` and the `egui` module. |
| `asset` | Asset vaults and texture loading, without the renderer. |
| `dbg-schedules` | Implies `egui`. `EguiPlugin` also shows a window with the update and render FPS. |
| `skeletal` | Implies `render`. Adds the `skeletal` module: skinned mesh loading (glTF/GLB, and FBX on desktop) and animation. |
| `rapier` | Adds the `rapier` module: rapier3d physics bodies, characters and queries. |

Turn the defaults off to leave parts out, such as for an app with physics but no renderer:

```toml
gearbox = { git = "https://github.com/DaylightNebula/Gearbox.git", default-features = false, features = ["rapier"] }
```

Features only make plugins available. Add the ones an app uses with `add_plugin`, or add
`DefaultPlugins` for `GearboxRenderPlugin`, `UIPlugin` and `EguiPlugin`, whichever are
enabled.

## Usage

### A rotating triangle

```rust
use gearbox::anarchy::{EntityBuilder, Query, Res, World};
use gearbox::{App, BasicMaterial, BasicMesh, Camera, GearboxRenderPlugin, Graphics, LazyAssetVault, MaterialRef, MaterialVault, MeshRef, Transform};
use gearbox::magician_vgpu::{glam::{self, Quat}, rust::{Vec2, Vec3}};
use gearbox::shaders::basic_vertex;

fn main() -> gearbox::anyhow::Result<()> {
    App::new()
        .add_plugin(GearboxRenderPlugin)
        .on_render_startup(setup)
        .on_update(update)
        .run()
}

fn setup(world: World, graphics: Res<Graphics>, materials: Res<MaterialVault>) {
    let vertices: [basic_vertex::VertexInput; 3] = [
        basic_vertex::VertexInput { position: Vec3::new(0.0, 0.5, 0.0), uvs: Vec2::new(0.5, 0.0), normals: Vec3::default() },
        basic_vertex::VertexInput { position: Vec3::new(-0.5, -0.5, 0.0), uvs: Vec2::new(0.0, 1.0), normals: Vec3::default() },
        basic_vertex::VertexInput { position: Vec3::new(0.5, -0.5, 0.0), uvs: Vec2::new(1.0, 1.0), normals: Vec3::default() },
    ];

    let mesh = BasicMesh::new(&*graphics, &vertices, &[0, 1, 2]);

    // materials live in a vault, and entities refer to them by handle
    let material = materials.allocate(1).unwrap();
    materials.store(&world, material.clone(), Box::new(BasicMaterial::new(glam::Vec4::new(0.1, 0.8, 0.2, 1.0))));

    // renderable entity: needs a Transform + MaterialRef + MeshRef
    world.spawn(
        EntityBuilder::new()
            .push(Transform::identity())
            .push(MaterialRef::new(material))
            .push(MeshRef::new(mesh))
    );

    // camera entity: needs a Transform + Camera
    world.spawn(
        EntityBuilder::new()
            .push(Transform::new(glam::Vec3::new(0.0, 0.0, 6.0), glam::Quat::IDENTITY, glam::Vec3::ONE))
            .push(Camera::default())
    );
}

fn update(mut query: Query<(&'static MeshRef, &'static mut Transform)>) {
    while let Some((_id, (_mesh, mut transform))) = query.next().unwrap() {
        transform.rotate_by(Quat::from_euler(glam::EulerRot::XYZ, 0.01, 0.01, 0.01));
    }
}
```

See `gearbox/examples/basic.rs` for the full runnable version.

### Built-in shapes and a textured material

`ShapeBuilder` generates a `BasicMesh` from one or more primitive shapes, and `TextureVault`
loads textures in the background. In a render startup system like `setup` above:

```rust
use gearbox::{AssetContent, LazyAssetVault, MaterialRef, MeshRef, ShapeBuilder, SimpleTexturedMaterial, TextureType, TextureVault, Transform, glam::*};

let mesh = ShapeBuilder::new()
    .cube(Vec3::ZERO, Quat::IDENTITY, 1.0, 1.0, 1.0)
    .build_mesh(&graphics)?;

let textures = TextureVault::current(&world, &graphics)?;
let texture = textures.load(&world, AssetContent::File("./examples/cobblestone.png".into()), TextureType::PNG)?;
let material = materials.allocate(1)?;
materials.store(&world, material.clone(), Box::new(SimpleTexturedMaterial::new(texture)));

world.spawn(
    EntityBuilder::new()
        .push(Transform::new(Vec3::new(2.5, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE))
        .push(MaterialRef::new(material))
        .push(MeshRef::new(mesh))
);
```

`ShapeBuilder` also supports `sphere`, `sphere_subdivided`, `capsule`,
`capsule_with_draw_instructions`, `cylinder`, `cylinder_segmented`, `cone`, and
`cone_segmented`, and can combine multiple shapes into a single mesh by
chaining calls before `build_mesh`.

See `gearbox/examples/shapes.rs` and `gearbox/examples/textured.rs` for full runnable versions.

### An egui debug window

```rust
use anarchy::{Res, ResMut, Resource};
use gearbox::{App, EguiCtx, EguiPlugin, egui::egui};

#[derive(Debug, Resource)]
pub struct TestData {
    speed: f32
}

fn main() -> gearbox::anyhow::Result<()> {
    App::new()
        .add_plugin(EguiPlugin)
        .on_render_update(on_render_update)
        .add_resource(TestData { speed: 0.5 })
        .run()
}

fn on_render_update(egui: Res<EguiCtx>, mut test_data: ResMut<TestData>) {
    egui::Window::new("Debug").show(&egui.context, |ui| {
        ui.label("Hello from egui!");
        ui.add(egui::Slider::new(&mut test_data.speed, 0.0..=1.0).text("Speed"));
    });
}
```

### Editing components (`gearbox_editor`)

Add `gearbox_editor` as a dependency and `gearbox_editor::EditorPlugin` to the app. An "Entities" window lists every
entity, and selecting one opens an inspector for its components. It works through anarchy's
reflection, so a component shows up once it derives `Reflect` (gearbox's `Transform` and
`Camera` already do). Field docs become hover text, and `#[reflect(hint(min, max))]` turns a
number into a slider. Edits go through `World::set_component_path`, so they send
`ReflectEdit` events.

```rust
use anarchy::{Component, Reflect};

/// Spins an entity around its Y axis.
#[derive(Debug, Component, Reflect)]
struct Spin {
    /// Radians per update.
    #[reflect(hint(min = 0.0, max = 0.2))]
    speed: f32,
}
```

See `editor/examples/editor.rs` (`cargo run -p gearbox_editor --example editor`).

### UI

`ui` draws UI as signed distance fields (rectangles, circles, bezier strokes, font glyphs and
vector shapes)
in a single fullscreen pass over the scene, laid out like CSS flexbox with
[taffy](https://github.com/DioxusLabs/taffy). It offers three ways to build UI, all from
`UIPlugin`:

- **Node trees:** a `UINodeSDFRoot(UINode)` component holding a tree of `UINode`s styled with
  `Style` (sizes as `Val`, margin/padding/border, flex row/column/grid, `Anchor`s, absolute
  and fixed positioning, text through `SDFFont`, and `Overflow::Scroll`/`Auto` for content
  scrolled by the wheel and draggable scrollbars).
- **Entity widgets:** every node is an entity with a `Node` component, built as a `UiBundle`
  and spawned with `world.spawn(bundle.into_entity_builder())`. Behavior-only widgets
  (`Button`, `Checkbox`, `Slider`, `TextInput`, ...) send `Activate`/`ValueChange`/`Submit`
  events, `Node::shape` draws vector icons, and `.context_menu(menu)` opens a right click
  `Menu`, with submenus, from the bundle's own children. **Prefer building your own `UiBundle`s for
  retained UI**; the `themed::` builders give the immediate mode look and suit tools and debug
  panels.
- **Text and text inputs:** a node's `Text` (`Text::new(font, content, color, size)`) can be
  multiline, wrap and clip, and carries `TextSpan`s set on the `UiBundle`, each coloring,
  highlighting, underlining (solid or wavy) or giving a hover to a run of the text. A
  `TextInput` on the node makes it a single line or `multiline()` field with a caret,
  selection, word and line movement, undo and clipboard shortcuts, drawing through that same
  `Text`, so its spans follow edits; `numbered_lines()` adds an editor-style line number
  gutter. Hovered spans send `TextHover` events.

```rust
let code = UiBundle::new(Node::new().size(px(400.0), px(200.0)).padding(Rect::single(px(6.0))))
    .text(Text::new(font.clone(), "let x = y;", Vec4::ONE, 16.0))
    .spans([TextSpan::new(0..3).color(srgb(0x569CD6)), TextSpan::new(8..9).wavy(srgb(0xF14C4C)).hover("unknown `y`")])
    .with(TextInput::new("let x = y;").multiline().numbered_lines())
    .interactive();
```
- **Immediate mode widgets:** with `WidgetPlugin`, describe windows every frame through the
  `Widget` resource.

```rust
use std::sync::Arc;
use gearbox::anarchy::ResMut;
use gearbox::{App, GearboxRenderPlugin, glam::Vec2, ui::*};

fn main() -> gearbox::anyhow::Result<()> {
    let font = Arc::new(SDFFont::new(include_bytes!("./LiberationSans-Regular.ttf"))?);
    App::new()
        .add_plugin(GearboxRenderPlugin)
        .add_plugin(UIPlugin)
        .add_plugin(WidgetPlugin::new(font))
        .on_render_update(settings_ui)
        .run()
}

fn settings_ui(mut widget: ResMut<Widget>) {
    widget.panel("Settings", Vec2::splat(10.0), 320.0, |ui| {
        if ui.button("Save") { log::info!("saved"); }
    });
}
```

See the `ui_*` examples for more.

### Skinned meshes (`skeletal` feature)

`SkeletalMeshPlugin` adds `SkeletalMeshVault`, which loads `.gltf`/`.glb` and (on desktop)
`.fbx` models in the background and returns mesh, material and animation handles. Draw the
mesh like any other with `MeshRef`, and play its animations with an `Animator` component:

```rust
let (mesh, material, animations) = meshes.load(&world, AssetContent::File("model.glb".into()), SkeletalMeshLoadType::GLTF)?;
let mut animator = Animator::empty();
animator.load_animations(animations);
animator.play("Idle", true);
world.spawn(
    EntityBuilder::new()
        .push(Transform::identity())
        .push(MaterialRef::new(material))
        .push(animator)
        .push(MeshRef::new(mesh))
);
```

See the `skeletal_gltf`, `skeletal_fbx` and `skeletal_viewer` examples. The first two
load `Barbarian.glb`, and `Barbarian.fbx` with `barbarian_texture.png`, from `gearbox/assets/`.
The viewer takes the path of a glTF/GLB file, or asks for one.

### Physics (`rapier` feature)

`PhysicsPlugin` steps a rapier3d world in the update graph. A `PhysicsObject` (fixed or
movable, with a `Collider` and mass) on an entity with a `Transform` gets a rigidbody, and
physics writes its position back into the `Transform`. Add `PhysicsCharacter` for a
kinematic character controller, and use the `PhysicsQueries` resource for raycasts and shape
casts, answered on the next tick.

```rust
use gearbox::rapier::{Collider, PhysicsObject, PhysicsPlugin};

world.spawn(
    EntityBuilder::new()
        .push(Transform::new(Vec3::new(0.0, 10.0, 0.0), Quat::IDENTITY, Vec3::ONE))
        .push(PhysicsObject::movable(Collider::Sphere { radius: 0.5 }, 1.0))
);
```

### Systems and plugins

Systems are plain functions whose parameters are `anarchy` system params (`World`, `Query`,
`Res`, `ResMut`, `Event`, ...). Add them with `on_startup`, `on_update`, `on_render_startup`
and `on_render_update`, and use the `_with` variants (`on_update_with`,
`on_render_update_with`, ...) to order them with `before`, `after` or `pin`. The egui pass is
open for every render system in the default `Normal` pin.

```rust
use gearbox::{App, Plugin};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(self, app: App) -> App {
        app.on_startup(my_startup_system)
            .on_update(my_update_system)
    }
}
```

Plugins are deduplicated by type: calling `add_plugin` twice with the same plugin type only
builds it once.

#### Plugins from macros

`#[plugin]` writes the `Plugin` impl for you, and `#[system]` adds a function to a plugin from
wherever the function is defined:

```rust
use gearbox::{App, anarchy::*, plugin, system};

#[derive(Debug, Default, Resource)]
struct Score(u32);

struct Scoring; // a tag, any type works

#[plugin(resources(Score::default()))]
struct ScorePlugin;

#[system(ScorePlugin, Update, [Scoring])]
fn add_point(mut score: ResMut<Score>) { score.0 += 1; }

#[system(ScorePlugin, Update, after(add_point))]
fn show_score(score: Res<Score>) { println!("score: {}", score.0); }
```

- **`#[system(plugin, schedule, [tags], order, ..)]`** takes an `AppSchedule` variant
  (`Startup`, `Update`, `RenderStartup`, `Render` or `Resume`), then optional tags for
  `before_meta`/`after_meta` and any number of instructions. Repeat it to add a system to
  more than one schedule.
- **`#[plugin(plugins(..), resources(..), build(function))]`** takes other plugins and
  resources to add, and a `fn(Self, App) -> App` for anything else, such as setup that uses
  the plugin's fields. All are optional.
- **Handwritten plugins** can use `#[system]` too, by calling
  `app.add_plugin_systems::<Self>()` in `build`.
- **Gearbox's own plugins** are built this way, see `UIPlugin` for a larger example.
  [`docs/plugin-macros.md`](docs/plugin-macros.md) explains how the macros work.
- **Crates that depend on `gearbox_core` instead of `gearbox`** need
  `extern crate gearbox_core as gearbox;` in their crate root, since the generated code names
  `::gearbox`.
- **Not supported:** generic plugins and systems, and systems in `MainRenderPassSchedule`.
  Add those in a handwritten `build`.

Systems built at runtime, which can't be told apart by their Rust type (such as ones loaded
from wasm modules), go in with `add_system_raw(AppSchedule::Update, key, system, instruction,
metadata)` under a `SystemKey` of your choosing. A plugin that fails while building can pass
the error to `report_error`, and `run` returns it.

### Wasm modules (Clarity)

Clarity, a separate project in `../Clarity` (next to this repo), loads wasm modules into an
app. Modules define their own components, resources, systems and plugins, and can use
gearbox's `Transform`. See its README.

## Headless runs, screenshots and frame limits

Any app can run without a window, stop after a set number of frames, and save frames as
PNGs. This is meant for tests, CI and AI agents that need to see what was drawn.

```rust
App::new()
    .headless(640, 480)                       // render offscreen, no window
    .with_frame_limit(60)                     // exit after 60 frames
    .with_fixed_timestep(Duration::from_secs_f64(1.0 / 60.0))
    .with_screenshot(60, "out/frame60.png")   // save frame 60
    .add_plugin(GearboxRenderPlugin)
    .run()
```

- **Fixed time step.** With `with_fixed_timestep`, the app runs one update pass per frame
  and sets both delta times to the step. It also waits for background asset loads before
  each frame, so every run produces the same frames. Headless apps use a 1/60 s step
  unless you set one. The asset vaults' loads are waited for, and so are your own if you
  start them with `submit_load(&world, future)`. The web can't wait for loads.
- **Screenshots from systems.** A system can request a screenshot through the
  `Screenshots` resource (`capture(path)` or `capture_at(frame, path)`). `FrameCount` holds
  the current frame number.
- **No code changes needed.** These environment variables turn the same features on for
  any app, including the examples:

| Variable | Effect |
| --- | --- |
| `GEARBOX_HEADLESS` | `WIDTHxHEIGHT`, or `1` for 800x600: render offscreen with no window |
| `GEARBOX_FRAMES` | exit after this many frames |
| `GEARBOX_FIXED_TIMESTEP` | fixed time step, in seconds |
| `GEARBOX_SCREENSHOT` | save the last frame to this path (with a 60 frame limit unless `GEARBOX_FRAMES` is set) |

```sh
GEARBOX_HEADLESS=640x480 GEARBOX_SCREENSHOT=shapes.png cargo run --example shapes
```

## Shutting down

When an app closes, it stops its update thread and asks the world's async tasks
(`World::submit_async_task`) to finish. It waits up to 5 seconds for both, so work such as
saving a screenshot isn't cut off, then logs a warning if anything is still running.

A task that loops until the app closes should watch the world's shutdown token, otherwise it
holds up every exit for the full 5 seconds:

```rust
let shutdown = world.shutdown_token()?;
world.submit_async_task(|world| async move {
    // `None` once the app is closing
    while let Some(packet) = shutdown.run_until_cancelled(socket.recv()).await {
        handle_packet(&world, packet);
    }
    socket.send_disconnect().await;
})?;
```

Natively, these tasks run on a tokio runtime that `App` starts and owns, so call `App::run` from
a normal `main`, not a `#[tokio::main]` one, where it panics.

Import `anarchy::AsyncTaskCreator` to use both methods. The web can't wait either, so tasks there are only asked to finish.

## Testing the web build

With rustup's `wasm32-unknown-unknown` target installed (Homebrew's Rust can't build for
wasm32, so put `~/.cargo/bin` first on `PATH`), check the library, examples and tests:

```sh
cargo check --workspace --target wasm32-unknown-unknown --all-targets --all-features
```

`trunk serve` builds the example named in `Trunk.toml` into `index.html`'s canvas. FBX loading
is desktop-only, so `SkeletalMeshLoadType::FBX` doesn't exist on the web.

## Running the examples

Run these from the root of the repo, since the examples load their textures relative to it:

```sh
cargo run --example egui
cargo run --example basic
cargo run --example shapes
cargo run --example textured
cargo run -p gearbox_editor --example editor
cargo run --example ui_widgets          # also ui_basic, ui_layout, ui_bundles, ui_entity_widgets, ui_custom_slider, ui_shapes, ui_text_input
cargo run --example skeletal_viewer --features skeletal -- path/to/model.glb
```
