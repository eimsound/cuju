//! Primitive kinds and the per-color-format render pass and pipeline set drawing them.

use ash::vk;
use cuju_platform::PlatformError;

/// Primitive kinds matching descriptor set 0 bindings in `storage.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub(crate) enum PrimitiveKind {
    Quad = 0,
    MonoSprite = 1,
    Shadow = 2,
    Underline = 3,
    PolySprite = 4,
    Layer = 5,
    Path = 6,
}

impl PrimitiveKind {
    pub const COUNT: usize = 7;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Quad,
        Self::MonoSprite,
        Self::Shadow,
        Self::Underline,
        Self::PolySprite,
        Self::Layer,
        Self::Path,
    ];

    /// Storage buffer binding number in descriptor set 0 (`storage.wgsl`).
    pub const fn storage_binding(self) -> u32 {
        match self {
            Self::Quad => 1,
            Self::MonoSprite => 2,
            Self::Shadow => 4,
            Self::Underline => 5,
            Self::PolySprite => 6,
            Self::Layer => 7,
            Self::Path => 10,
        }
    }
}

/// Pipelines and render passes compiled for a specific single-sampled color target format.
#[derive(Default)]
pub(crate) struct TargetPipelines {
    pub format: vk::Format,
    pub render_pass_clear: vk::RenderPass,
    pub render_pass_load: vk::RenderPass,
    pub render_pass_dont_care: vk::RenderPass,
    pub quad: vk::Pipeline,
    pub quad_opaque: vk::Pipeline,
    pub quad_simple: vk::Pipeline,
    pub quad_interior_opaque: vk::Pipeline,
    pub quad_interior_simple: vk::Pipeline,
    pub quad_frame: vk::Pipeline,
    pub monochrome_sprite: vk::Pipeline,
    pub shadow: vk::Pipeline,
    pub underline: vk::Pipeline,
    pub polychrome_sprite: vk::Pipeline,
    pub composite: vk::Pipeline,
    pub path: vk::Pipeline,
    pub blur: vk::Pipeline,
    pub downsample: vk::Pipeline,
    pub fill: vk::Pipeline,
}

impl TargetPipelines {
    pub fn pipeline_for_kind(&self, kind: PrimitiveKind) -> vk::Pipeline {
        match kind {
            PrimitiveKind::Quad => self.quad,
            PrimitiveKind::MonoSprite => self.monochrome_sprite,
            PrimitiveKind::Shadow => self.shadow,
            PrimitiveKind::Underline => self.underline,
            PrimitiveKind::PolySprite => self.polychrome_sprite,
            PrimitiveKind::Layer => self.composite,
            PrimitiveKind::Path => self.path,
        }
    }

