//! Shader types shared across materials: the camera uniform bound in bind group 2, and the
//! texture vaults bound in group 1.

use bytemuck::{Pod, Zeroable};
use magician_vgpu::{macros::*, rust::{macros::*, *}};

/// The bindable shader group exposing a [`Camera`] uniform, bound at group 2 by
/// every material/mesh pipeline in `gearbox`.
#[derive(ShaderGroup, BindableObject)]
pub struct CameraInput {
    #[uniform] pub camera: Camera
}

/// GPU-side layout of camera data: world-space view position and the combined
/// view-projection matrix, written each frame by `gearbox::Camera::update`.
#[repr(C)]
#[derive(Pod, Zeroable, Clone, Copy, UniformBufferObject)]
pub struct Camera {
    pub view_pos: Vec4,
    pub view_proj: Mat4
}

/// Every texture in the bindless array vault, and the sampler they share. Must match the bind
/// group layout of [`gearbox_asset::BindlessArrayTextureVault`].
#[derive(ShaderGroup, BindableObject)]
pub struct BindlessTextures {
    pub textures: BindlessArray<Texture2D>,
    pub global_sampler: Sampler
}

/// The bindless-array fallback: a texture atlas plus its current pixel dimensions. Must match
/// [`gearbox_asset::shaders::AtlasTextures`], which describes the fields and is what the atlas
/// is bound with.
#[derive(ShaderGroup, BindableObject)]
pub struct AtlasTextures {
    pub atlas: Texture2D,
    #[uniform] pub atlas_size: Vec4,
    pub global_sampler: Sampler
}

/// Fills a bind group that a material doesn't use.
#[derive(ShaderGroup, BindableObject)]
pub struct EmptyBindable {}

#[cfg(test)]
mod tests {
    use magician_vgpu::BindGroupProvider;

    /// Only compiles while the atlas group has the same inputs, in the same order, as the one
    /// `gearbox_asset` binds.
    #[allow(dead_code)]
    fn atlas_textures_match_the_asset_crate<'a>(
        input: <gearbox_asset::shaders::AtlasTextures as BindGroupProvider>::Input<'a>
    ) -> <super::AtlasTextures as BindGroupProvider>::Input<'a> {
        input
    }
}
