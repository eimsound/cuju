//! Safe, synchronized Rust wrappers around the CleverLang-compiled `cuju_vulkan_clever` unit.
//!
//! All calls are serialized under a crate-local [`Mutex`] because Clever's `--trap=return`
//! runtime state is per-linked-unit, and any non-zero trap status triggers `ffi::clv_reset()`.

use std::sync::Mutex;

#[allow(clippy::all, dead_code)]
pub(crate) mod ffi {
    include!(concat!(env!("OUT_DIR"), "/cuju_vulkan_clever.rs"));
}

static CLEVER_LOCK: Mutex<()> = Mutex::new(());

fn invoke_checked<T>(operation: &'static str, call: impl FnOnce() -> (u32, T)) -> T {
    let _guard = CLEVER_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (status, value) = call();
    if status != 0 {
        unsafe { ffi::clv_reset() };
        panic!("cuju-vulkan Clever FFI `{operation}` trapped with status {status}");
    }
    value
}

pub(crate) fn px_rect_cover(bounds: [f32; 4]) -> ffi::FfiPxRect {
    invoke_checked("vk_px_rect_cover", || {
        let mut output = zero_ffi_rect();
        let status = unsafe {
            ffi::vk_px_rect_cover(
                &raw mut output,
                bounds[0].to_bits(),
                bounds[1].to_bits(),
                bounds[2].to_bits(),
                bounds[3].to_bits(),
            )
        };
        (status, output)
    })
}

pub(crate) fn px_rect_intersect(first: ffi::FfiPxRect, second: ffi::FfiPxRect) -> ffi::FfiPxRect {
    invoke_checked("vk_px_rect_intersect", || {
        let mut output = zero_ffi_rect();
        let status =
            unsafe { ffi::vk_px_rect_intersect(&raw mut output, &raw const first, &raw const second) };
        (status, output)
    })
}

pub(crate) fn px_rect_inflate(rectangle: ffi::FfiPxRect, amount: i32) -> ffi::FfiPxRect {
    invoke_checked("vk_px_rect_inflate", || {
        let mut output = zero_ffi_rect();
        let status =
            unsafe { ffi::vk_px_rect_inflate(&raw mut output, &raw const rectangle, amount as u32) };
        (status, output)
    })
}

pub(crate) fn compute_blur_taps(sigma: f32, output_taps: &mut [ffi::BlurTapFfi]) -> u32 {
    invoke_checked("vk_compute_blur_taps", || {
        let mut count = 0u32;
        let status = unsafe {
            ffi::vk_compute_blur_taps(
                sigma.to_bits(),
                output_taps.as_mut_ptr(),
                output_taps.len() as u64,
                &raw mut count,
            )
        };
        (status, count)
    })
}

pub(crate) fn sort_prim_indices(
    keys: &[ffi::PrimSortKey],
    output_indices: &mut [u32],
    scratch: &mut [u32],
) -> bool {
    invoke_checked("vk_sort_prim_indices", || {
        let mut reordered = 0u32;
        let status = unsafe {
            ffi::vk_sort_prim_indices(
                keys.as_ptr(),
                keys.len() as u64,
                output_indices.as_mut_ptr(),
                output_indices.len() as u64,
                scratch.as_mut_ptr(),
                scratch.len() as u64,
                &raw mut reordered,
            )
        };
        (status, reordered != 0)
    })
}

pub(crate) fn plan_layer_rects(
    surface_width: u32,
    surface_height: u32,
    max_primitive_layer: u32,
    clips: &[ffi::ClipBoundsFfi],
    layers: &[ffi::LayerCompPlanInput],
    output_plans: &mut [ffi::LayerPlanFfi],
) -> u32 {
    invoke_checked("vk_plan_layer_rects", || {
        let mut layer_count = 0u32;
        let status = unsafe {
            ffi::vk_plan_layer_rects(
                surface_width,
                surface_height,
                max_primitive_layer,
                clips.as_ptr(),
                clips.len() as u64,
                layers.as_ptr(),
                layers.len() as u64,
                output_plans.as_mut_ptr(),
                output_plans.len() as u64,
                &raw mut layer_count,
            )
        };
        (status, layer_count)
    })
}

