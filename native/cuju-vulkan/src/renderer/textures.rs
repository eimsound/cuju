//! Sampled texture lifecycle: creation with mip level targets, region uploads, and destruction.

use ash::vk;
use cuju_platform::{PlatformError, SurfaceSize, TextureFormat, TextureId};

use super::VulkanRenderer;
use super::descriptors::{alloc_set, write_texture_set1};
use crate::context::AllocatedImage;

pub(super) struct TextureEntry {
    pub(super) image: AllocatedImage,
    pub(super) view: vk::ImageView,
    pub(super) set1: vk::DescriptorSet,
    format: TextureFormat,
    pub(super) vulkan_format: vk::Format,
    pub(super) level_views: Vec<vk::ImageView>,
    pub(super) level_framebuffers: Vec<vk::Framebuffer>,
    pub(super) level_sets1: Vec<vk::DescriptorSet>,
    pub(super) mipmaps_dirty: bool,
}

/// Texel rectangle of mip level 0 replaced by an upload.
#[derive(Clone, Copy)]
pub(super) struct TextureRegion {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl VulkanRenderer {
    pub(super) fn create_sampled_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        if size.width == 0
            || size.height == 0
            || size.width > self.context.max_texture_size
            || size.height > self.context.max_texture_size
        {
            return Err(PlatformError::InvalidArgument(format!(
                "texture size {}x{} out of range 1..={}",
                size.width, size.height, self.context.max_texture_size
            )));
        }

        let vulkan_format = match format {
            TextureFormat::Alpha8 => vk::Format::R8_UNORM,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => vk::Format::R8G8B8A8_UNORM,
        };
        let mipmap_levels = if mipmapped {
            size.width.max(size.height).ilog2() + 1
        } else {
            1
        };
        let mut usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
        if mipmap_levels > 1 {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT;
        }

        let image = self.context.create_image(
            size.width,
            size.height,
            mipmap_levels,
            1,
            vk::SampleCountFlags::TYPE_1,
            vulkan_format,
            usage,
        )?;
        let mut entry = TextureEntry {
            image,
            view: vk::ImageView::null(),
            set1: vk::DescriptorSet::null(),
            format,
            vulkan_format,
            level_views: Vec::new(),
            level_framebuffers: Vec::new(),
            level_sets1: Vec::new(),
            mipmaps_dirty: false,
        };
        if let Err(error) = self.build_texture(&mut entry) {
            // The layout transition may already have been submitted.
            if self.wait_submitted_frame().is_ok() {
                unsafe { self.destroy_texture_entry(entry) };
            } else {
                self.abandoned_textures.push(entry);
            }
            return Err(error);
        }
        Ok(self.register_texture(entry))
    }

    /// Stores each object as soon as it exists so the caller can destroy a partial texture.
    fn build_texture(&mut self, entry: &mut TextureEntry) -> Result<(), PlatformError> {
        let mipmap_levels = entry.image.mipmap_levels;
        entry.view = self.context.create_image_view(
            entry.image.image,
            vk::ImageViewType::TYPE_2D,
            entry.vulkan_format,
            vk::ImageAspectFlags::COLOR,
            0,
            mipmap_levels,
            0,
            1,
        )?;
        entry.set1 = alloc_set(
            &self.context.device,
            self.descriptor_pool,
            self.pipelines.texture_set1_layout,
        )?;
        write_texture_set1(
            &self.context.device,
            entry.set1,
            entry.view,
            self.pipelines.linear_sampler,
        );
        if mipmap_levels > 1 {
            self.create_mip_level_targets(entry)?;
        }
        self.make_texture_sampleable(entry.image.image, mipmap_levels)
    }

