//! Vulkan shader module, descriptor set layouts, render passes, and graphics pipelines.

mod layouts;
mod path;
mod target;
mod uniforms;

use ash::vk;
use cuju_platform::PlatformError;

use target::{build_target_pipelines, create_color_render_pass, create_fullscreen_pipeline};

use crate::CUJU_SHADER_SPV;
use crate::context::VulkanContext;

pub(crate) use target::{PrimitiveKind, TargetPipelines};
pub use uniforms::MAX_BLUR_TAPS;
pub(crate) use uniforms::{BlurUniforms, CompositeUniforms, Uniforms};

/// Shared descriptor set layouts, pipeline layouts, shader module, and compiled pipelines.
///
/// The default value holds only null handles, so a partially built library can be destroyed.
#[derive(Default)]
pub(crate) struct PipelineLibrary {
    pub shader_module: vk::ShaderModule,
    pub linear_sampler: vk::Sampler,

    // Set 0 layouts
    pub kind_set0_layouts: [vk::DescriptorSetLayout; PrimitiveKind::COUNT],
    pub blur_set0_layout: vk::DescriptorSetLayout,
    pub path_pass_set0_layout: vk::DescriptorSetLayout,

    // Set 1 & Set 2 layouts
    pub texture_set1_layout: vk::DescriptorSetLayout,
    pub path_coverage_set1_layout: vk::DescriptorSetLayout,
    pub backdrop_set2_layout: vk::DescriptorSetLayout,

    // Pipeline layouts
    pub kind_pipeline_layouts: [vk::PipelineLayout; PrimitiveKind::COUNT],
    pub blur_pipeline_layout: vk::PipelineLayout,
    pub path_pass_pipeline_layout: vk::PipelineLayout,

    // Target-format pipeline sets
    pub rgba8_pipelines: TargetPipelines,
    pub swapchain_pipelines: Option<TargetPipelines>,

    // R8_UNORM mipmap downsample pass & pipeline
    pub r8_render_pass_clear: vk::RenderPass,
    pub r8_downsample_pipeline: vk::Pipeline,

    // 4x MSAA path coverage pass & pipelines
    pub path_coverage_render_pass: vk::RenderPass,
    pub path_non_zero_pipeline: vk::Pipeline,
    pub path_even_odd_pipeline: vk::Pipeline,
    pub path_cover_pipeline: vk::Pipeline,
}

impl PipelineLibrary {
    /// Fills a default library. Each object is stored as soon as it exists, so after an error
    /// [`Self::destroy`] releases exactly what was created.
    pub fn build(
        &mut self,
        context: &VulkanContext,
        swapchain_format: Option<vk::Format>,
    ) -> Result<(), PlatformError> {
        self.shader_module = create_shader_module(&context.device)?;
        self.linear_sampler = create_linear_sampler(&context.device)?;

        self.create_set_layouts(&context.device)?;
        self.create_pipeline_layouts(&context.device)?;

        // Build target pipelines for RGBA8_UNORM (offscreen / layers / blurs)
        self.rgba8_pipelines = build_target_pipelines(
            &context.device,
            self.shader_module,
            vk::Format::R8G8B8A8_UNORM,
            &self.kind_pipeline_layouts,
            self.blur_pipeline_layout,
        )?;

        // Build target pipelines for swapchain format if distinct from RGBA8_UNORM
        if let Some(format) = swapchain_format {
            self.ensure_swapchain_format(&context.device, format)?;
        }

        // R8_UNORM mipmap downsample pass + pipeline
        self.r8_render_pass_clear = create_color_render_pass(
            &context.device,
            vk::Format::R8_UNORM,
            vk::AttachmentLoadOp::CLEAR,
        )?;
        self.r8_downsample_pipeline = create_fullscreen_pipeline(
            &context.device,
            self.shader_module,
            self.r8_render_pass_clear,
            self.blur_pipeline_layout,
            c"downsample_fragment",
        )?;

        self.create_path_pipelines(context)
    }