pub(crate) fn build_draw_batches(
    layer_count: u32,
    kind_counts: &[u32; 7],
    items: &[ffi::BatchItemKey],
    output_batches: &mut [ffi::DrawBatchFfi],
    output_plans: &mut [ffi::LayerPlanFfi],
) -> u32 {
    invoke_checked("vk_build_draw_batches", || {
        let mut batch_count = 0u32;
        let status = unsafe {
            ffi::vk_build_draw_batches(
                layer_count,
                kind_counts.as_ptr(),
                kind_counts.len() as u64,
                items.as_ptr(),
                items.len() as u64,
                output_batches.as_mut_ptr(),
                output_batches.len() as u64,
                output_plans.as_mut_ptr(),
                output_plans.len() as u64,
                &raw mut batch_count,
            )
        };
        (status, batch_count)
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pack_path_coverage(
    surface_width: u32,
    surface_height: u32,
    max_texture_size: u32,
    total_input_vertices: u32,
    clips: &[ffi::ClipTransformFfi],
    layer_plans: &[ffi::LayerPlanFfi],
    paths: &[ffi::PathPackInput],
    output_results: &mut [ffi::PathPackResult],
) -> ffi::PathAtlasSummary {
    invoke_checked("vk_pack_path_coverage", || {
        let mut summary = ffi::PathAtlasSummary {
            textureWidth: 0,
            textureHeight: 0,
            textureLayers: 0,
            totalOutputVertices: 0,
            drawCount: 0,
            padding: 0,
        };
        let status = unsafe {
            ffi::vk_pack_path_coverage(
                &raw mut summary,
                surface_width,
                surface_height,
                max_texture_size,
                total_input_vertices,
                clips.as_ptr(),
                clips.len() as u64,
                layer_plans.as_ptr(),
                layer_plans.len() as u64,
                paths.as_ptr(),
                paths.len() as u64,
                output_results.as_mut_ptr(),
                output_results.len() as u64,
            )
        };
        (status, summary)
    })
}

pub(crate) fn transform_path_vertices(
    paths: &[ffi::PathPackInput],
    results: &[ffi::PathPackResult],
    clips: &[ffi::ClipTransformFfi],
    input_vertices: &[ffi::PathVertexInFfi],
    output_vertices: &mut [ffi::PathVertexOutFfi],
) -> u32 {
    invoke_checked("vk_transform_path_vertices", || {
        let mut written = 0u32;
        let status = unsafe {
            ffi::vk_transform_path_vertices(
                paths.as_ptr(),
                paths.len() as u64,
                results.as_ptr(),
                results.len() as u64,
                clips.as_ptr(),
                clips.len() as u64,
                input_vertices.as_ptr(),
                input_vertices.len() as u64,
                output_vertices.as_mut_ptr(),
                output_vertices.len() as u64,
                &raw mut written,
            )
        };
        (status, written)
    })
}

pub(crate) fn damage_reset(
    header: &mut ffi::DamageHistoryHeader,
    slots: &mut [ffi::DamageSlotMeta],
) {
    invoke_checked("vk_damage_reset", || {
        let mut output = 0u32;
        let status = unsafe {
            ffi::vk_damage_reset(
                &raw mut *header,
                slots.as_mut_ptr(),
                slots.len() as u64,
                &raw mut output,
            )
        };
        (status, output)
    });
}

pub(crate) fn damage_record_frame(
    header: &mut ffi::DamageHistoryHeader,
    slots: &mut [ffi::DamageSlotMeta],
    width: u32,
    height: u32,
    clear_rgba: [f32; 4],
    damage_rectangles: &[ffi::DamageRectFfi],
    output_clamped: &mut [ffi::FfiPxRect],
) -> ffi::DamageRecordOut {
    invoke_checked("vk_damage_record_frame", || {
        let mut output = ffi::DamageRecordOut {
            frameId: 0,
            slot: 0,
            fullRedraw: 0,
            rectangleCount: 0,
            padding: 0,
        };
        let status = unsafe {
            ffi::vk_damage_record_frame(
                &raw mut output,
                &raw mut *header,
                slots.as_mut_ptr(),
                slots.len() as u64,
                width,
                height,
                clear_rgba[0].to_bits(),
                clear_rgba[1].to_bits(),
                clear_rgba[2].to_bits(),
                clear_rgba[3].to_bits(),
                damage_rectangles.as_ptr(),
                damage_rectangles.len() as u64,
                output_clamped.as_mut_ptr(),
                output_clamped.len() as u64,
            )
        };
        (status, output)
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn damage_plan_for_target(
    header: &ffi::DamageHistoryHeader,
    slots: &[ffi::DamageSlotMeta],
    target_frame_id: u64,
    width: u32,
    height: u32,
    slot_rectangle_offsets: &[u32],
    all_slot_rectangles: &[ffi::FfiPxRect],
    composites: &[ffi::BackdropBlurFfi],
    work_buffer: &mut [ffi::FfiPxRect],
    output_rectangles: &mut [ffi::FfiPxRect],
) -> ffi::DamagePlanOutput {
    invoke_checked("vk_damage_plan_for_target", || {
        let mut output = ffi::DamagePlanOutput {
            plan: 0,
            rectangleCount: 0,
        };
        let status = unsafe {
            ffi::vk_damage_plan_for_target(
                &raw mut output,
                &raw const *header,
                slots.as_ptr(),
                slots.len() as u64,
                target_frame_id,
                width,
                height,
                slot_rectangle_offsets.as_ptr(),
                slot_rectangle_offsets.len() as u64,
                all_slot_rectangles.as_ptr(),
                all_slot_rectangles.len() as u64,
                composites.as_ptr(),
                composites.len() as u64,
                work_buffer.as_mut_ptr(),
                work_buffer.len() as u64,
                output_rectangles.as_mut_ptr(),
                output_rectangles.len() as u64,
            )
        };
        (status, output)
    })
}

pub(crate) const fn zero_ffi_rect() -> ffi::FfiPxRect {
    ffi::FfiPxRect {
        xBits: 0,
        yBits: 0,
        widthBits: 0,
        heightBits: 0,
    }
}
