//! Multi-buffered damage-rectangle history ring buffer and partial redraw planner
//! (delegated to CleverLang `cuju.vulkan.clever`).

use cuju_platform::{DamageRect, LayerComposite, SurfaceSize};

use crate::batch::PxRect;
use crate::clever_ffi::{self, ffi};

/// Number of recent frames retained in the damage history ring buffer.
const HISTORY_LEN: usize = 16;

/// Maximum disjoint/merged scissor rectangles submitted per partial frame.
pub(crate) const MAX_DAMAGE_RECTS: usize = 16;

/// Decision returned by [`DamageHistory::plan_for_target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DamagePlan {
    /// Target must be cleared and redrawn in full (`LOAD_OP_CLEAR`).
    Full,
    /// Target holds a valid prior frame; redraw only the merged rectangles (`LOAD_OP_LOAD`).
    Partial,
}

/// Tracks per-frame damage rectangles so multi-buffered swapchain images (or persistent
/// offscreen targets) can compute the exact merged damage since their last rendered frame.
pub(crate) struct DamageHistory {
    header: ffi::DamageHistoryHeader,
    slots: [ffi::DamageSlotMeta; HISTORY_LEN],
    slot_rectangles: [Vec<ffi::FfiPxRect>; HISTORY_LEN],
    record_input_scratch: Vec<ffi::DamageRectFfi>,
    record_clamp_scratch: Vec<ffi::FfiPxRect>,
}

impl Default for DamageHistory {
    fn default() -> Self {
        Self {
            header: ffi::DamageHistoryHeader {
                currentFrameId: 0,
                lastWidth: 0,
                lastHeight: 0,
                hasLastClear: 0,
                lastClear0: 0,
                lastClear1: 0,
                lastClear2: 0,
                lastClear3: 0,
                padding: 0,
            },
            slots: [ffi::DamageSlotMeta {
                frameId: 0,
                fullRedraw: 0,
                rectangleCount: 0,
            }; HISTORY_LEN],
            slot_rectangles: std::array::from_fn(|_| Vec::new()),
            record_input_scratch: Vec::new(),
            record_clamp_scratch: Vec::new(),
        }
    }
}

impl DamageHistory {
    /// Clears all history (e.g. on swapchain recreate or explicit test reset).
    pub fn reset(&mut self) {
        clever_ffi::damage_reset(&mut self.header, &mut self.slots);
        for rectangles in &mut self.slot_rectangles {
            rectangles.clear();
        }
    }

    /// Records the incoming frame's damage list and returns its new monotonic `frame_id`.
    /// Empty `damage_rectangles`, viewport resize, or clear-color changes record a full redraw.
    pub fn record_frame(
        &mut self,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        damage_rectangles: &[DamageRect],
    ) -> u64 {
        self.record_input_scratch.clear();
        self.record_input_scratch
            .extend(damage_rectangles.iter().map(|rectangle| ffi::DamageRectFfi {
                xBits: rectangle.x as u32,
                yBits: rectangle.y as u32,
                width: rectangle.width,
                height: rectangle.height,
            }));
        self.record_clamp_scratch
            .resize(damage_rectangles.len(), clever_ffi::zero_ffi_rect());

        let record = clever_ffi::damage_record_frame(
            &mut self.header,
            &mut self.slots,
            size.width,
            size.height,
            clear_rgba,
            &self.record_input_scratch,
            &mut self.record_clamp_scratch,
        );

        let slot = (record.slot as usize) % HISTORY_LEN;
        let destination = &mut self.slot_rectangles[slot];
        destination.clear();
        if record.fullRedraw == 0 {
            destination.extend_from_slice(
                &self.record_clamp_scratch[..record.rectangleCount as usize],
            );
        }
        record.frameId
    }

