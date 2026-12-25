//! Per-frame ring buffer scene uploads and staged texture blit submission helpers for
//! [`crate::MetalRenderer`].

use core::ptr;

use bytemuck::{Pod, cast_slice};
use cuju_platform::{PlatformError, SurfaceSize};

use crate::abi::{Id, MTLOrigin, MTLSize};
use crate::objc::{
    ObjectPtr, msg_id, msg_metal_copy_buffer_to_texture, msg_metal_copy_texture_to_buffer,
    msg_void, msg_void_1, sel,
};
use crate::renderer::textures::{FrameSlot, PendingUpload, create_shared_buffer};
use crate::shaders::{
    FrameBufferLayout, MIN_FRAME_BUFFER_BYTES, PreparedScene, STAGING_ALIGNMENT, align_up,
    align_up_256,
};

pub(crate) fn flush_pending_uploads(
    command_buffer: Id,
    pending_uploads: &mut Vec<PendingUpload>,
    current_slot: &mut FrameSlot,
) {
    if pending_uploads.is_empty() {
        return;
    }
    unsafe {
        let blit = msg_id(command_buffer, sel(c"blitCommandEncoder"));
        if blit.is_null() {
            pending_uploads.clear();
            return;
        }
        let copy_selector = sel(
            c"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
        );
        for upload in pending_uploads.drain(..) {
            msg_metal_copy_buffer_to_texture(
                blit,
                copy_selector,
                upload.staging.as_ptr(),
                upload.staging_offset,
                upload.bytes_per_row,
                upload.bytes_per_row * (upload.height as usize),
                MTLSize {
                    width: upload.width as usize,
                    height: upload.height as usize,
                    depth: 1,
                },
                upload.texture.as_ptr(),
                0,
                0,
                MTLOrigin {
                    x: upload.x as usize,
                    y: upload.y as usize,
                    z: 0,
                },
            );
            if upload.mipmapped {
                msg_void_1(
                    blit,
                    sel(c"generateMipmapsForTexture:"),
                    upload.texture.as_ptr(),
                );
            }
        }
        msg_void(blit, sel(c"endEncoding"));
    }
    current_slot.staging_used = 0;
}

pub(crate) fn upload_prepared_buffers(
    device: Id,
    slot: &mut FrameSlot,
    prepared: &PreparedScene,
    layout: &FrameBufferLayout,
) -> Result<(Id, Option<Id>), PlatformError> {
    slot.wait_last_command_buffer();
    slot.staging_used = 0;

    let instance_buffer = slot.ensure_instance_buffer(device, layout.total_bytes)?;
    let base_pointer = unsafe { msg_id(instance_buffer, sel(c"contents")).cast::<u8>() };
    if base_pointer.is_null() {
        return Err(PlatformError::Backend(String::from(
            "instance MTLBuffer.contents returned null",
        )));
    }
    unsafe {
        ptr::write_bytes(base_pointer, 0, layout.total_bytes);
        copy_pod_slice(base_pointer, layout.quads_offset, &prepared.quads);
        copy_pod_slice(
            base_pointer,
            layout.mono_sprites_offset,
            &prepared.monochrome_sprites,
        );
        copy_pod_slice(base_pointer, layout.clips_offset, &prepared.clips);
        copy_pod_slice(base_pointer, layout.shadows_offset, &prepared.shadows);
        copy_pod_slice(base_pointer, layout.underlines_offset, &prepared.underlines);
        copy_pod_slice(
            base_pointer,
            layout.poly_sprites_offset,
            &prepared.polychrome_sprites,
        );
        copy_pod_slice(base_pointer, layout.composites_offset, &prepared.layers);
        copy_pod_slice(base_pointer, layout.paths_offset, &prepared.gpu_path_fills);
    }

    let path_vertex_buffer = if !prepared.path_vertices_xy.is_empty() {
        let source_bytes: &[u8] = cast_slice(&prepared.path_vertices_xy);
        let vertex_buffer =
            slot.ensure_path_vertex_buffer(device, align_up_256(source_bytes.len()))?;
        let destination = unsafe { msg_id(vertex_buffer, sel(c"contents")).cast::<u8>() };
        if destination.is_null() {
            return Err(PlatformError::Backend(String::from(
                "path vertex MTLBuffer.contents returned null",
            )));
        }
        unsafe {
            ptr::copy_nonoverlapping(source_bytes.as_ptr(), destination, source_bytes.len());
        }
        Some(vertex_buffer)
    } else {
        None
    };

    Ok((instance_buffer, path_vertex_buffer))
}

