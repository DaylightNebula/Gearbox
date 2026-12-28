//! The shaders for this crate's materials and meshes, written in Rust and compiled to WGSL by
//! `magician_rust::build` (see `build.rs`) via the `magician-vgpu` shader DSL (the `#[shader]`,
//! `ShaderGroup`, `ShaderLayout`, and `BindableObject` macros). The `SHADER_*` constants hold the
//! WGSL, which the matching `Material` or `Mesh` builds its render pipeline from.
//!
//! The compiler only reads this folder. A shader can't use a type from another crate, and names
//! another file here as `crate::<file>`, which `lib.rs` re-exports to make it valid Rust.

pub mod basic_material;
pub mod basic_vertex;
pub mod common;
pub mod simple_textured;
pub mod simple_textured_atlas;
