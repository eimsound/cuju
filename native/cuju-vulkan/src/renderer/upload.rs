//! Per-frame scene storage buffers and dynamic uniform uploads.

use std::mem::size_of;

use bytemuck::bytes_of;
use cuju_platform::PlatformError;

use super::VulkanRenderer;
use crate::context::{GrowableBuffer, VulkanContext};
use crate::pipelines::{BlurUniforms, CompositeUniforms, PrimitiveKind, Uniforms};

impl VulkanRenderer {
    fn align_uniform(&self, size: usize) -> u64 {
        let alignment = self.context.min_uniform_alignment;
        let size_bytes = size as u64;
        (size_bytes + alignment - 1) & !(alignment - 1)
    }

    pub(super) fn push_uniform<T: bytemuck::Pod>(&mut self, value: &T) -> u32 {
        let offset = self.uniform_used;
        let stride = self.align_uniform(size_of::<T>());
        assert!(
            offset <= u32::MAX as u64,
            "uniform buffer dynamic offset overflow: offset={offset}"
        );
        assert!(
            offset
                .checked_add(stride)
                .is_some_and(|end| end <= self.uniform_buffer.capacity),
            "uniform buffer capacity exceeded: offset={offset}, stride={stride}, capacity={}",
            self.uniform_buffer.capacity
        );
        self.uniform_buffer.write_at(offset, bytes_of(value));
        self.uniform_used += stride;
        offset as u32
    }

    pub(super) fn upload_scene_buffers_and_ensure_uniforms(&mut self) -> Result<(), PlatformError> {
        let mut grew = false;
        let result = self.upload_scene_buffers(&mut grew);
        // A later buffer may fail to grow after an earlier one was already replaced.
        if grew {
            self.update_all_set0_descriptors();
        }
        result
    }

    /// Sets `grew` as soon as a buffer bound by a Set 0 descriptor was reallocated.
    fn upload_scene_buffers(&mut self, grew: &mut bool) -> Result<(), PlatformError> {
        *grew |= upload_slice(
            &self.context,
            &mut self.clip_buffer,
            &self.prepared.clips,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::Quad as usize],
            &self.prepared.quads,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::MonoSprite as usize],
            &self.prepared.monochrome_sprites,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::Shadow as usize],
            &self.prepared.shadows,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::Underline as usize],
            &self.prepared.underlines,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::PolySprite as usize],
            &self.prepared.polychrome_sprites,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::Layer as usize],
            &self.prepared.layers,
        )?;
        *grew |= upload_slice(
            &self.context,
            &mut self.kind_buffers[PrimitiveKind::Path as usize],
            &self.prepared.gpu_path_fills,
        )?;

        if !self.prepared.path_vertices_xy.is_empty() && !self.can_reuse_path_coverage() {
            let bytes = bytemuck::cast_slice(&self.prepared.path_vertices_xy);
            self.path_vertex_buffer
                .ensure_capacity(&self.context, bytes.len() as u64)?;
            self.path_vertex_buffer.write_at(0, bytes);
        }

        // Pre-calculate upper bound on uniform slots so uniform_buffer NEVER reallocates mid-frame.
        let uniform_slot = self.align_uniform(size_of::<Uniforms>());
        let composite_slot = self.align_uniform(size_of::<CompositeUniforms>());
        let blur_slot = self.align_uniform(size_of::<BlurUniforms>());

        let dirty_mipmap_passes: u64 = self
            .textures
            .iter()
            .filter_map(|entry| entry.as_ref())
            .filter(|texture| texture.mipmaps_dirty)
            .map(|texture| texture.image.mipmap_levels.saturating_sub(1) as u64)
            .sum();

        let layer_count = self.prepared.layer_plans.len() as u64;
        let composite_count = self.prepared.layers.len() as u64;
        let damage_count = self.scratch_damage.len().max(1) as u64;
        let needed_uniform_bytes = (layer_count + 2) * uniform_slot
            + composite_count * damage_count * composite_slot
            + (composite_count * damage_count * 4 + dirty_mipmap_passes + 16) * blur_slot;

        *grew |= self
            .uniform_buffer
            .ensure_capacity(&self.context, needed_uniform_bytes)?;

        Ok(())
    }
}

fn upload_slice<T: bytemuck::Pod>(
    context: &VulkanContext,
    buffer: &mut GrowableBuffer,
    items: &[T],
) -> Result<bool, PlatformError> {
    if items.is_empty() {
        return Ok(false);
    }
    let bytes = bytemuck::cast_slice(items);
    let grew = buffer.ensure_capacity(context, bytes.len() as u64)?;
    buffer.write_at(0, bytes);
    Ok(grew)
}
