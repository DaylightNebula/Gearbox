//! `gearbox` is an ECS-based renderer and app framework built on [`anarchy`] (ECS) and `winit`
//! (windowing), using [`magician_vgpu`] for its GPU abstraction over `wgpu`.
//!
//! This crate brings Gearbox's crates together and re-exports each one behind a feature:
//!
//! | Crate | Feature | Exported as |
//! | --- | --- | --- |
//! | `gearbox_core` | always on | `gearbox::*` |
//! | `gearbox_asset` | `asset`, turned on by `render` and `ui` | `gearbox::*`, `gearbox::vault` |
//! | `gearbox_render` | `render` (default) | `gearbox::*` |
//! | `gearbox_ui` | `ui` (default) | `gearbox::ui` |
//! | `gearbox_egui` | `egui` (default) | `gearbox::*`, `gearbox::egui` |
//! | `gearbox_skeletal` | `skeletal` | `gearbox::skeletal` |
//! | `gearbox_rapier` | `rapier` | `gearbox::rapier` |
//!
//! An [`App`] runs an `anarchy` `World` inside a `winit` window, with a primary update graph
//! ticked at a fixed rate and a render graph run once per frame. Functionality is added to an
//! `App` through [`Plugin`]s: add the ones you need, or [`DefaultPlugins`] for the usual set.
//!
//! This project is early and work in progress; little of the API is set in stone.

#![allow(ambiguous_glob_reexports)]

mod default_plugins;

pub use default_plugins::*;
pub use gearbox_core::*;

#[cfg(feature = "asset")]
pub use gearbox_asset::*;

#[cfg(feature = "render")]
pub use gearbox_render::*;

#[cfg(feature = "egui")]
pub use gearbox_egui as egui;
#[cfg(feature = "egui")]
pub use gearbox_egui::*;

#[cfg(feature = "rapier")]
pub use gearbox_rapier as rapier;
#[cfg(feature = "skeletal")]
pub use gearbox_skeletal as skeletal;
#[cfg(feature = "ui")]
pub use gearbox_ui as ui;

/// The shaders of every enabled crate, and the types they take.
#[cfg(feature = "asset")]
pub mod shaders {
    pub use gearbox_asset::shaders::*;
    #[cfg(feature = "render")]
    pub use gearbox_render::shaders::*;
    #[cfg(feature = "skeletal")]
    pub use gearbox_skeletal::shaders::*;
}

/// Every asset vault: the generic traits and texture vaults, and the renderer's material and
/// mesh vaults.
#[cfg(feature = "asset")]
pub mod vault {
    pub use gearbox_asset::*;
    #[cfg(feature = "render")]
    pub use gearbox_render::vault::*;
}
