//! Gearbox's main render pass, and the schedule that runs inside it.

use std::collections::LinkedList;

use ahash::AHashMap;
use anarchy::{EntityID, IntoSystem, Query, Res, ResMut, Resource, SingleThreadedExecutor, SystemGraph, SystemInstruction, SystemPin, World, after, pin};
use derive_more::{Deref, DerefMut};
use gearbox_asset::{AtlasTexturesPlugin, BindlessTexturesPlugin};
use gearbox_core::{App, Frame, Graphics, Transform, WindowDimensions, plugin, system};
use magician_vgpu::{LoadOp, PassAttachment, PassTarget, SinglePass, StoreOp, glam::Vec4};
use mutual::CowData;

use crate::{Camera, DEPTH_FORMAT, FrameBufferKey, MaterialPipelineStorage, MaterialRef, MaterialVault, MeshAssetPlugin, MeshRef};

/// The primary plugin used by Gearbox renderer.
#[plugin(
    plugins(MainRenderPassPlugin, BindlessTexturesPlugin, AtlasTexturesPlugin, MeshAssetPlugin),
    resources(
        MaterialPipelineStorage::default(),
        MaterialVault::default(),
        ClearColor(Vec4::new(0.1, 0.2, 0.3, 1.0))
    )
)]
pub struct GearboxRenderPlugin;

/// A passthrough resource that contains the `SinglePass` used
/// for the rendering of Gearboxs main render pass.  This can
/// be used by schedules added to `MainRenderPassSchedule` to
/// render to the main render pass without needing a mesh + material
/// entity.
#[derive(Resource, Deref, DerefMut)]
pub struct MainPassPassthrough(SinglePass);

impl std::fmt::Debug for MainPassPassthrough {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MainPassPassthrough").finish_non_exhaustive()
    }
}

/// The color the main render pass's color attachment is cleared to before drawing.
/// Defaults to a dark blue-grey; mutate via `world.resource_mut::<ClearColor>()`.
#[derive(Debug, Resource, Deref, DerefMut, Clone, Copy)]
pub struct ClearColor(pub Vec4);

/// Used to update all cameras at the earlist possible moment in the render schedule.
/// This provides up-to-date camera information to anyone using the cameras for rendering.
#[system(GearboxRenderPlugin, Render, pin(SystemPin::Start))]
pub fn update_cameras(
    graphics: Res<Graphics>,
    mut cameras: Query<(&'static Transform, &'static mut Camera)>
) {
    while let Ok(Some((_, (transform, mut camera)))) = cameras.next() {
        if let Err(err) = camera.update(&graphics, &transform) {
            log::error!("Failed to update camera: {err:#}");
        }
    }
}

/// Initializes the main render pass for rendering.  This schedule adds the `MainPassPassthrough` resource.
/// The three phases of rendering (initialize, render, complete) are split into seperate passes to avoid
/// lock conflicts with systems running in the `MainRenderPassSchedule`.
#[system(GearboxRenderPlugin, Render)]
pub fn begin_main_pass(
    world: World,
    graphics: Res<Graphics>,
    mut frame: ResMut<Frame>,
    mut cameras: Query<&'static mut Camera>,
    window_dimensions: Res<WindowDimensions>,
    clear_color: Res<ClearColor>
) {
    // get primary (first) camera
    let Ok(Some((_, mut camera))) = cameras.next() else { return };

    // get depth buffer
    let depth_attachment = 
        camera.get_or_compute_framebuffer(
            &graphics, 
            FrameBufferKey::Depth, 
            DEPTH_FORMAT, 
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            **window_dimensions
        ).map(|depth_texture| {
            PassAttachment { 
                target: PassTarget::Texture(depth_texture),
                load_op: LoadOp::Clear(1.0), 
                store_op: StoreOp::Store
            }
        });
    
    // draw pass
    let pass = frame.init_pass(
        &[
            PassAttachment {
                target: PassTarget::PassOutput,
                load_op: LoadOp::Clear(**clear_color),
                store_op: StoreOp::Store
            }
        ], 
        depth_attachment
    );

    // add pass passthrough to finish rendering
    world.insert_resource(MainPassPassthrough(pass));
}

/// Execute the main render pass schedules through `MainRenderPassSchedule`.
#[system(GearboxRenderPlugin, Render, after(begin_main_pass))]
fn execute_render_schedule(world: World, mut schedule: ResMut<MainRenderPassSchedule>) {
    if !world.has_resource::<MainPassPassthrough>() { return }
    if let Err(err) = schedule.execute(&world) {
        log::error!("Main render pass system failed: {err:#}");
    }
}

/// Complete the main render pass by removing and dropping the pass contained in `MainPassPassthrough`.
#[system(GearboxRenderPlugin, Render, after(execute_render_schedule))]
fn complete_main_pass(world: World) {
    world.remove_resource::<MainPassPassthrough>();
}

/// This plugin defines the schedule that runs in the main render pass.
#[plugin(build(add_main_pass_schedule))]
pub struct MainRenderPassPlugin;

/// Adds the main pass schedule. `#[system]` can't add systems to it, so this does.
fn add_main_pass_schedule(_plugin: MainRenderPassPlugin, app: App) -> App {
    let mut schedule = MainRenderPassSchedule::new();
    schedule.on_update(render_mesh_material)
        .expect("an unordered system can't conflict with the graph");
    app.add_resource(schedule)
}

