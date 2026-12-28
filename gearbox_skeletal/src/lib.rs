//! Skinned mesh loading (glTF/FBX), animation and rendering for Gearbox, see
//! [`SkeletalMeshPlugin`].

#![allow(ambiguous_glob_reexports)]
#![recursion_limit = "256"]

// the plugin macros generate `::gearbox` paths, which are all in `gearbox_core`
extern crate gearbox_core as gearbox;

use gearbox_core::plugin;

pub mod anim;
pub mod data;
pub mod loader;
pub mod mesh;
pub mod model;
pub mod shaders;
pub mod vault;

pub use anim::*;
pub use data::*;
pub use loader::*;
pub use mesh::*;
pub use model::*;
pub use vault::*;

/// Adds skinned-mesh loading (glTF/FBX) and rendering to a `gearbox_core::App`.
/// Registers the `SkeletalMeshVault` resource; see `vault::SkeletalMeshVaultPlugin`.
#[plugin(plugins(SkeletalMeshVaultPlugin), resources(AnimationVault::default()))]
pub struct SkeletalMeshPlugin;
