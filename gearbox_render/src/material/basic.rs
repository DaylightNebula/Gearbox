use anarchy::{AsAny, EntityID, World};
use getset::Getters;
use magician_vgpu::{BindGroupProvider, BindableObject, MutableBuffer, Pipeline, PipelineBuilder, ShaderSource, ShaderType, SinglePass, VirtualGpu, glam::Vec4};
use mutual::CowData;
use wgpu::{BufferUsages, ShaderStages};

use crate::{Camera, Material};

/// A basic material that defines only a color to draw with the
/// material with.
#[derive(Clone, Getters, AsAny)]
#[getset(get = "pub")]
pub struct BasicMaterial {
    buffers: CowData<(BindableObject<crate::shaders::basic_material::BasicMaterial>, BindableObject<crate::shaders::common::EmptyBindable>)>,
    color: Vec4
}

impl BasicMaterial {
    /// Creates a new `BasicMaterial` with the given flat RGBA `color`.
    pub fn new(color: Vec4) -> Self {
        Self { buffers: CowData::null(), color }
    }
}

impl Material for BasicMaterial {
    fn create_pipeline<'a>(&self, vgpu: &magician_vgpu::VirtualGpu, _world: &World) -> anyhow::Result<PipelineBuilder<'a>> {
        Ok(
            Pipeline::builder("Basic Material Shader")
                .source(
                    ShaderType::Fragment, 
                    ShaderSource {
                        source: crate::shaders::basic_material::SHADER_primary_fs_main.into(),
                        main_function: "primary_fs_main".into()
                    }
                )
                .depth_format(wgpu::TextureFormat::Depth32Float)
                .layout_raw::<crate::shaders::basic_material::BasicMaterial>(0, crate::shaders::basic_material::BasicMaterial::layout(vgpu, ShaderStages::VERTEX_FRAGMENT))
                .layout_raw::<crate::shaders::common::EmptyBindable>(1, crate::shaders::common::EmptyBindable::layout(vgpu, ShaderStages::VERTEX_FRAGMENT))
                .layout_raw::<crate::shaders::common::CameraInput>(2, crate::shaders::common::CameraInput::layout(vgpu, ShaderStages::VERTEX_FRAGMENT))
        )
    }

    fn prep_render_entity(
        &self,
        vgpu: &VirtualGpu, 
        pass: &mut SinglePass, 
        _world: &World,
        camera: &Camera, 
        _entity: EntityID
    ) -> anyhow::Result<()> {
        // get camera bindable or fail
        let Some(bindable) = camera.bindable()
            else { return Ok(()) };

        if self.buffers.is_null() {
            let material_buffer = MutableBuffer::new(vgpu, &self.color.into(), BufferUsages::UNIFORM);
            let material_bind = BindableObject::<crate::shaders::basic_material::BasicMaterial>::from_inputs(vgpu, &material_buffer);

            let empty = BindableObject::<crate::shaders::common::EmptyBindable>::from_inputs(vgpu, &());

            self.buffers.set((material_bind, empty));
        }
    
        // draw buffers
        pass.bind(bindable);
        pass.bind(&self.buffers.get_ref().0);
        pass.bind(&self.buffers.get_ref().1);

        Ok(())
    }
}