/// The resource that contains the system graphs that run during the
/// main render pass, once per frame while [`MainPassPassthrough`] exists.
///
/// The graphs run while this resource is locked, so their systems can't
/// take `Res<MainRenderPassSchedule>` or `ResMut<MainRenderPassSchedule>`.
#[derive(Resource, Default)]
pub struct MainRenderPassSchedule {
    /// Runs once before the first update, taken when it runs.
    startup: Option<SystemGraph>,
    /// Runs every frame.
    update: SystemGraph,
    exec: SingleThreadedExecutor
}

impl std::fmt::Debug for MainRenderPassSchedule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MainRenderPassSchedule")
            .field("systems", &self.update.nodes().count())
            .finish_non_exhaustive()
    }
}

impl MainRenderPassSchedule {
    /// Create a new `MainRenderPassSchedule`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a system to run on startup of the main pass schedule.
    ///
    /// # Errors
    ///
    /// Never fails, kept for symmetry with [`Self::on_startup_with`].
    pub fn on_startup<S, M>(&mut self, system: S) -> anyhow::Result<()>
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_startup_with(system, SystemInstruction::default())
    }

    /// Add a system to run on startup of the main pass schedule, ordered by `instruction`.
    ///
    /// # Errors
    ///
    /// Fails if `instruction` creates a cycle or contradicts a pin.
    pub fn on_startup_with<S, M>(&mut self, system: S, instruction: SystemInstruction) -> anyhow::Result<()>
        where S: IntoSystem<(), (), M> + 'static
    {
        self.startup.get_or_insert_default().append_system(system, instruction, std::iter::empty())
    }

    /// Add a system to run on update of the main pass schedule.
    ///
    /// # Errors
    ///
    /// Never fails, kept for symmetry with [`Self::on_update_with`].
    pub fn on_update<S, M>(&mut self, system: S) -> anyhow::Result<()>
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_update_with(system, SystemInstruction::default())
    }

    /// Add a system to run on update of the main pass schedule, ordered by `instruction`.
    ///
    /// # Errors
    ///
    /// Fails if `instruction` creates a cycle or contradicts a pin.
    pub fn on_update_with<S, M>(&mut self, system: S, instruction: SystemInstruction) -> anyhow::Result<()>
        where S: IntoSystem<(), (), M> + 'static
    {
        self.update.append_system(system, instruction, std::iter::empty())
    }

    /// Internal function to run the startup graph if it hasn't run yet, then the update graph.
    pub(crate) fn execute(&mut self, world: &World) -> anyhow::Result<()> {
        if let Some(startup) = self.startup.take() {
            self.exec.run(world, &startup)?;
        }
        self.exec.run(world, &self.update)
    }
}

/// Draws every entity with a [`MaterialRef`] and [`MeshRef`] through the first camera.
fn render_mesh_material(
    world: World,
    graphics: Res<Graphics>,
    mut pipelines: ResMut<MaterialPipelineStorage>,
    mut pass: ResMut<MainPassPassthrough>,
    mut cameras: Query<&'static Camera>,
    renderables: Query<(&'static MaterialRef, &'static MeshRef)>
) {
    // get primary (first) camera
    let Ok(Some((_, camera))) = cameras.next() else { return };

    if let Err(err) = draw_renderables(&world, &graphics, &mut pipelines, &mut pass, &camera, renderables) {
        log::error!("Failed to render meshes: {err:#}");
    }
}

fn draw_renderables(
    world: &World,
    graphics: &Graphics,
    pipelines: &mut MaterialPipelineStorage,
    pass: &mut MainPassPassthrough,
    camera: &Camera,
    mut renderables: Query<(&'static MaterialRef, &'static MeshRef)>
) -> anyhow::Result<()> {
    // group all renderable materials by there material's ID
    let mut groups = AHashMap::new();
    while let Some((entity, (material, mesh))) = renderables.next()? {
        // ensure pipeline exists for material, skipping entities whose material or mesh is
        // still loading
        let mesh_mat_key = (mesh.id(), material.id());
        if !pipelines.contains_key(&mesh_mat_key) {
            let (Ok(material_pipeline), Ok(mesh_pipeline)) = (
                material.create_pipeline(graphics, world),
                mesh.create_pipeline(graphics, world)
            ) else { continue };
            let pipeline = material_pipeline.merge(mesh_pipeline).build(graphics);
            pipelines.insert(mesh_mat_key, CowData::new(pipeline));
        }

        // create material group if needed, then save material and entity
        let mat_list = groups.entry(mesh_mat_key)
            .or_insert_with(LinkedList::new);
        mat_list.push_back((material, mesh, entity));
    }

    // set material pipeline
    for (mesh_mat_key, material_list) in groups.iter() {
        let Some(pipeline) = pipelines.get(mesh_mat_key) else { continue };

        pass.use_pipeline(pipeline.get_ref());
        for (material, mesh, entity) in material_list {
            let entity: EntityID = *entity;
            let mat_result = material.prep_render_entity(
                graphics,
                pass,
                world,
                camera,
                entity
            );
            if mat_result.is_err() { continue }

            // validate mesh mat key, this has to be done after prep_render_entity to protect against material swapping.
            // swapped entities are drawn next frame, with the right pipeline
            if (mesh.id(), material.id()) != *mesh_mat_key { continue }

            // a mesh that can't be drawn shouldn't stop the others
            if let Err(err) = mesh.draw(graphics, pass, world, entity) {
                log::error!("Failed to draw the mesh of {entity:?}: {err:#}");
            }
        }
    }

    Ok(())
}
