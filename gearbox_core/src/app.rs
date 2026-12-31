//! The [`App`] builder, which runs an [`anarchy`] ECS `World` inside a `winit`/`wgpu`
//! application with a primary update graph and a render graph.

use std::{any::TypeId, collections::HashSet, path::{Path, PathBuf}, sync::{Arc, atomic::AtomicBool}, time::Duration};

#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
use anarchy::{AsyncTaskCreator, AsyncWorldTasks, ErasedSystem, IntoSystem, Resource, SingleThreadedExecutor, SystemGraph, SystemInstruction, SystemKey, SystemMeta, World};
use derive_more::{Deref, DerefMut};
use magician_vgpu::{RenderFrame, glam::UVec2};
use nebfs::VirtualFile;
use web_time::Instant;
use winit::{event_loop::EventLoop, window::{Window, WindowAttributes}};

#[cfg(not(target_arch = "wasm32"))]
use crate::BackgroundLoads;
use crate::{DEFAULT_FIXED_TIMESTEP, DEFAULT_SCREENSHOT_FRAME, EnvOptions, ErrorLog, Frame, FrameCount, Graphics, Pacer, Plugin, RenderDeltaTime, RenderRate, Screenshots, UpdateDeltaTime, UpdateRate, save_capture};

/// How long a closing app waits for its update thread and async tasks to finish.
pub(crate) const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// How many threads an app's async tasks run on.
#[cfg(not(target_arch = "wasm32"))]
const ASYNC_THREADS: usize = 2;

/// How many more threads run blocking work for those tasks, such as decoding assets and
/// reading files.
#[cfg(not(target_arch = "wasm32"))]
const BLOCKING_THREADS: usize = 4;

/// Resource holding the current size of the app's window (or headless render target), in
/// pixels. Kept in sync automatically whenever the window is resized.
#[derive(Debug, Deref, DerefMut, Resource)]
pub struct WindowDimensions(UVec2);

/// One of the [`SystemGraph`]s an [`App`] runs, see [`App::add_system_raw`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppSchedule {
    /// Runs once before the first update, like [`App::on_startup`].
    Startup,
    /// Runs every update, like [`App::on_update`].
    Update,
    /// Runs once before the first render frame, like [`App::on_render_startup`].
    RenderStartup,
    /// Runs every render frame, like [`App::on_render_update`].
    Render,
    /// Runs every time the app is resumed, like [`App::on_resume`].
    Resume
}

/// Builder for a `winit`/`wgpu` application backed by an `anarchy` ECS `World`.
///
/// An `App` owns five [`SystemGraph`]s: a startup and an update graph for the primary
/// schedule (ticked at [`UpdateRate`], independent of rendering, on its own threads natively),
/// and a startup and an update graph for the render schedule (run once per `RedrawRequested`
/// on the event loop thread). Startup graphs run once before the first pass of their
/// schedule; render startup waits until [`Graphics`] exists. A resume graph runs on the
/// event loop thread every time the app is resumed. Plugins, resources, and systems
/// are attached via the builder methods below, then [`App::run`] hands control to the `winit`
/// event loop.
///
/// For tests, CI and AI agents, an app can also run without a window ([`App::headless`]),
/// stop after a set number of frames ([`App::with_frame_limit`]), step time by a fixed amount
/// ([`App::with_fixed_timestep`]) and save frames as PNGs ([`App::with_screenshot`]). The
/// `GEARBOX_HEADLESS`, `GEARBOX_FRAMES`, `GEARBOX_FIXED_TIMESTEP` and `GEARBOX_SCREENSHOT`
/// environment variables turn these on for any app, see [`App::run`].
pub struct App {
    /// Runs once before the first update pass.
    startup: SystemGraph,
    /// Runs every update pass.
    update: SystemGraph,
    /// Runs once before the first render frame.
    render_startup: SystemGraph,
    /// Runs every render frame.
    render: SystemGraph,
    /// Runs on the event loop thread every time the app is resumed.
    resume: SystemGraph,
    render_exec: SingleThreadedExecutor,
    /// Whether `render_startup` has run.
    render_started: bool,
    render_errors: ErrorLog,
    /// Threads used to run the update graph natively.
    update_threads: usize,
    /// Paces the update graph when it runs from `render` (on web, which has no threads).
    update_pacer: Pacer,
    update_errors: ErrorLog,
    /// Render offscreen at this size, with no window.
    headless: Option<UVec2>,
    /// Stop after this many frames.
    frame_limit: Option<u64>,
    /// Run one update per frame, stepping both delta times by this much.
    fixed_timestep: Option<Duration>,
    /// Set once the frame limit has been rendered.
    pub(crate) finished: bool,
    /// Cleared when the event loop exits, stopping the update thread.
    pub(crate) running: Arc<AtomicBool>,
    /// The thread running the update graph, unless it runs from `render`.
    #[cfg(not(target_arch = "wasm32"))]
    update_thread: Option<std::thread::JoinHandle<()>>,
    /// Runs the world's async tasks, `None` if it failed to start (see `build_error`).
    #[cfg(not(target_arch = "wasm32"))]
    runtime: Option<tokio::runtime::Runtime>,
    added_plugins: HashSet<TypeId>,
    /// The first error from appending a system, returned by [`App::run`].
    build_error: Option<anyhow::Error>,
    /// Screenshot paths that couldn't be used, logged by [`App::run`] once there is a logger.
    screenshot_errors: Vec<anyhow::Error>,
    /// Whether presentation waits for the display's vertical blank.
    pub(crate) vsync: bool,
    /// Start time of the previous frame, used for [`RenderDeltaTime`].
    last_render: Option<Instant>,
    /// The attributes that will be used when spawning this apps window.
    pub(crate) window_attributes: WindowAttributes,
    /// The world used by `App`.
    pub(crate) world: World
}