    /// Per-level views, framebuffers, and sets used to generate mips.
    fn create_mip_level_targets(&self, entry: &mut TextureEntry) -> Result<(), PlatformError> {
        let render_pass = if entry.vulkan_format == vk::Format::R8_UNORM {
            self.pipelines.r8_render_pass_clear
        } else {
            self.pipelines.rgba8_pipelines.render_pass_clear
        };
        for level in 0..entry.image.mipmap_levels {
            let level_width = (entry.image.width >> level).max(1);
            let level_height = (entry.image.height >> level).max(1);
            let level_view = self.context.create_image_view(
                entry.image.image,
                vk::ImageViewType::TYPE_2D,
                entry.vulkan_format,
                vk::ImageAspectFlags::COLOR,
                level,
                1,
                0,
                1,
            )?;
            entry.level_views.push(level_view);
            let attachments = [level_view];
            let framebuffer_create_information = vk::FramebufferCreateInfo::default()
                .render_pass(render_pass)
                .attachments(&attachments)
                .width(level_width)
                .height(level_height)
                .layers(1);
            let framebuffer = unsafe {
                self.context
                    .device
                    .create_framebuffer(&framebuffer_create_information, None)
            }
            .map_err(|error| {
                PlatformError::Backend(format!("vkCreateFramebuffer (mip) failed: {error}"))
            })?;
            entry.level_framebuffers.push(framebuffer);
            let level_set1 = alloc_set(
                &self.context.device,
                self.descriptor_pool,
                self.pipelines.texture_set1_layout,
            )?;
            entry.level_sets1.push(level_set1);
            write_texture_set1(
                &self.context.device,
                level_set1,
                level_view,
                self.pipelines.linear_sampler,
            );
        }
        Ok(())
    }

