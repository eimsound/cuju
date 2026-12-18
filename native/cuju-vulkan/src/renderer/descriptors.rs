//! Descriptor set allocation and writes.

use std::mem::size_of;

use ash::vk;
use cuju_platform::PlatformError;

use super::VulkanRenderer;
use crate::pipelines::{BlurUniforms, CompositeUniforms, PrimitiveKind, Uniforms};

impl VulkanRenderer {
    pub(super) fn update_all_set0_descriptors(&self) {
        for kind in PrimitiveKind::ALL {
            let set = self.kind_set0[kind as usize];
            let uniform_information = [vk::DescriptorBufferInfo::default()
                .buffer(self.uniform_buffer.buffer)
                .offset(0)
                .range(size_of::<Uniforms>() as u64)];
            let storage_information = [vk::DescriptorBufferInfo::default()
                .buffer(self.kind_buffers[kind as usize].buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)];
            let clip_information = [vk::DescriptorBufferInfo::default()
                .buffer(self.clip_buffer.buffer)
                .offset(0)
                .range(vk::WHOLE_SIZE)];
            let composite_information = [vk::DescriptorBufferInfo::default()
                .buffer(self.uniform_buffer.buffer)
                .offset(0)
                .range(size_of::<CompositeUniforms>() as u64)];

            let mut writes = vec![
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                    .buffer_info(&uniform_information),
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(kind.storage_binding())
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(&storage_information),
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(3)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(&clip_information),
            ];
            if kind == PrimitiveKind::Layer {
                writes.push(
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(8)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                        .buffer_info(&composite_information),
                );
            }
            unsafe {
                self.context.device.update_descriptor_sets(&writes, &[]);
            }
        }

        // Blur Set 0 (binding 9)
        let blur_information = [vk::DescriptorBufferInfo::default()
            .buffer(self.uniform_buffer.buffer)
            .offset(0)
            .range(size_of::<BlurUniforms>() as u64)];
        let blur_write = [vk::WriteDescriptorSet::default()
            .dst_set(self.blur_set0)
            .dst_binding(9)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(&blur_information)];
        unsafe {
            self.context.device.update_descriptor_sets(&blur_write, &[]);
        }

        // Path coverage pass Set 0 (binding 0)
        let path_uniform_information = [vk::DescriptorBufferInfo::default()
            .buffer(self.uniform_buffer.buffer)
            .offset(0)
            .range(size_of::<Uniforms>() as u64)];
        let path_write = [vk::WriteDescriptorSet::default()
            .dst_set(self.path_pass_set0)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(&path_uniform_information)];
        unsafe {
            self.context.device.update_descriptor_sets(&path_write, &[]);
        }
    }
}

pub(super) fn alloc_set(
    device: &ash::Device,
    pool: vk::DescriptorPool,
    layout: vk::DescriptorSetLayout,
) -> Result<vk::DescriptorSet, PlatformError> {
    let layouts = [layout];
    let allocate_information = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool)
        .set_layouts(&layouts);
    let sets = unsafe { device.allocate_descriptor_sets(&allocate_information) }.map_err(
        |error| PlatformError::Backend(format!("vkAllocateDescriptorSets failed: {error}")),
    )?;
    Ok(sets[0])
}

pub(super) fn write_texture_set1(
    device: &ash::Device,
    set: vk::DescriptorSet,
    view: vk::ImageView,
    sampler: vk::Sampler,
) {
    let image_information = [vk::DescriptorImageInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let sampler_information = [vk::DescriptorImageInfo::default().sampler(sampler)];
    let writes = [
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&image_information),
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::SAMPLER)
            .image_info(&sampler_information),
    ];
    unsafe {
        device.update_descriptor_sets(&writes, &[]);
    }
}

pub(super) fn write_backdrop_set2(
    device: &ash::Device,
    set: vk::DescriptorSet,
    view: vk::ImageView,
) {
    let image_information = [vk::DescriptorImageInfo::default()
        .image_view(view)
        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let writes = [vk::WriteDescriptorSet::default()
        .dst_set(set)
        .dst_binding(0)
        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
        .image_info(&image_information)];
    unsafe {
        device.update_descriptor_sets(&writes, &[]);
    }
}

pub(super) fn write_path_coverage_set1(
    device: &ash::Device,
    set: vk::DescriptorSet,
    coverage_view: vk::ImageView,
    pictures_view: vk::ImageView,
) {
    let coverage_information = [vk::DescriptorImageInfo::default()
        .image_view(coverage_view)
        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let pictures_information = [vk::DescriptorImageInfo::default()
        .image_view(pictures_view)
        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
    let writes = [
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(3)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&coverage_information),
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(4)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&pictures_information),
    ];
    unsafe {
        device.update_descriptor_sets(&writes, &[]);
    }
}