    /// Computes whether a target currently displaying `target_frame_id` can perform a partial
    /// damage-rectangle redraw for `current_frame_id`, populating `output_rectangles` with disjoint
    /// merged scissor rectangles when returning [`DamagePlan::Partial`].
    pub fn plan_for_target(
        &self,
        target_frame_id: u64,
        size: SurfaceSize,
        layer0_composites: &[LayerComposite],
        output_rectangles: &mut Vec<PxRect>,
    ) -> DamagePlan {
        output_rectangles.clear();

        let mut slot_offsets = [0u32; HISTORY_LEN];
        let total_slot_rectangles: usize = self.slot_rectangles.iter().map(Vec::len).sum();
        let mut all_slot_rectangles = Vec::with_capacity(total_slot_rectangles);
        for (slot, rectangles) in self.slot_rectangles.iter().enumerate() {
            slot_offsets[slot] = all_slot_rectangles.len() as u32;
            all_slot_rectangles.extend_from_slice(rectangles);
        }

        let composites: Vec<ffi::BackdropBlurFfi> = layer0_composites
            .iter()
            .map(|composite| ffi::BackdropBlurFfi {
                layer: composite.layer,
                flags: composite.flags,
                sigmaBits: composite.backdrop_sigma.to_bits(),
                padding: 0,
                boundsXBits: composite.bounds[0].to_bits(),
                boundsYBits: composite.bounds[1].to_bits(),
                boundsWidthBits: composite.bounds[2].to_bits(),
                boundsHeightBits: composite.bounds[3].to_bits(),
            })
            .collect();

        let work_capacity = total_slot_rectangles.saturating_add(composites.len());
        let mut work_buffer = vec![clever_ffi::zero_ffi_rect(); work_capacity];
        let mut ffi_output = [clever_ffi::zero_ffi_rect(); MAX_DAMAGE_RECTS];

        let plan = clever_ffi::damage_plan_for_target(
            &self.header,
            &self.slots,
            target_frame_id,
            size.width,
            size.height,
            &slot_offsets,
            &all_slot_rectangles,
            &composites,
            &mut work_buffer,
            &mut ffi_output,
        );

        if plan.plan == 0 {
            DamagePlan::Full
        } else {
            output_rectangles.extend(
                ffi_output[..plan.rectangleCount as usize]
                    .iter()
                    .copied()
                    .map(PxRect::from_ffi),
            );
            DamagePlan::Partial
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_buffered_damage_merges_across_frames_and_respects_threshold() {
        let size = SurfaceSize {
            width: 200,
            height: 200,
        };
        let clear = [0.1, 0.1, 0.1, 1.0];
        let mut history = DamageHistory::default();
        let mut output = Vec::new();

        // Frame 1: full redraw (empty damage)
        let first_frame = history.record_frame(size, clear, &[]);
        assert_eq!(
            history.plan_for_target(0, size, &[], &mut output),
            DamagePlan::Full
        );

        // Frame 2: small damage at top-left
        let second_frame = history.record_frame(
            size,
            clear,
            &[DamageRect {
                x: 10,
                y: 10,
                width: 20,
                height: 20,
            }],
        );
        assert_eq!(
            history.plan_for_target(first_frame, size, &[], &mut output),
            DamagePlan::Partial
        );
        assert_eq!(output, vec![PxRect::new(10, 10, 20, 20)]);

        // Frame 3: another small damage at bottom-right; image holding first_frame must merge 2 + 3
        let _third_frame = history.record_frame(
            size,
            clear,
            &[DamageRect {
                x: 100,
                y: 100,
                width: 20,
                height: 20,
            }],
        );
        assert_eq!(
            history.plan_for_target(first_frame, size, &[], &mut output),
            DamagePlan::Partial
        );
        assert_eq!(output.len(), 2);

        // Image holding second_frame only needs third frame's rectangle
        assert_eq!(
            history.plan_for_target(second_frame, size, &[], &mut output),
            DamagePlan::Partial
        );
        assert_eq!(output, vec![PxRect::new(100, 100, 20, 20)]);

        // Frame 4: > 85% damage falls back to Full
        let _fourth_frame = history.record_frame(
            size,
            clear,
            &[DamageRect {
                x: 0,
                y: 0,
                width: 190,
                height: 190,
            }],
        );
        assert_eq!(
            history.plan_for_target(second_frame, size, &[], &mut output),
            DamagePlan::Full
        );
    }

    #[test]
    fn extreme_damage_rect_and_px_rect_do_not_overflow() {
        let size = SurfaceSize {
            width: 100,
            height: 70,
        };
        let clear = [0.0, 0.0, 0.0, 1.0];
        let mut history = DamageHistory::default();
        let mut output = Vec::new();

        let first_frame = history.record_frame(size, clear, &[]);
        assert_eq!(
            history.plan_for_target(0, size, &[], &mut output),
            DamagePlan::Full
        );

        // width/height = u32::MAX must clamp to full viewport (not wrap to negative/empty!)
        let _second_frame = history.record_frame(
            size,
            clear,
            &[DamageRect {
                x: -10,
                y: -10,
                width: u32::MAX,
                height: u32::MAX,
            }],
        );
        // Full viewport damage is 100% > 85%, so plan_for_target must return Full (not empty Partial!)
        assert_eq!(
            history.plan_for_target(first_frame, size, &[], &mut output),
            DamagePlan::Full
        );

        // Completely off-viewport extreme rectangle must clamp to empty without overflow
        let third_frame = history.record_frame(
            size,
            clear,
            &[DamageRect {
                x: i32::MAX,
                y: i32::MAX,
                width: u32::MAX,
                height: u32::MAX,
            }],
        );
        let fourth_frame = history.record_frame(
            size,
            clear,
            &[DamageRect {
                x: i32::MIN,
                y: i32::MIN,
                width: 10,
                height: 10,
            }],
        );
        let _ = (third_frame, fourth_frame);

        // Direct PxRect overflow safety
        let huge = PxRect::new(i32::MAX - 5, i32::MAX - 5, 100, 100);
        assert!(huge.intersect(PxRect::from_surface(size)).is_empty());
        let inflated = PxRect::new(10, 10, 20, 20).inflate(i32::MAX);
        assert!(!inflated.is_empty());
        assert_eq!(
            inflated.intersect(PxRect::from_surface(size)),
            PxRect::new(0, 0, 100, 70)
        );
    }
}
