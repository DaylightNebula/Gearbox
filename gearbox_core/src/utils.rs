use std::sync::{Arc, Condvar, Mutex, PoisonError};

use anarchy::{AsyncTaskCreator, Resource, World};
use derive_more::{Deref, DerefMut};

/// ECS event wrapping a raw `winit::event::WindowEvent`. Sent into the `World` for every
/// window event received by the event loop, so systems can react to input, resizes, etc. Read
/// it with an `Event<WindowEvent>` system parameter.
#[derive(Debug, Clone, Deref, DerefMut)]
pub struct WindowEvent(pub winit::event::WindowEvent);

/// ECS event wrapping a raw `winit::event::DeviceEvent`. Sent into the `World` for every
/// device event received by the event loop, so systems can react to input, resizes, etc. Read
/// it with an `Event<DeviceEvent>` system parameter.
#[derive(Debug, Clone, Deref, DerefMut)]
pub struct DeviceEvent(pub winit::event::DeviceEvent);

/// Resource counting a world's background asset loads, which [`submit_load`] starts. Other
/// async tasks aren't counted. Clones share one count.
#[derive(Debug, Default, Clone, Resource)]
pub struct BackgroundLoads(Arc<(Mutex<usize>, Condvar)>);

impl BackgroundLoads {
    /// The number of loads that haven't finished yet.
    pub fn count(&self) -> usize {
        *self.0.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Blocks until every load has finished or failed, logging a warning every 10 seconds.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn wait(&self) {
        const WARN_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

        let mut count = self.0.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while *count > 0 {
            let (next, timeout) = self.0.1
                .wait_timeout(count, WARN_AFTER)
                .unwrap_or_else(PoisonError::into_inner);
            count = next;
            if timeout.timed_out() && *count > 0 {
                log::warn!("Still waiting for {} asset load(s) before the next frame", *count);
            }
        }
    }

    /// Counts one more load, until the returned guard is dropped.
    fn start(&self) -> LoadGuard {
        *self.0.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        LoadGuard(self.clone())
    }
}

/// Counts one load as unfinished until dropped, even if the load panics or is cancelled.
struct LoadGuard(BackgroundLoads);

impl Drop for LoadGuard {
    fn drop(&mut self) {
        let (count, changed) = &*self.0.0;
        *count
            .lock()
            .unwrap_or_else(PoisonError::into_inner) -= 1;
        changed.notify_all();
    }
}

/// Loads an asset in the background, as one of `world`'s async tasks.
///
/// Natively, an app with a fixed time step waits for these loads before each frame, so assets
/// always arrive on the same frame. Submit work that doesn't end by itself, such as a network
/// loop, with `World::submit_async_task` instead, or those apps would wait for it forever.
///
/// # Parameters
/// * world: The world to run the load in.
/// * load: Loads the asset and stores it, handling its own errors.
///
/// # Errors
/// * The world's async runtime doesn't exist yet and can't be started.
pub fn submit_load<F>(world: &World, load: F) -> anyhow::Result<()>
    where F: Future<Output = ()> + Send + 'static
{
    world.init_resource_with(BackgroundLoads::default);
    let guard = world.resource::<BackgroundLoads>()?.start();

    world.submit_async_task(|_world| async move {
        let _guard = guard;
        load.await;
    })?;
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::{sync::atomic::{AtomicBool, Ordering}, time::Duration};

    use super::*;

    #[test]
    fn waiting_covers_loads_but_not_other_tasks() {
        let world = World::default();
        let loaded = Arc::new(AtomicBool::new(false));
        world.submit_async_task(|_world| std::future::pending::<()>()).unwrap();

        let done = Arc::clone(&loaded);
        submit_load(&world, async move {
            std::thread::sleep(Duration::from_millis(100));
            done.store(true, Ordering::Release);
        }).unwrap();

        let loads = world.resource::<BackgroundLoads>().unwrap().clone();
        assert_eq!(loads.count(), 1);
        loads.wait();
        assert!(loaded.load(Ordering::Acquire));
        assert_eq!(loads.count(), 0);
    }

    #[test]
    fn a_load_that_panics_is_not_waited_for() {
        let world = World::default();
        submit_load(&world, async { panic!("a load panicked") }).unwrap();

        let loads = world.resource::<BackgroundLoads>().unwrap().clone();
        loads.wait();
        assert_eq!(loads.count(), 0);
    }
}
