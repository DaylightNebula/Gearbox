//! Gearbox's mesh renderer. Add [`GearboxRenderPlugin`] to an app to get a main render pass that
//! draws every entity carrying a [`Transform`](gearbox_core::Transform), [`MaterialRef`] and
//! [`MeshRef`], as seen through the first entity found with a [`Camera`]. [`shapes`] provides a
//! [`ShapeBuilder`] for generating primitive meshes.

#![allow(ambiguous_glob_reexports)]
#![recursion_limit = "256"]

// the plugin macros generate `::gearbox` paths, which are all in `gearbox_core`
extern crate gearbox_core as gearbox;

pub mod camera;
pub mod main_pass;
pub mod material;
pub mod mesh;
pub mod shaders;
pub mod shapes;
pub mod vault;

pub use camera::*;
pub use main_pass::*;
pub use material::*;
pub use mesh::*;
pub use shapes::*;
pub use vault::*;

// shaders name each other from the root of the `shaders` folder, see its docs
pub(crate) use shaders::{basic_vertex, common};
