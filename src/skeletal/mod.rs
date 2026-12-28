use crate::plugin;

pub mod anim;
pub mod data;
pub mod loader;
pub mod mesh;
pub mod model;
pub mod vault;

pub use anim::*;
pub use data::*;
pub use loader::*;
pub use mesh::*;
pub use model::*;
pub use vault::*;

/// Adds skinned-mesh loading (glTF/FBX) and rendering to a `crate::App`.
/// Registers the `SkeletalMeshVault` resource; see `vault::SkeletalMeshVaultPlugin`.
#[plugin(plugins(SkeletalMeshVaultPlugin), resources(AnimationVault::default()))]
pub struct SkeletalMeshPlugin;