    /// Transitions all mip levels to SHADER_READ_ONLY_OPTIMAL so sampling before update is valid.
    fn make_texture_sampleable(
        &mut self,
        image: vk::Image,
        mipmap_levels: u32,
    ) -> Result<(), PlatformError> {
        self.wait_and_reset_frame()?;
        self.begin_cmd()?;
        self.context.transition_image(
            self.command_buffer,
            image,
            vk::ImageAspectFlags::COLOR,
            0,
            mipmap_levels,
            0,
            1,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
        self.end_and_submit_wait()
    }

    /// Stores `entry` in the most recently freed slot, or in a new one.
    fn register_texture(&mut self, entry: TextureEntry) -> TextureId {
        let id = if let Some(reused) = self.free_texture_ids.pop() {
            self.textures[reused as usize] = Some(entry);
            reused
        } else {
            let next = self.textures.len() as u32;
            self.textures.push(Some(entry));
            next
        };
        TextureId(id)
    }

    pub(super) fn upload_texture_region(
        &mut self,
        texture: TextureId,
        region: TextureRegion,
        pixels: &[u8],
    ) -> Result<(), PlatformError> {
        let index = texture.0 as usize;
        let entry = self
            .textures
            .get(index)
            .and_then(|slot| slot.as_ref())
            .ok_or_else(|| {
                PlatformError::InvalidArgument(format!("invalid TextureId({})", texture.0))
            })?;
        let (image, format, mipmap_levels) = (
            entry.image.image,
            entry.format,
            entry.image.mipmap_levels,
        );
        if region.width == 0 || region.height == 0 {
            return Ok(());
        }
        let needed_bytes = validate_upload(entry, region, pixels)?;

        self.wait_and_reset_frame()?;
        self.staging_buffer
            .ensure_capacity(&self.context, needed_bytes as u64)?;
        self.stage_premultiplied(format, &pixels[..needed_bytes]);

        self.begin_cmd()?;
        self.record_texture_upload(image, region);
        // Set even if waiting fails, as level 0 changes once the upload was submitted.
        if mipmap_levels > 1
            && let Some(Some(entry)) = self.textures.get_mut(index)
        {
            entry.mipmaps_dirty = true;
        }
        self.end_and_submit_wait()
    }

    /// Writes `pixels` to the staging buffer, premultiplying straight-alpha RGBA8.
    fn stage_premultiplied(&mut self, format: TextureFormat, pixels: &[u8]) {
        if format == TextureFormat::Rgba8 {
            let destination = self.staging_buffer.write_slice_mut(0, pixels.len());
            for (source_pixel, destination_pixel) in pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(destination.as_chunks_mut::<4>().0.iter_mut())
            {
                let alpha = source_pixel[3] as u16;
                destination_pixel[0] = ((source_pixel[0] as u16 * alpha + 127) / 255) as u8;
                destination_pixel[1] = ((source_pixel[1] as u16 * alpha + 127) / 255) as u8;
                destination_pixel[2] = ((source_pixel[2] as u16 * alpha + 127) / 255) as u8;
                destination_pixel[3] = source_pixel[3];
            }
        } else {
            self.staging_buffer.write_at(0, pixels);
        }
    }

    fn record_texture_upload(&self, image: vk::Image, region: TextureRegion) {
        self.context.transition_image(
            self.command_buffer,
            image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        let copy = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_offset(vk::Offset3D {
                x: region.x as i32,
                y: region.y as i32,
                z: 0,
            })
            .image_extent(vk::Extent3D {
                width: region.width,
                height: region.height,
                depth: 1,
            });
        unsafe {
            self.context.device.cmd_copy_buffer_to_image(
                self.command_buffer,
                self.staging_buffer.buffer,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            );
        }
        self.context.transition_image(
            self.command_buffer,
            image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }

    pub(super) fn destroy_sampled_texture(
        &mut self,
        texture: TextureId,
    ) -> Result<(), PlatformError> {
        let index = texture.0 as usize;
        if index == 0 || index >= self.textures.len() || self.textures[index].is_none() {
            return Err(PlatformError::InvalidArgument(format!(
                "invalid or already destroyed TextureId({})",
                texture.0
            )));
        }

        // Wait for GPU to finish any frame that might sample this texture.
        self.wait_submitted_frame()?;

        if let Some(entry) = self.textures[index].take() {
            unsafe { self.destroy_texture_entry(entry) };
            self.free_texture_ids.push(texture.0);
        }
        Ok(())
    }

    /// Destroys the textures whose creation failed while the GPU could still be using them; it must have
    /// finished since.
    pub(super) fn destroy_abandoned_textures(&mut self) {
        for entry in std::mem::take(&mut self.abandoned_textures) {
            unsafe { self.destroy_texture_entry(entry) };
        }
    }

    /// Destroys a complete or partially built texture the GPU no longer uses.
    unsafe fn destroy_texture_entry(&self, mut entry: TextureEntry) {
        unsafe {
            if !entry.level_sets1.is_empty() {
                let _ = self
                    .context
                    .device
                    .free_descriptor_sets(self.descriptor_pool, &entry.level_sets1);
            }
            for framebuffer in entry.level_framebuffers.drain(..) {
                self.context.device.destroy_framebuffer(framebuffer, None);
            }
            for level_view in entry.level_views.drain(..) {
                self.context.device.destroy_image_view(level_view, None);
            }
            let _ = self
                .context
                .device
                .free_descriptor_sets(self.descriptor_pool, &[entry.set1]);
            self.context.device.destroy_image_view(entry.view, None);
            entry.image.destroy(&self.context.device);
        }
    }
}

/// Checks that `region` lies inside the texture and `pixels` covers it; returns its byte count.
fn validate_upload(
    entry: &TextureEntry,
    region: TextureRegion,
    pixels: &[u8],
) -> Result<usize, PlatformError> {
    let TextureRegion {
        x,
        y,
        width,
        height,
    } = region;
    let (texture_width, texture_height) = (entry.image.width, entry.image.height);
    let bytes_per_pixel = match entry.format {
        TextureFormat::Alpha8 => 1u32,
        TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4u32,
    };
    if x.checked_add(width).is_none_or(|end| end > texture_width)
        || y.checked_add(height)
            .is_none_or(|end| end > texture_height)
    {
        return Err(PlatformError::InvalidArgument(format!(
            "update rect ({x},{y},{width}x{height}) exceeds texture {texture_width}x{texture_height}"
        )));
    }
    let needed_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixel_count| pixel_count.checked_mul(bytes_per_pixel as usize))
        .ok_or_else(|| PlatformError::InvalidArgument(String::from("pixel byte count overflow")))?;
    if pixels.len() < needed_bytes {
        return Err(PlatformError::InvalidArgument(format!(
            "pixel slice too small: got {}, need {needed_bytes}",
            pixels.len()
        )));
    }
    Ok(needed_bytes)
}
