//! The bind group this crate's texture atlas is bound with.

use magician_vgpu::{macros::BindableObject, rust::{macros::*, *}};

/// The bindless-array fallback: a single growable texture atlas plus its current pixel
/// dimensions, used to remap a permanent per-material pixel-space rect into a normalized atlas
/// UV. See [`AtlasTextureVault`](crate::AtlasTextureVault).
///
/// Shaders can only use types from their own crate, so one that samples the atlas declares this
/// group again with the same fields, as `gearbox_render`'s do.
///
/// Fields:
/// * atlas: The atlas texture
/// * atlas_size: (width, height, unused, unused), in pixels; only changes when the atlas grows
/// * global_sampler: Sampler for the atlas
#[derive(ShaderGroup, BindableObject)]
pub struct AtlasTextures {
    pub atlas: Texture2D,
    #[uniform] pub atlas_size: Vec4,
    pub global_sampler: Sampler
}