pub(crate) fn allocate_staging_region(
    device: Id,
    slot: &mut FrameSlot,
    bytes: usize,
) -> Result<(ObjectPtr, usize, *mut u8), PlatformError> {
    slot.wait_last_command_buffer();

    let aligned_start = align_up(slot.staging_used, STAGING_ALIGNMENT);
    let needed_end = aligned_start.checked_add(bytes).ok_or_else(|| {
        PlatformError::InvalidArgument(String::from("staging buffer size overflow"))
    })?;

    if slot.staging.is_none() || slot.staging_capacity < needed_end {
        // Allocate a brand-new larger buffer; earlier `PendingUpload` entries retain their own
        // `staging: ObjectPtr`, so replacing `slot.staging` never invalidates queued uploads.
        let capacity = FrameBufferLayout::ring_slot_capacity(
            slot.staging_capacity,
            bytes.max(MIN_FRAME_BUFFER_BYTES),
        );
        let new_buffer = create_shared_buffer(device, capacity, true)?;
        slot.staging = Some(new_buffer);
        slot.staging_capacity = capacity;
        slot.staging_used = 0;
    }

    let offset = align_up(slot.staging_used, STAGING_ALIGNMENT);
    let staging = slot
        .staging
        .as_ref()
        .expect("staging buffer initialized")
        .clone();
    let contents = unsafe { msg_id(staging.as_ptr(), sel(c"contents")).cast::<u8>() };
    if contents.is_null() {
        return Err(PlatformError::Backend(String::from(
            "staging MTLBuffer.contents returned null",
        )));
    }
    slot.staging_used = offset + bytes;
    let pointer = unsafe { contents.add(offset) };
    Ok((staging, offset, pointer))
}

/// Copies `target_texture` into `readback_buffer`, commits and waits for GPU completion, and
/// unpacks the 256B-aligned rows into tightly packed `output_rgba_premultiplied`.
pub(crate) fn commit_and_readback_pixels(
    command_buffer: Id,
    target_texture: Id,
    readback_buffer: Id,
    size: SurfaceSize,
    bytes_per_row: usize,
    readback_byte_length: usize,
    output_rgba_premultiplied: &mut [u8],
) -> Result<(), PlatformError> {
    unsafe {
        let blit = msg_id(command_buffer, sel(c"blitCommandEncoder"));
        if !blit.is_null() {
            msg_metal_copy_texture_to_buffer(
                blit,
                sel(
                    c"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
                ),
                target_texture,
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
                MTLSize {
                    width: size.width as usize,
                    height: size.height as usize,
                    depth: 1,
                },
                readback_buffer,
                0,
                bytes_per_row,
                readback_byte_length,
            );
            msg_void(blit, sel(c"endEncoding"));
        }
        msg_void(command_buffer, sel(c"commit"));
        msg_void(command_buffer, sel(c"waitUntilCompleted"));

        let source_pointer = msg_id(readback_buffer, sel(c"contents")).cast::<u8>();
        if source_pointer.is_null() {
            return Err(PlatformError::Backend(String::from(
                "readback MTLBuffer.contents returned null",
            )));
        }
        let row_bytes = (size.width as usize) * 4;
        for row_index in 0..(size.height as usize) {
            let source_row = core::slice::from_raw_parts(
                source_pointer.add(row_index * bytes_per_row),
                row_bytes,
            );
            let destination_offset = row_index * row_bytes;
            output_rgba_premultiplied[destination_offset..destination_offset + row_bytes]
                .copy_from_slice(source_row);
        }
    }
    Ok(())
}

unsafe fn copy_pod_slice<T: Pod>(base: *mut u8, offset: usize, slice: &[T]) {
    if slice.is_empty() {
        return;
    }
    let bytes = cast_slice::<T, u8>(slice);
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), base.add(offset), bytes.len());
    }
}
