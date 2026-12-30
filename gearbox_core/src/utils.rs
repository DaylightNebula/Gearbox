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