    /// Stores each render pass and pipeline as soon as it exists.
    fn create_all(
        &mut self,
        device: &ash::Device,
        shader_module: vk::ShaderModule,
        kind_layouts: &[vk::PipelineLayout; PrimitiveKind::COUNT],
        blur_layout: vk::PipelineLayout,
    ) -> Result<(), PlatformError> {
        let render_pass_clear =
            create_color_render_pass(device, self.format, vk::AttachmentLoadOp::CLEAR)?;
        self.render_pass_clear = render_pass_clear;
        self.render_pass_load =
            create_color_render_pass(device, self.format, vk::AttachmentLoadOp::LOAD)?;
        self.render_pass_dont_care =
            create_color_render_pass(device, self.format, vk::AttachmentLoadOp::DONT_CARE)?;

        let primitive = |kind: PrimitiveKind, vertex_entry, fragment_entry| {
            create_primitive_pipeline(
                device,
                shader_module,
                render_pass_clear,
                kind_layouts[kind as usize],
                vertex_entry,
                fragment_entry,
                true,
            )
        };
        let primitive_opaque = |kind: PrimitiveKind, vertex_entry, fragment_entry| {
            create_primitive_pipeline(
                device,
                shader_module,
                render_pass_clear,
                kind_layouts[kind as usize],
                vertex_entry,
                fragment_entry,
                false,
            )
        };
        self.quad = primitive(PrimitiveKind::Quad, c"quad_vertex", c"quad_fragment")?;
        self.quad_opaque = primitive_opaque(
            PrimitiveKind::Quad,
            c"simple_quad_vertex",
            c"simple_quad_fragment",
        )?;
        self.quad_simple = primitive(
            PrimitiveKind::Quad,
            c"simple_quad_vertex",
            c"simple_quad_fragment",
        )?;
        self.quad_interior_opaque = primitive_opaque(
            PrimitiveKind::Quad,
            c"quad_interior_vertex",
            c"simple_quad_fragment",
        )?;
        self.quad_interior_simple = primitive(
            PrimitiveKind::Quad,
            c"quad_interior_vertex",
            c"simple_quad_fragment",
        )?;
        self.quad_frame = primitive(PrimitiveKind::Quad, c"quad_frame_vertex", c"quad_fragment")?;
        self.monochrome_sprite = primitive(
            PrimitiveKind::MonoSprite,
            c"mono_sprite_vertex",
            c"mono_sprite_fragment",
        )?;
        self.shadow = primitive(PrimitiveKind::Shadow, c"shadow_vertex", c"shadow_fragment")?;
        self.underline = primitive(
            PrimitiveKind::Underline,
            c"underline_vertex",
            c"underline_fragment",
        )?;
        self.polychrome_sprite = primitive(
            PrimitiveKind::PolySprite,
            c"poly_sprite_vertex",
            c"poly_sprite_fragment",
        )?;
        self.composite = primitive(PrimitiveKind::Layer, c"composite_vertex", c"composite_fragment")?;
        self.path = primitive(PrimitiveKind::Path, c"path_vertex", c"path_fragment")?;

        let fullscreen = |fragment_entry| {
            create_fullscreen_pipeline(
                device,
                shader_module,
                render_pass_clear,
                blur_layout,
                fragment_entry,
            )
        };
        self.blur = fullscreen(c"blur_fragment")?;
        self.downsample = fullscreen(c"downsample_fragment")?;
        self.fill = fullscreen(c"fill_fragment")?;

        Ok(())
    }

    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            for pipeline in [
                self.quad,
                self.quad_opaque,
                self.quad_simple,
                self.quad_interior_opaque,
                self.quad_interior_simple,
                self.quad_frame,
                self.monochrome_sprite,
                self.shadow,
                self.underline,
                self.polychrome_sprite,
                self.composite,
                self.path,
                self.blur,
                self.downsample,
                self.fill,
            ] {
                if pipeline != vk::Pipeline::null() {
                    device.destroy_pipeline(pipeline, None);
                }
            }
            if self.render_pass_clear != vk::RenderPass::null() {
                device.destroy_render_pass(self.render_pass_clear, None);
            }
            if self.render_pass_load != vk::RenderPass::null() {
                device.destroy_render_pass(self.render_pass_load, None);
            }
            if self.render_pass_dont_care != vk::RenderPass::null() {
                device.destroy_render_pass(self.render_pass_dont_care, None);
            }
        }
    }
}

pub(super) fn create_color_render_pass(
    device: &ash::Device,
    format: vk::Format,
    load_operation: vk::AttachmentLoadOp,
) -> Result<vk::RenderPass, PlatformError> {
    let initial_layout = match load_operation {
        vk::AttachmentLoadOp::LOAD => vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        _ => vk::ImageLayout::UNDEFINED,
    };
    let attachment = vk::AttachmentDescription::default()
        .format(format)
        .samples(vk::SampleCountFlags::TYPE_1)
        .load_op(load_operation)
        .store_op(vk::AttachmentStoreOp::STORE)
        .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
        .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
        .initial_layout(initial_layout)
        .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);

    let color_reference = vk::AttachmentReference::default()
        .attachment(0)
        .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
    let color_references = [color_reference];
    let subpass = vk::SubpassDescription::default()
        .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
        .color_attachments(&color_references);

    let dependency = vk::SubpassDependency::default()
        .src_subpass(vk::SUBPASS_EXTERNAL)
        .dst_subpass(0)
        .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
        .dst_access_mask(
            vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
        );

    let attachments = [attachment];
    let subpasses = [subpass];
    let dependencies = [dependency];
    let create_information = vk::RenderPassCreateInfo::default()
        .attachments(&attachments)
        .subpasses(&subpasses)
        .dependencies(&dependencies);
    unsafe { device.create_render_pass(&create_information, None) }.map_err(|error| {
        PlatformError::InitializationFailed(format!("vkCreateRenderPass failed: {error}"))
    })
}