impl App {
    /// Create a new `App` instance.
    ///
    /// Natively this starts the tokio runtime that the world's async tasks run on, so plugins
    /// can submit tasks while they are built. If it can't start, [`App::run`] returns the error.
    pub fn new() -> Self {
        #[cfg(target_arch = "wasm32")]
        console_error_panic_hook::set_once();

        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut app = App {
            startup: SystemGraph::new(),
            update: SystemGraph::new(),
            render_startup: SystemGraph::new(),
            render: SystemGraph::new(),
            resume: SystemGraph::new(),
            render_exec: SingleThreadedExecutor::new(),
            render_started: false,
            render_errors: ErrorLog::default(),
            update_threads: 4,
            update_pacer: Pacer::default(),
            update_errors: ErrorLog::default(),
            headless: None,
            frame_limit: None,
            fixed_timestep: None,
            finished: false,
            running: Arc::new(AtomicBool::new(true)),
            #[cfg(not(target_arch = "wasm32"))]
            update_thread: None,
            #[cfg(not(target_arch = "wasm32"))]
            runtime: None,
            added_plugins: HashSet::new(),
            build_error: None,
            screenshot_errors: Vec::new(),
            vsync: false,
            last_render: None,
            window_attributes: Window::default_attributes(),
            world: World::default()
        };

        // share one runtime between the app and its world's tasks
        #[cfg(not(target_arch = "wasm32"))]
        match start_runtime() {
            Ok(runtime) => {
                app.world.insert_resource(AsyncWorldTasks::from_handle(runtime.handle().clone()));
                app.runtime = Some(runtime);
            }
            Err(err) => app.build_error = Some(err),
        }

        return app.add_resource(WindowDimensions(UVec2::ZERO))
            .add_resource(UpdateRate(60))
            .add_resource(RenderRate(0))
            .add_resource(UpdateDeltaTime::default())
            .add_resource(RenderDeltaTime::default())
            .add_resource(FrameCount(0))
            .add_resource(Screenshots::default());
    }

