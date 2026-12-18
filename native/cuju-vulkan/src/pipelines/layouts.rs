//! Descriptor set layouts and the pipeline layouts built from them.

use ash::vk;
use cuju_platform::PlatformError;

use super::PipelineLibrary;
use super::target::PrimitiveKind;

impl PipelineLibrary {
    pub(super) fn create_set_layouts(&mut self, device: &ash::Device) -> Result<(), PlatformError> {
        self.create_kind_set0_layouts(device)?;
        self.blur_set0_layout = create_dsl(
            device,
            &[vk::DescriptorSetLayoutBinding::default()
                .binding(9)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)],
        )?;

        self.path_pass_set0_layout = create_dsl(
            device,
            &[vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX)],
        )?;

        self.texture_set1_layout = create_dsl(
            device,
            &[
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(1)
                    .descriptor_type(vk::DescriptorType::SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            ],
        )?;

        self.path_coverage_set1_layout = create_dsl(
            device,
            &[
                vk::DescriptorSetLayoutBinding::default()
                    .binding(3)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(4)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            ],
        )?;

        self.backdrop_set2_layout = create_dsl(
            device,
            &[vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)],
        )?;

        Ok(())
    }

    /// Set 0 layout for each primitive kind: uniforms, its instance buffer, and the clip buffer.
    fn create_kind_set0_layouts(&mut self, device: &ash::Device) -> Result<(), PlatformError> {
        for kind in PrimitiveKind::ALL {
            let mut bindings = vec![
                vk::DescriptorSetLayoutBinding::default()
                    .binding(0)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(kind.storage_binding())
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
                vk::DescriptorSetLayoutBinding::default()
                    .binding(3)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
            ];
            if kind == PrimitiveKind::Layer {
                bindings.push(
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(8)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                );
            }
            self.kind_set0_layouts[kind as usize] = create_dsl(device, &bindings)?;
        }
        Ok(())
    }

    /// Requires the set layouts created by [`Self::create_set_layouts`].
    pub(super) fn create_pipeline_layouts(
        &mut self,
        device: &ash::Device,
    ) -> Result<(), PlatformError> {
        for kind in PrimitiveKind::ALL {
            let set0 = self.kind_set0_layouts[kind as usize];
            let sets: Vec<vk::DescriptorSetLayout> = match kind {
                PrimitiveKind::Quad | PrimitiveKind::Shadow | PrimitiveKind::Underline => {
                    vec![set0]
                }
                PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite => {
                    vec![set0, self.texture_set1_layout]
                }
                PrimitiveKind::Layer => {
                    vec![set0, self.texture_set1_layout, self.backdrop_set2_layout]
                }
                PrimitiveKind::Path => {
                    vec![set0, self.path_coverage_set1_layout]
                }
            };
            self.kind_pipeline_layouts[kind as usize] = create_pipeline_layout(device, &sets)?;
        }
        self.blur_pipeline_layout =
            create_pipeline_layout(device, &[self.blur_set0_layout, self.texture_set1_layout])?;
        self.path_pass_pipeline_layout =
            create_pipeline_layout(device, &[self.path_pass_set0_layout])?;
        Ok(())
    }
}

fn create_dsl(
    device: &ash::Device,
    bindings: &[vk::DescriptorSetLayoutBinding<'_>],
) -> Result<vk::DescriptorSetLayout, PlatformError> {
    let create_information = vk::DescriptorSetLayoutCreateInfo::default().bindings(bindings);
    unsafe { device.create_descriptor_set_layout(&create_information, None) }.map_err(|error| {
        PlatformError::InitializationFailed(format!(
            "vkCreateDescriptorSetLayout failed: {error}"
        ))
    })
}

fn create_pipeline_layout(
    device: &ash::Device,
    set_layouts: &[vk::DescriptorSetLayout],
) -> Result<vk::PipelineLayout, PlatformError> {
    let create_information = vk::PipelineLayoutCreateInfo::default().set_layouts(set_layouts);
    unsafe { device.create_pipeline_layout(&create_information, None) }.map_err(|error| {
        PlatformError::InitializationFailed(format!("vkCreatePipelineLayout failed: {error}"))
    })
}