/// Creates the pipeline set of `format`; a partially created set is destroyed on failure.
pub(super) fn build_target_pipelines(
    device: &ash::Device,
    shader_module: vk::ShaderModule,
    format: vk::Format,
    kind_layouts: &[vk::PipelineLayout; PrimitiveKind::COUNT],
    blur_layout: vk::PipelineLayout,
) -> Result<TargetPipelines, PlatformError> {
    let mut built = TargetPipelines {
        format,
        ..TargetPipelines::default()
    };
    if let Err(error) = built.create_all(device, shader_module, kind_layouts, blur_layout) {
        unsafe { built.destroy(device) };
        return Err(error);
    }
    Ok(built)
}

fn create_primitive_pipeline(
    device: &ash::Device,
    shader_module: vk::ShaderModule,
    render_pass: vk::RenderPass,
    layout: vk::PipelineLayout,
    vertex_entry: &'static core::ffi::CStr,
    fragment_entry: &'static core::ffi::CStr,
    blend_enable: bool,
) -> Result<vk::Pipeline, PlatformError> {
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(shader_module)
            .name(vertex_entry),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(shader_module)
            .name(fragment_entry),
    ];

    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let rasterizer = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::CLOCKWISE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);

    // Premultiplied source-over blending in gamma space: (ONE, ONE_MINUS_SRC_ALPHA),
    // or disabled for opaque fast-path fills.
    let blend_attachment = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(blend_enable)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA);
    let blend_attachments = [blend_attachment];
    let color_blend =
        vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);

    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic_state =
        vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);

    let create_information = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport_state)
        .rasterization_state(&rasterizer)
        .multisample_state(&multisample)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic_state)
        .layout(layout)
        .render_pass(render_pass)
        .subpass(0);

    let pipelines = unsafe {
        device.create_graphics_pipelines(vk::PipelineCache::null(), &[create_information], None)
    }
    .map_err(|(_, error)| {
        PlatformError::InitializationFailed(format!(
            "vkCreateGraphicsPipelines ({vertex_entry:?}/{fragment_entry:?}) failed: {error}"
        ))
    })?;
    Ok(pipelines[0])
}

pub(super) fn create_fullscreen_pipeline(
    device: &ash::Device,
    shader_module: vk::ShaderModule,
    render_pass: vk::RenderPass,
    layout: vk::PipelineLayout,
    fragment_entry: &'static core::ffi::CStr,
) -> Result<vk::Pipeline, PlatformError> {
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(shader_module)
            .name(c"fullscreen_vertex"),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(shader_module)
            .name(fragment_entry),
    ];

    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
    let viewport_state = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let rasterizer = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .front_face(vk::FrontFace::CLOCKWISE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);

    let blend_attachment = vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(false)
        .color_write_mask(vk::ColorComponentFlags::RGBA);
    let blend_attachments = [blend_attachment];
    let color_blend =
        vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);

    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic_state =
        vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);

    let create_information = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&input_assembly)
        .viewport_state(&viewport_state)
        .rasterization_state(&rasterizer)
        .multisample_state(&multisample)
        .color_blend_state(&color_blend)
        .dynamic_state(&dynamic_state)
        .layout(layout)
        .render_pass(render_pass)
        .subpass(0);

    let pipelines = unsafe {
        device.create_graphics_pipelines(vk::PipelineCache::null(), &[create_information], None)
    }
    .map_err(|(_, error)| {
        PlatformError::InitializationFailed(format!(
            "vkCreateGraphicsPipelines (fullscreen/{fragment_entry:?}) failed: {error}"
        ))
    })?;
    Ok(pipelines[0])
}