    /// The `World` this app runs its systems against.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Add a plugin to this `App`.  The plugins build function is called immeidately.
    /// If a plugin is added twice on accident, uniqueness is guaranteed, so the second
    /// and any future attempts will be ignored.
    pub fn add_plugin<P: Plugin + 'static>(mut self, plugin: P) -> Self {
        if !self.added_plugins.insert(TypeId::of::<P>()) { return self }
        return plugin.build(self);
    }

    /// Modify the window attributes that will be used by this app when `run` is called.
    pub fn with_window_attributes<F>(mut self, func: F) -> Self
        where F: FnOnce(WindowAttributes) -> WindowAttributes
    {
        let attributes = std::mem::replace(&mut self.window_attributes, Window::default_attributes());
        self.window_attributes = func(attributes);
        return self;
    }

    /// Run the update graph `rate` times per second, 0 runs it as fast as possible (default 60).
    pub fn with_update_rate(self, rate: u32) -> Self {
        self.add_resource(UpdateRate(rate))
    }

    /// Run the update graph on `threads` threads natively (default 4). Web always uses one.
    pub fn with_update_threads(mut self, threads: usize) -> Self {
        self.update_threads = threads.max(1);
        return self;
    }

    /// Cap rendering to `rate` frames per second, 0 renders as fast as possible (the default).
    pub fn with_render_rate(self, rate: u32) -> Self {
        self.add_resource(RenderRate(rate))
    }

    /// Enable or disable vsync, off by default.
    pub fn with_vsync(mut self, vsync: bool) -> Self {
        self.vsync = vsync;
        return self;
    }

    /// Render into a `width` by `height` offscreen texture instead of opening a window. There
    /// are no window or input events. Unless [`with_fixed_timestep`](Self::with_fixed_timestep)
    /// sets another step, a headless app steps time by 1/60 s per frame. Not supported on web.
    pub fn headless(mut self, width: u32, height: u32) -> Self {
        self.headless = Some(UVec2::new(width.max(1), height.max(1)));
        return self;
    }

    /// Exit once `frames` frames have been rendered.
    pub fn with_frame_limit(mut self, frames: u64) -> Self {
        self.frame_limit = Some(frames);
        return self;
    }

    /// Run exactly one update pass per rendered frame, on the render thread, and set both
    /// [`UpdateDeltaTime`] and [`RenderDeltaTime`] to `step`, so every run of the app sees
    /// the same times. [`UpdateRate`] is ignored. Natively, each frame also waits for
    /// asset loads started with [`submit_load`](crate::submit_load), as the vaults' are,
    /// so assets arrive on the same frame every run.
    pub fn with_fixed_timestep(mut self, step: Duration) -> Self {
        self.fixed_timestep = Some(step);
        return self;
    }

    /// Save frame `frame` (1 is the first frame) to `path` as a PNG. Systems can request
    /// screenshots too, through the [`Screenshots`] resource. If `path` can't be used,
    /// [`App::run`] logs an error and runs without the screenshot.
    pub fn with_screenshot(mut self, frame: u64, path: impl Into<PathBuf>) -> Self {
        self.request_screenshot(frame, &path.into());
        return self;
    }

    /// Requests a screenshot of `frame`, or keeps the error for `run` to log if `path` is bad.
    fn request_screenshot(&mut self, frame: u64, path: &Path) {
        match VirtualFile::try_from(path) {
            Ok(file) => if let Ok(mut screenshots) = self.world.resource_mut::<Screenshots>() {
                screenshots.capture_at(frame, file);
            },
            Err(err) => self.screenshot_errors.push(err.context(format!("Can't save a screenshot to {path:?}")))
        }
    }

    /// Add a resource to this apps world.
    pub fn add_resource<R: Resource>(self, resource: R) -> Self {
        self.world.insert_resource(resource);
        return self;
    }

    /// Add a system to run once before the first update.
    pub fn on_startup<S, M>(self, system: S) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_startup_with(system, SystemInstruction::default())
    }

    /// Add a system to run once before the first update, ordered by `instruction`.
    pub fn on_startup_with<S, M>(mut self, system: S, instruction: SystemInstruction) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        let result = self.startup.append_system(system, instruction, std::iter::empty());
        self.record(result)
    }

    /// Add a system to run every update.
    pub fn on_update<S, M>(self, system: S) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_update_with(system, SystemInstruction::default())
    }

    /// Add a system to run every update, ordered by `instruction`. Systems without an order
    /// between them may run at the same time.
    pub fn on_update_with<S, M>(mut self, system: S, instruction: SystemInstruction) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        let result = self.update.append_system(system, instruction, std::iter::empty());
        self.record(result)
    }

    /// Add a system to run once before the first render frame, once [`Graphics`] exists.
    pub fn on_render_startup<S, M>(self, system: S) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_render_startup_with(system, SystemInstruction::default())
    }

    /// Add a system to run once before the first render frame, ordered by `instruction`.
    pub fn on_render_startup_with<S, M>(mut self, system: S, instruction: SystemInstruction) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        let result = self.render_startup.append_system(system, instruction, std::iter::empty());
        self.record(result)
    }

    /// Add a system to run every render frame.
    pub fn on_render_update<S, M>(self, system: S) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_render_update_with(system, SystemInstruction::default())
    }

    /// Add a system to run every render frame, ordered by `instruction`. The egui pass is open
    /// for every system in the `Normal` pin (the default).
    pub fn on_render_update_with<S, M>(mut self, system: S, instruction: SystemInstruction) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        let result = self.render.append_system(system, instruction, std::iter::empty());
        self.record(result)
    }

    /// Add a system to run every time the app is resumed: once at launch, then again after
    /// each suspension (on Android and iOS) or back/forward cache restore (on web). Runs on the
    /// event loop thread. Natively [`Graphics`] exists by then, on web it may not yet.
    pub fn on_resume<S, M>(self, system: S) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        self.on_resume_with(system, SystemInstruction::default())
    }

    /// Add a system to run every time the app is resumed, ordered by `instruction`.
    pub fn on_resume_with<S, M>(mut self, system: S, instruction: SystemInstruction) -> Self
        where S: IntoSystem<(), (), M> + 'static
    {
        let result = self.resume.append_system(system, instruction, std::iter::empty());
        self.record(result)
    }

    /// Add an already erased system to `schedule` under `key`, tagged with `metadata`. For
    /// systems built at runtime (such as ones loaded from scripts or wasm modules), which
    /// can't be told apart by their Rust type. A system already under `key` is replaced.
    pub fn add_system_raw(
        mut self,
        schedule: AppSchedule,
        key: SystemKey,
        system: ErasedSystem,
        instruction: SystemInstruction,
        metadata: impl IntoIterator<Item = SystemMeta>
    ) -> Self {
        let graph = match schedule {
            AppSchedule::Startup => &mut self.startup,
            AppSchedule::Update => &mut self.update,
            AppSchedule::RenderStartup => &mut self.render_startup,
            AppSchedule::Render => &mut self.render,
            AppSchedule::Resume => &mut self.resume,
        };
        let result = graph.append_raw(key, system, instruction, metadata.into_iter());
        self.record(result)
    }

    /// Record an error found while building the app, such as a plugin failing to load
    /// something. [`App::run`] returns the first one recorded.
    pub fn report_error(self, err: anyhow::Error) -> Self {
        self.record(Err(err))
    }

    /// Keep the first error from appending a system, so `run` can return it.
    fn record(mut self, result: anyhow::Result<()>) -> Self {
        if let Err(err) = result { self.build_error.get_or_insert(err); }
        return self;
    }

    /// Start the primary schedule and hand control over to the `winit` event loop. This
    /// creates the window, drives resize/redraw events into the `App`, and blocks until the
    /// event loop exits, or the frame limit is reached. A headless app runs its own loop
    /// instead.
    ///
    /// Before returning, the app asks its world's async tasks to finish, by cancelling the
    /// token from `World::shutdown_token`, and waits up to 5 seconds for them. The web can't
    /// wait, so tasks are only asked there.
    ///
    /// These environment variables override the builder settings, so any app can be run
    /// headless or captured without code changes:
    ///
    /// | Variable | Effect |
    /// | --- | --- |
    /// | `GEARBOX_HEADLESS` | `WIDTHxHEIGHT` (or `1` for 800x600): run [`headless`](Self::headless) |
    /// | `GEARBOX_FRAMES` | [`with_frame_limit`](Self::with_frame_limit) |
    /// | `GEARBOX_FIXED_TIMESTEP` | seconds: [`with_fixed_timestep`](Self::with_fixed_timestep) |
    /// | `GEARBOX_SCREENSHOT` | save the last frame to this path, with a 60 frame limit unless `GEARBOX_FRAMES` is set |
    ///
    /// # Errors
    ///
    /// Returns the first error from appending a system (a cycle or a contradicting pin) or
    /// passed to [`report_error`](Self::report_error), the async runtime failing to start, an
    /// invalid `GEARBOX_*` variable, a headless app's GPU failing to start or render, or an
    /// error from the event loop.
    ///
    /// # Panics
    ///
    /// Natively, if called from async code such as a `#[tokio::main]` function, as the app
    /// waits for the GPU on its own runtime.
    pub fn run(mut self) -> anyhow::Result<()> {
        if let Some(err) = self.build_error.take() { return Err(err) }

        // start logging, `try_init` as tests may run several apps in one process
        #[cfg(not(target_arch = "wasm32"))]
        let _ = env_logger::try_init();
        #[cfg(target_arch = "wasm32")]
        let _ = console_log::init_with_level(log::Level::Info);

        // apply the environment, then report bad screenshot paths from it and the builder
        self.apply_env(EnvOptions::from_env()?);
        for err in self.screenshot_errors.drain(..) { log::error!("{err:#}"); }

        if self.headless.is_some() && self.fixed_timestep.is_none() {
            self.fixed_timestep = Some(DEFAULT_FIXED_TIMESTEP);
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(size) = self.headless {
                return self.run_headless(size);
            }
            if !self.update_in_render() {
                self.spawn_update_thread();
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            if self.headless.is_some() {
                anyhow::bail!("Headless apps aren't supported on the web");
            }
        }

        let event_loop = EventLoop::with_user_event().build()?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::wrapper::AppWrapper;

            let mut wrapper = AppWrapper { app: self, render_pacer: Pacer::default() };
            event_loop.run_app(&mut wrapper)?;
        }
        #[cfg(target_arch = "wasm32")]
        {
            use winit::platform::web::EventLoopExtWebSys;
            use crate::wrapper::AppWrapper;

            let wrapper = AppWrapper { app: self, render_pacer: Pacer::default() };
            event_loop.spawn_app(wrapper);
        }

        Ok(())
    }

    /// Apply the `GEARBOX_*` environment variables over the builder settings.
    fn apply_env(&mut self, env: EnvOptions) {
        if let Some(size) = env.headless { self.headless = Some(size); }
        if let Some(frames) = env.frames { self.frame_limit = Some(frames); }
        if let Some(step) = env.fixed_timestep { self.fixed_timestep = Some(step); }
        if let Some(path) = env.screenshot {
            let frame = *self.frame_limit.get_or_insert(DEFAULT_SCREENSHOT_FRAME);
            self.request_screenshot(frame, &path);
        }
    }

    /// Whether the update graph runs from `render` rather than on its own thread: on web,
    /// which has no threads, and with a fixed time step, so updates stay in step with frames.
    fn update_in_render(&self) -> bool {
        cfg!(target_arch = "wasm32") || self.fixed_timestep.is_some()
    }

    /// Runs `future` on the calling thread until it finishes, using the app's runtime.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn block_on<F: Future>(&self, future: F) -> anyhow::Result<F::Output> {
        let runtime = self.runtime
            .as_ref()
            .context("The app has no async runtime")?;
        Ok(runtime.block_on(future))
    }

    /// Render offscreen at `size` until the frame limit, with no window or event loop.
    #[cfg(not(target_arch = "wasm32"))]
    fn run_headless(mut self, size: UVec2) -> anyhow::Result<()> {
        let vgpu = self.block_on(magician_vgpu::VirtualGpu::new_headless(size.x, size.y))??;
        self.world.insert_resource(Graphics(vgpu));
        self.world.insert_resource(Frame::default());
        configure_surface(&self.world, size.x, size.y);

        let mut pacer = Pacer::default();
        let result = loop {
            let rate = self.world.resource::<RenderRate>().map(|rate| rate.0).unwrap_or(0);
            if let Some(deadline) = pacer.too_early(rate) {
                std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                continue;
            }
            match self.render() {
                Ok(_) if self.finished => break Ok(()),
                Ok(_) => {}
                Err(err) => break Err(err),
            }
        };
        self.shutdown(SHUTDOWN_TIMEOUT);
        result
    }

    /// Stops the update thread and asks the world's async tasks to finish, then waits for both
    /// until `timeout` runs out. The web can't block, so nothing is waited for there.
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    pub(crate) fn shutdown(&self, timeout: Duration) {
        self.running.store(false, std::sync::atomic::Ordering::Release);

        #[cfg(target_arch = "wasm32")]
        if let Ok(tasks) = self.world.resource::<AsyncWorldTasks>() { tasks.request_shutdown(); }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let deadline = Instant::now() + timeout;
            loop {
                // checked before the tasks, so any the last update pass submitted are counted
                let updating = self.update_thread
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished());

                // asked on every pass, as a late task may have only just added the resource
                let open = self.world
                    .resource::<AsyncWorldTasks>()
                    .map_or(0, |tasks| {
                        tasks.request_shutdown();
                        tasks.open_tasks()
                    });
                if !updating && open == 0 { return }

                // the resource is released by now, as tasks may need it to submit others
                if Instant::now() >= deadline {
                    if updating { log::warn!("Exiting before the update thread finished"); }
                    if open > 0 { log::warn!("Exiting with {open} async task(s) unfinished"); }
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Move the startup and update graphs onto a thread that runs startup once, then runs
    /// update at [`UpdateRate`] until the app exits.
    #[cfg(not(target_arch = "wasm32"))]
    fn spawn_update_thread(&mut self) {
        use std::sync::atomic::Ordering;
        use anarchy::MultiThreadedExecutor;

        let world = self.world.clone();
        let startup = std::mem::take(&mut self.startup);
        let update = std::mem::take(&mut self.update);
        let running = Arc::clone(&self.running);
        let threads = self.update_threads;

        self.update_thread = Some(std::thread::spawn(move || {
            let mut errors = ErrorLog::default();
            errors.report("Startup", SingleThreadedExecutor::new().run(&world, &startup));

            let exec = MultiThreadedExecutor::new();
            // cleared, so each `run` call is a single pass and the pacing below decides when
            // the next one starts
            let single_pass = AtomicBool::new(false);
            let mut pacer = Pacer::default();
            while running.load(Ordering::Acquire) {
                let rate = world.resource::<UpdateRate>().map(|rate| rate.0).unwrap_or(0);
                if let Some(deadline) = pacer.too_early(rate) {
                    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                    continue;
                }
                set_delta::<UpdateDeltaTime>(&world, pacer.start_pass());
                errors.report("Update", exec.run(&world, &update, threads, &single_pass));
            }
        }));
    }

    /// Run one update pass from the render loop: every frame with a fixed time step,
    /// otherwise whenever [`UpdateRate`] says one is due.
    fn tick_update(&mut self) {
        let delta = match self.fixed_timestep {
            Some(step) => step.as_secs_f32(),
            None => {
                let rate = self.world.resource::<UpdateRate>().map(|rate| rate.0).unwrap_or(0);
                if self.update_pacer.too_early(rate).is_some() { return }
                self.update_pacer.start_pass()
            }
        };

        // startup is taken on the first pass, so it only runs once
        let startup = std::mem::take(&mut self.startup);
        let result = self.render_exec.run(&self.world, &startup);
        self.update_errors.report("Startup", result);

        set_delta::<UpdateDeltaTime>(&self.world, delta);
        let result = self.render_exec.run(&self.world, &self.update);
        self.update_errors.report("Update", result);
    }

    /// Reconfigure the GPU surface and [`WindowDimensions`] resource after a window resize.
    /// Run the resume graph, called whenever the event loop resumes.
    pub(crate) fn resume(&mut self) {
        let result = self.render_exec.run(&self.world, &self.resume);
        self.render_errors.report("Resume", result);
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        configure_surface(&self.world, width, height);
    }

    /// Run one frame: begin a [`RenderFrame`], run the render graphs against it, submit the
    /// frame, and record [`RenderDeltaTime`]. Returns false if the frame was skipped, because
    /// [`Graphics`] doesn't exist yet or the surface can't be drawn to (e.g. the window is
    /// hidden), in which case nothing has requested the next redraw.
    pub(crate) fn render(&mut self) -> anyhow::Result<bool> {
        // with a fixed time step, background loads finish before the frame that can use them,
        // so every run sees each asset arrive on the same frame
        #[cfg(not(target_arch = "wasm32"))]
        if self.fixed_timestep.is_some() {
            // cloned so the resource isn't held while waiting, as loads may start others
            let loads = self.world
                .resource::<BackgroundLoads>()
                .ok()
                .map(|loads| loads.clone());
            if let Some(loads) = loads { loads.wait(); }
        }

        // a fixed time step updates only on frames that render, so frame N always follows
        // N updates; otherwise updates keep their own pace while frames can't render
        if self.update_in_render() && self.fixed_timestep.is_none() {
            self.tick_update();
        }

        // get start time and vgpu
        let start = Instant::now();
        let Ok(vgpu) = self.world.resource::<Graphics>()
            else { return Ok(false) };

        // start and insert `Frame`
        {
            let Some(frame) = RenderFrame::begin(&vgpu)?
                else { return Ok(false) };
            self.world.resource_mut::<Frame>()?.store(frame);
        }
        let frame_number = {
            let mut count = self.world.resource_mut::<FrameCount>()?;
            count.0 += 1;
            count.0
        };

        // record delta time as the interval between frame starts, so it covers any time spent
        // waiting on the render rate cap or vsync and not just the work done this frame
        let previous = self.last_render.replace(start).unwrap_or(start);
        let deltatime = match self.fixed_timestep {
            Some(step) => step.as_secs_f32(),
            None => start.duration_since(previous).as_secs_f32(),
        };
        set_delta::<RenderDeltaTime>(&self.world, deltatime);
        if self.fixed_timestep.is_some() {
            self.tick_update();
        }

        if !self.render_started {
            self.render_started = true;
            let result = self.render_exec.run(&self.world, &self.render_startup);
            self.render_errors.report("Render startup", result);
        }
        let result = self.render_exec.run(&self.world, &self.render);
        self.render_errors.report("Render", result);

        let frame = self.world.resource_mut::<Frame>()?
            .take()
            .expect("Frame lost");

        // finalize frame, capturing it if a screenshot is due
        let due = self.world.resource_mut::<Screenshots>()?.take_due(frame_number);
        if due.is_empty() {
            frame.submit(&vgpu);
        } else {
            match frame.submit_and_capture(&vgpu) {
                Ok(capture) => {
                    let capture = Arc::new(capture);
                    for file in due {
                        let capture = Arc::clone(&capture);
                        self.world().submit_async_task(|_w| async move {
                            match save_capture(&capture, &file).await {
                                Ok(()) => log::info!("Saved frame {frame_number} to {:?}", file),
                                Err(err) => log::error!("{err:#}"),
                            }
                        })?;
                    }
                },
                Err(err) => log::error!("Failed to capture frame {frame_number}: {err:#}"),
            }
        }

        if self.frame_limit.is_some_and(|limit| frame_number >= limit) {
            self.finished = true;
        }
        Ok(true)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for App {
    /// Stops the runtime without waiting, as `shutdown` has already given tasks their time.
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() { runtime.shutdown_background(); }
    }
}

/// Starts the runtime for an app's async tasks.
#[cfg(not(target_arch = "wasm32"))]
fn start_runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(ASYNC_THREADS)
        .max_blocking_threads(BLOCKING_THREADS)
        .thread_name("gearbox-async")
        .enable_all()
        .build()
        .context("Failed to start the async runtime")
}

/// Configure the GPU surface for a `width` by `height` window and update [`WindowDimensions`].
/// Does nothing while either is 0 or before [`Graphics`] exists.
pub(crate) fn configure_surface(world: &World, width: u32, height: u32) {
    if width == 0 || height == 0 { return }
    let Ok(mut vgpu) = world.resource_mut::<Graphics>() else { return };

    vgpu.resize(width, height);
    drop(vgpu);
    if let Ok(mut dimensions) = world.resource_mut::<WindowDimensions>() {
        dimensions.0 = UVec2::new(width, height);
    }
}

/// Write `seconds` into the delta time resource `D`.
fn set_delta<D: Resource + anarchy::ResourceMeta + std::ops::DerefMut<Target = f32>>(world: &World, seconds: f32) {
    if let Ok(mut delta) = world.resource_mut::<D>() { **delta = seconds; }
}

#[cfg(test)]
mod tests {
    use anarchy::{ResMut, SystemPin, after, after_meta, pin};
    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::wasm_bindgen_test;

    use crate::{plugin, system};
    use super::*;

    /// The names of the systems that ran, in order.
    #[derive(Debug, Default, Resource)]
    struct Ran(Vec<&'static str>);

    /// Tags the systems `last` waits for.
    struct Early;

    #[plugin(plugins(HandwrittenPlugin), resources(Ran::default()), build(finish_macro_plugin))]
    struct MacroPlugin { greeting: &'static str }

    fn finish_macro_plugin(plugin: MacroPlugin, app: App) -> App {
        app.world().resource_mut::<Ran>().unwrap().0.push(plugin.greeting);
        app
    }

    // declared out of order, so only the instructions can put them in order
    #[system(MacroPlugin, Update, after_meta([TypeId::of::<Early>()]))]
    fn last(mut ran: ResMut<Ran>) { ran.0.push("last"); }

    #[system(MacroPlugin, Update, [Early], pin(SystemPin::Normal), after(first))]
    fn second(mut ran: ResMut<Ran>) { ran.0.push("second"); }

    #[system(MacroPlugin, Update, [Early])]
    fn first(mut ran: ResMut<Ran>) { ran.0.push("first"); }

    #[system(MacroPlugin, Startup)]
    #[system(MacroPlugin, Render)]
    fn in_two_schedules() {}

    #[system(MacroPlugin, Update)]
    #[cfg(any())]
    fn compiled_out() {}

    struct HandwrittenPlugin;
    impl Plugin for HandwrittenPlugin {
        fn build(self, app: App) -> App { app.add_plugin_systems::<Self>() }
    }

    #[system(HandwrittenPlugin, Resume)]
    fn on_handwritten() {}

    #[plugin]
    struct CyclePlugin;

    #[system(CyclePlugin, Update, after(cycle_b))]
    fn cycle_a() {}

    #[system(CyclePlugin, Update, after(cycle_a))]
    fn cycle_b() {}

    /// How many systems each schedule of `app` has, in the order of `AppSchedule`'s variants.
    fn system_counts(app: &App) -> [usize; 5] {
        [&app.startup, &app.update, &app.render_startup, &app.render, &app.resume].map(|graph| graph.nodes().count())
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn macro_plugin_adds_its_own_systems_once() {
        let base = system_counts(&App::new());
        let app = App::new()
            .add_plugin(MacroPlugin { greeting: "built" })
            .add_plugin(MacroPlugin { greeting: "ignored" });

        let counts = system_counts(&app);
        let added: Vec<_> = counts.iter().zip(base).map(|(count, base)| count - base).collect();
        assert_eq!(added, [1, 3, 0, 1, 1]);
        assert!(app.build_error.is_none());
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn macro_systems_follow_their_order_and_tags() {
        let app = App::new().add_plugin(MacroPlugin { greeting: "built" });
        SingleThreadedExecutor::new().run(&app.world, &app.update).unwrap();
        assert_eq!(app.world.resource::<Ran>().unwrap().0, ["built", "first", "second", "last"]);
    }

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn conflicting_macro_systems_are_reported() {
        let app = App::new().add_plugin(CyclePlugin);
        assert!(app.build_error.is_some());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn world_tasks_run_on_the_apps_runtime() {
        let app = App::new();
        let task = app.world
            .submit_async_task(|_world| std::future::pending::<()>())
            .unwrap();
        assert_eq!(app.runtime.as_ref().unwrap().metrics().num_alive_tasks(), 1);
        task.cancel();

        let task = app.world.submit_async_task(|_world| async { 1 + 2 }).unwrap();
        assert_eq!(app.block_on(async { task.await }).unwrap().unwrap(), 3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn dropping_an_app_does_not_wait_for_blocking_work() {
        let (started, wait_for_start) = std::sync::mpsc::channel();
        let app = App::new();
        app.world.submit_async_task(|_world| async move {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(3));
        }).unwrap();
        wait_for_start.recv().unwrap();

        let start = Instant::now();
        drop(app);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shutdown_waits_for_tasks_to_clean_up() {
        let app = App::new();
        let cleaned_up = Arc::new(AtomicBool::new(false));

        // the slow cleanup would be missed if shutdown didn't wait
        let shutdown = app.world.shutdown_token().unwrap();
        let done = Arc::clone(&cleaned_up);
        app.world.submit_async_task(|_world| async move {
            shutdown.cancelled().await;
            std::thread::sleep(Duration::from_millis(100));
            done.store(true, std::sync::atomic::Ordering::Release);
        }).unwrap();

        app.shutdown(Duration::from_secs(10));
        assert!(cleaned_up.load(std::sync::atomic::Ordering::Acquire));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shutdown_gives_up_on_tasks_that_never_finish() {
        let app = App::new();
        let task = app.world
            .submit_async_task(|_world| std::future::pending::<()>())
            .unwrap();

        let start = Instant::now();
        app.shutdown(Duration::from_millis(50));
        assert!(start.elapsed() >= Duration::from_millis(50));
        assert!(!task.is_finished());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shutdown_waits_for_tasks_from_the_last_update() {
        static STARTED: AtomicBool = AtomicBool::new(false);
        static SAVED: AtomicBool = AtomicBool::new(false);

        /// Submits a slow task at the end of a slow update pass.
        fn submit_late(world: World) {
            use std::sync::atomic::Ordering;

            if STARTED.swap(true, Ordering::AcqRel) { return }
            std::thread::sleep(Duration::from_millis(100));
            world.submit_async_task(|_world| async {
                std::thread::sleep(Duration::from_millis(100));
                SAVED.store(true, Ordering::Release);
            }).unwrap();
        }

        let mut app = App::new().on_update(submit_late);
        app.spawn_update_thread();
        while !STARTED.load(std::sync::atomic::Ordering::Acquire) { std::thread::yield_now(); }

        app.shutdown(Duration::from_secs(10));
        assert!(SAVED.load(std::sync::atomic::Ordering::Acquire));
    }

    #[cfg(unix)]
    #[test]
    fn bad_screenshot_paths_are_kept_for_logging() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        // nebfs paths must be UTF-8
        let app = App::new()
            .with_screenshot(1, "good.png")
            .with_screenshot(1, Path::new(OsStr::from_bytes(b"bad\xff.png")));
        assert_eq!(app.screenshot_errors.len(), 1);
        assert!(app.screenshot_errors[0].to_string().contains("bad"));
        assert_eq!(app.world.resource_mut::<Screenshots>().unwrap().take_due(1).len(), 1);
    }
}