    pub fn ensure_swapchain_format(
        &mut self,
        device: &ash::Device,
        format: vk::Format,
    ) -> Result<(), PlatformError> {
        if format == vk::Format::R8G8B8A8_UNORM {
            return Ok(());
        }
        if self
            .swapchain_pipelines
            .as_ref()
            .is_some_and(|pipelines| pipelines.format == format)
        {
            return Ok(());
        }
        if let Some(mut old) = self.swapchain_pipelines.take() {
            unsafe { old.destroy(device) };
        }
        let built = build_target_pipelines(
            device,
            self.shader_module,
            format,
            &self.kind_pipeline_layouts,
            self.blur_pipeline_layout,
        )?;
        self.swapchain_pipelines = Some(built);
        Ok(())
    }

    pub fn pipelines_for_format(&self, format: vk::Format) -> &TargetPipelines {
        if format == vk::Format::R8G8B8A8_UNORM {
            &self.rgba8_pipelines
        } else if let Some(ref swapchain_pipelines) = self.swapchain_pipelines {
            debug_assert!(swapchain_pipelines.format == format);
            swapchain_pipelines
        } else {
            &self.rgba8_pipelines
        }
    }

    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            device.destroy_pipeline(self.path_cover_pipeline, None);
            device.destroy_pipeline(self.path_even_odd_pipeline, None);
            device.destroy_pipeline(self.path_non_zero_pipeline, None);
            device.destroy_render_pass(self.path_coverage_render_pass, None);

            device.destroy_pipeline(self.r8_downsample_pipeline, None);
            device.destroy_render_pass(self.r8_render_pass_clear, None);

            if let Some(mut swapchain_pipelines) = self.swapchain_pipelines.take() {
                swapchain_pipelines.destroy(device);
            }
            self.rgba8_pipelines.destroy(device);

            device.destroy_pipeline_layout(self.path_pass_pipeline_layout, None);
            device.destroy_pipeline_layout(self.blur_pipeline_layout, None);
            for pipeline_layout in self.kind_pipeline_layouts {
                device.destroy_pipeline_layout(pipeline_layout, None);
            }

            device.destroy_descriptor_set_layout(self.backdrop_set2_layout, None);
            device.destroy_descriptor_set_layout(self.path_coverage_set1_layout, None);
            device.destroy_descriptor_set_layout(self.texture_set1_layout, None);
            device.destroy_descriptor_set_layout(self.path_pass_set0_layout, None);
            device.destroy_descriptor_set_layout(self.blur_set0_layout, None);
            for descriptor_set_layout in self.kind_set0_layouts {
                device.destroy_descriptor_set_layout(descriptor_set_layout, None);
            }

            device.destroy_sampler(self.linear_sampler, None);
            device.destroy_shader_module(self.shader_module, None);
        }
    }
}

fn create_shader_module(device: &ash::Device) -> Result<vk::ShaderModule, PlatformError> {
    if !CUJU_SHADER_SPV.len().is_multiple_of(4) || CUJU_SHADER_SPV.is_empty() {
        return Err(PlatformError::InitializationFailed(String::from(
            "embedded SPIR-V bytecode is empty or misaligned",
        )));
    }
    let words: Vec<u32> = CUJU_SHADER_SPV
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&chunk| u32::from_le_bytes(chunk))
        .collect();
    let create_information = vk::ShaderModuleCreateInfo::default().code(&words);
    unsafe { device.create_shader_module(&create_information, None) }.map_err(|error| {
        PlatformError::InitializationFailed(format!("vkCreateShaderModule failed: {error}"))
    })
}

fn create_linear_sampler(device: &ash::Device) -> Result<vk::Sampler, PlatformError> {
    let create_information = vk::SamplerCreateInfo::default()
        .mag_filter(vk::Filter::LINEAR)
        .min_filter(vk::Filter::LINEAR)
        .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .min_lod(0.0)
        .max_lod(32.0);
    unsafe { device.create_sampler(&create_information, None) }.map_err(|error| {
        PlatformError::InitializationFailed(format!("vkCreateSampler failed: {error}"))
    })
}
