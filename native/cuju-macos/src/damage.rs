//! `CAMetalLayer` reusable drawable frame-number tracker and partial damage-rect redraw planner.
//!
//! Metal's `CAMetalLayer` cycles through a small pool of reusable drawable textures (typically 2-3)
//! whose contents persist across presents. By recording which monotonic frame ID each drawable
//! texture pointer last rendered, [`DrawableDamageTracker`] computes the exact union of damage
//! rectangles since that drawable was last presented, enabling zero-copy in-place partial redraws
//! (`MTLLoadActionLoad` + per-rect scissor clear and draw) while falling back cleanly to a full
//! redraw on resize, clear-color change, unseen drawable, backdrop-blur expansion, or >85% area.

use cuju_platform::{DamageRect, LayerComposite, SurfaceSize};

use crate::abi::MTLScissorRect;

/// Number of recent frames retained in the damage history ring buffer.
pub const DAMAGE_HISTORY_LEN: usize = 16;

/// Maximum disjoint/merged scissor rectangles submitted per partial frame.
pub const MAX_DAMAGE_RECTS: usize = 16;

/// Partial redraw area threshold: damage exceeding 85% of the viewport falls back to full redraw.
pub const MAX_DAMAGE_PERCENT: u64 = 85;

/// Maximum number of reusable `CAMetalLayer` drawable textures remembered simultaneously.
const MAX_TRACKED_DRAWABLES: usize = 8;

/// Integer device-pixel rectangle with overflow-safe clipping and inflation helpers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PxRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_surface(size: SurfaceSize) -> Self {
        Self {
            x: 0,
            y: 0,
            width: if size.width > i32::MAX as u32 {
                i32::MAX
            } else {
                size.width as i32
            },
            height: if size.height > i32::MAX as u32 {
                i32::MAX
            } else {
                size.height as i32
            },
        }
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    /// Smallest integer pixel rectangle covering floating-point `[x, y, width, height]`.
    pub fn cover(bounds: [f32; 4]) -> Self {
        if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
            return Self::default();
        }
        let left = bounds[0].floor().clamp(-1e7, 1e7) as i32;
        let top = bounds[1].floor().clamp(-1e7, 1e7) as i32;
        let right = (bounds[0] + bounds[2]).ceil().clamp(-1e7, 1e7) as i32;
        let bottom = (bounds[1] + bounds[3]).ceil().clamp(-1e7, 1e7) as i32;
        if right <= left || bottom <= top {
            Self::default()
        } else {
            Self::new(left, top, right - left, bottom - top)
        }
    }

    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::default();
        }
        let left = (self.x as i64).max(other.x as i64);
        let top = (self.y as i64).max(other.y as i64);
        let right = (self.x as i64 + self.width as i64).min(other.x as i64 + other.width as i64);
        let bottom = (self.y as i64 + self.height as i64).min(other.y as i64 + other.height as i64);
        if right > left && bottom > top {
            Self::new(
                left.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                top.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                (right - left).min(i32::MAX as i64) as i32,
                (bottom - top).min(i32::MAX as i64) as i32,
            )
        } else {
            Self::default()
        }
    }

    pub fn inflate(self, amount: i32) -> Self {
        if self.is_empty() {
            return Self::default();
        }
        let amount_i64 = amount as i64;
        let mut left = (self.x as i64 - amount_i64).clamp(i32::MIN as i64, i32::MAX as i64);
        let mut top = (self.y as i64 - amount_i64).clamp(i32::MIN as i64, i32::MAX as i64);
        let mut right = (self.x as i64 + self.width as i64 + amount_i64)
            .clamp(i32::MIN as i64, i32::MAX as i64);
        let mut bottom = (self.y as i64 + self.height as i64 + amount_i64)
            .clamp(i32::MIN as i64, i32::MAX as i64);

        const HALF_MAX: i64 = (i32::MAX / 2) as i64;
        if right - left > i32::MAX as i64 {
            left = left.max(-HALF_MAX);
            right = right.min(HALF_MAX);
        }
        if bottom - top > i32::MAX as i64 {
            top = top.max(-HALF_MAX);
            bottom = bottom.min(HALF_MAX);
        }

        if right > left && bottom > top {
            Self::new(
                left as i32,
                top as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            )
        } else {
            Self::default()
        }
    }

    /// Converts this pixel rect into a clamped [`MTLScissorRect`] within `surface`.
    pub fn to_mtl_scissor(self, surface: SurfaceSize) -> Option<MTLScissorRect> {
        let clamped = self.intersect(Self::from_surface(surface));
        if clamped.is_empty() {
            return None;
        }
        Some(MTLScissorRect {
            x: clamped.x.max(0) as usize,
            y: clamped.y.max(0) as usize,
            width: clamped.width.max(0) as usize,
            height: clamped.height.max(0) as usize,
        })
    }
}

#[derive(Clone, Debug, Default)]
struct DamageFrameEntry {
    frame_id: u64,
    full_redraw: bool,
    rects: Vec<PxRect>,
}

/// Decision returned by [`DamageHistory::plan_for_target`] and [`DrawableDamageTracker::plan_for_drawable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamagePlan {
    /// Target must be cleared and redrawn in full (`MTLLoadActionClear`).
    Full,
    /// Target holds a valid prior frame; redraw only the merged scissor rectangles (`MTLLoadActionLoad`).
    Partial,
}

/// Ring buffer tracking per-frame damage rectangles across recent monotonic frame IDs.
pub struct DamageHistory {
    current_frame_id: u64,
    last_size: SurfaceSize,
    last_clear_rgba: Option<[f32; 4]>,
    entries: [DamageFrameEntry; DAMAGE_HISTORY_LEN],
}

impl Default for DamageHistory {
    fn default() -> Self {
        Self {
            current_frame_id: 0,
            last_size: SurfaceSize {
                width: 0,
                height: 0,
            },
            last_clear_rgba: None,
            entries: std::array::from_fn(|_| DamageFrameEntry::default()),
        }
    }
}

impl DamageHistory {
    /// Clears all frame history (e.g. on surface resize or explicit reset).
    pub fn reset(&mut self) {
        self.last_clear_rgba = None;
        for entry in &mut self.entries {
            entry.frame_id = 0;
            entry.full_redraw = true;
            entry.rects.clear();
        }
    }

    /// Returns the most recently recorded monotonic frame ID (`0` before the first frame).
    pub const fn current_frame_id(&self) -> u64 {
        self.current_frame_id
    }

    /// Records the incoming frame's damage list and returns `(frame_id, invalidated_prior)` where
    /// `invalidated_prior` is `true` when size or clear color changed.
    pub fn record_frame(
        &mut self,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        damage_rects: &[DamageRect],
    ) -> (u64, bool) {
        self.current_frame_id += 1;
        let frame_id = self.current_frame_id;
        let slot = (frame_id as usize) % DAMAGE_HISTORY_LEN;

        let size_changed = self.last_size != size;
        let clear_changed = self.last_clear_rgba != Some(clear_rgba);
        self.last_size = size;
        self.last_clear_rgba = Some(clear_rgba);

        let entry = &mut self.entries[slot];
        entry.frame_id = frame_id;
        entry.rects.clear();

        let invalidated = size_changed || clear_changed;
        if invalidated || damage_rects.is_empty() {
            entry.full_redraw = true;
            return (frame_id, invalidated);
        }

        let viewport = PxRect::from_surface(size);
        entry.full_redraw = false;
        for damage_rect in damage_rects {
            let clamped = clamp_damage_rect(*damage_rect, viewport);
            if !clamped.is_empty() {
                entry.rects.push(clamped);
            }
        }
        (frame_id, false)
    }

    /// Computes whether a target currently displaying `target_frame_id` can perform a partial
    /// damage-rect redraw for `current_frame_id`, populating `out_rects` with disjoint merged
    /// physical-pixel rectangles when returning [`DamagePlan::Partial`].
    pub fn plan_for_target(
        &self,
        target_frame_id: u64,
        size: SurfaceSize,
        layer0_composites: &[LayerComposite],
        out_rects: &mut Vec<PxRect>,
    ) -> DamagePlan {
        out_rects.clear();
        let viewport = PxRect::from_surface(size);
        if viewport.is_empty() {
            return DamagePlan::Full;
        }
        if target_frame_id == 0 || target_frame_id >= self.current_frame_id {
            return DamagePlan::Full;
        }
        let span = self.current_frame_id - target_frame_id;
        if span as usize >= DAMAGE_HISTORY_LEN {
            return DamagePlan::Full;
        }

        for frame_id in (target_frame_id + 1)..=self.current_frame_id {
            let entry = &self.entries[(frame_id as usize) % DAMAGE_HISTORY_LEN];
            if entry.frame_id != frame_id || entry.full_redraw {
                out_rects.clear();
                return DamagePlan::Full;
            }
            out_rects.extend_from_slice(&entry.rects);
        }

        if out_rects.is_empty() {
            return DamagePlan::Partial;
        }

        // Expand damage rects that touch any layer-0 backdrop blur so the blur's sampling reach
        // stays consistent with a full-frame render.
        expand_for_backdrop_blurs(out_rects, layer0_composites, viewport);

        // Merge overlapping/touching rectangles and cap at MAX_DAMAGE_RECTS.
        merge_rects(out_rects, viewport);

        // Fall back to full redraw if merged area exceeds 85% of the viewport.
        let viewport_area = (size.width as u64).saturating_mul(size.height as u64);
        let damaged_area: u64 = out_rects
            .iter()
            .map(|rectangle| {
                (rectangle.width.max(0) as u64).saturating_mul(rectangle.height.max(0) as u64)
            })
            .sum();

        if viewport_area == 0
            || damaged_area.saturating_mul(100) > viewport_area.saturating_mul(MAX_DAMAGE_PERCENT)
        {
            out_rects.clear();
            return DamagePlan::Full;
        }

        DamagePlan::Partial
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct DrawableSlot {
    texture_key: usize,
    frame_id: u64,
}

/// Tracks reusable `CAMetalLayer` drawable texture pointers alongside a [`DamageHistory`] ring
/// buffer to plan zero-copy partial redraws across triple-buffered Metal drawables.
#[derive(Default)]
pub struct DrawableDamageTracker {
    history: DamageHistory,
    drawables: Vec<DrawableSlot>,
}

impl DrawableDamageTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets both damage history and remembered drawable texture frame IDs.
    pub fn reset(&mut self) {
        self.history.reset();
        self.drawables.clear();
    }

    /// Returns the number of currently tracked drawable textures.
    pub fn tracked_drawable_count(&self) -> usize {
        self.drawables.len()
    }

    /// Returns the last-rendered frame ID remembered for `texture_key` (`0` if unseen).
    pub fn drawable_frame_id(&self, texture_key: usize) -> u64 {
        self.drawables
            .iter()
            .find(|slot| slot.texture_key == texture_key)
            .map_or(0, |slot| slot.frame_id)
    }

    /// Records the incoming frame's damage list and returns its new monotonic `frame_id`.
    /// When the surface size or clear color changed, clears remembered drawable frame IDs.
    pub fn begin_frame(
        &mut self,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        damage_rects: &[DamageRect],
    ) -> u64 {
        let (frame_id, invalidated) = self.history.record_frame(size, clear_rgba, damage_rects);
        if invalidated {
            self.drawables.clear();
        }
        frame_id
    }

    /// Plans a full or partial redraw for `texture_key` (typically `drawable.texture as usize`).
    ///
    /// When returning [`DamagePlan::Partial`], `out_rects` contains up to [`MAX_DAMAGE_RECTS`]
    /// disjoint physical-pixel rectangles clamped to `size`.
    pub fn plan_for_drawable(
        &self,
        texture_key: usize,
        size: SurfaceSize,
        layer0_composites: &[LayerComposite],
        out_rects: &mut Vec<PxRect>,
    ) -> DamagePlan {
        if texture_key == 0 {
            out_rects.clear();
            return DamagePlan::Full;
        }
        let last_frame = self.drawable_frame_id(texture_key);
        self.history
            .plan_for_target(last_frame, size, layer0_composites, out_rects)
    }

    /// Records that `texture_key` now holds the rendered contents of `frame_id`.
    pub fn mark_drawable_rendered(&mut self, texture_key: usize, frame_id: u64) {
        if texture_key == 0 {
            return;
        }
        if let Some(slot) = self
            .drawables
            .iter_mut()
            .find(|slot| slot.texture_key == texture_key)
        {
            slot.frame_id = frame_id;
            return;
        }
        if self.drawables.len() >= MAX_TRACKED_DRAWABLES {
            // Evict the oldest tracked drawable slot.
            if let Some((oldest_index, _)) = self
                .drawables
                .iter()
                .enumerate()
                .min_by_key(|(_, slot)| slot.frame_id)
            {
                self.drawables.swap_remove(oldest_index);
            }
        }
        self.drawables.push(DrawableSlot {
            texture_key,
            frame_id,
        });
    }

    /// Converts physical-pixel damage rects into clamped Metal scissor rectangles.
    pub fn to_mtl_scissors(rects: &[PxRect], size: SurfaceSize) -> Vec<MTLScissorRect> {
        rects
            .iter()
            .filter_map(|rectangle| rectangle.to_mtl_scissor(size))
            .collect()
    }
}

fn clamp_damage_rect(rectangle: DamageRect, viewport: PxRect) -> PxRect {
    if rectangle.width == 0 || rectangle.height == 0 || viewport.is_empty() {
        return PxRect::default();
    }
    let left = (rectangle.x as i64).max(viewport.x as i64);
    let top = (rectangle.y as i64).max(viewport.y as i64);
    let right = (rectangle.x as i64 + rectangle.width as i64)
        .min(viewport.x as i64 + viewport.width as i64);
    let bottom = (rectangle.y as i64 + rectangle.height as i64)
        .min(viewport.y as i64 + viewport.height as i64);
    if right > left && bottom > top {
        PxRect::new(
            left.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            top.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            (right - left).min(i32::MAX as i64) as i32,
            (bottom - top).min(i32::MAX as i64) as i32,
        )
    } else {
        PxRect::default()
    }
}

fn expand_for_backdrop_blurs(
    rects: &mut Vec<PxRect>,
    composites: &[LayerComposite],
    viewport: PxRect,
) {
    let mut changed = true;
    while changed {
        changed = false;
        for composite in composites {
            if composite.layer != 0 || (composite.flags & LayerComposite::BACKDROP_FLAG) == 0 {
                continue;
            }
            let sigma = composite.backdrop_sigma.max(0.0);
            let factor = if sigma <= 8.0 {
                1
            } else if sigma <= 16.0 {
                2
            } else if sigma <= 32.0 {
                4
            } else {
                8
            };
            let margin = (3.0 * sigma).ceil().clamp(0.0, 1e7) as i32 + factor + 1;
            let blur_reach = PxRect::cover(composite.bounds)
                .inflate(margin)
                .intersect(viewport);
            if blur_reach.is_empty() {
                continue;
            }

            let mut touches = false;
            let mut already_covers = false;
            let blur_right = blur_reach.x as i64 + blur_reach.width as i64;
            let blur_bottom = blur_reach.y as i64 + blur_reach.height as i64;
            for rectangle in rects.iter() {
                if !rectangle.intersect(blur_reach).is_empty() {
                    touches = true;
                    if (rectangle.x as i64) <= (blur_reach.x as i64)
                        && (rectangle.y as i64) <= (blur_reach.y as i64)
                        && (rectangle.x as i64 + rectangle.width as i64) >= blur_right
                        && (rectangle.y as i64 + rectangle.height as i64) >= blur_bottom
                    {
                        already_covers = true;
                    }
                }
            }
            if touches && !already_covers {
                rects.push(blur_reach);
                merge_overlapping_only(rects);
                changed = true;
            }
        }
    }
}

fn rects_overlap_or_touch(first: PxRect, second: PxRect) -> bool {
    (first.x as i64) <= (second.x as i64 + second.width as i64)
        && (second.x as i64) <= (first.x as i64 + first.width as i64)
        && (first.y as i64) <= (second.y as i64 + second.height as i64)
        && (second.y as i64) <= (first.y as i64 + first.height as i64)
}

fn rect_union(first: PxRect, second: PxRect) -> PxRect {
    let mut left = (first.x as i64).min(second.x as i64);
    let mut top = (first.y as i64).min(second.y as i64);
    let mut right =
        (first.x as i64 + first.width as i64).max(second.x as i64 + second.width as i64);
    let mut bottom =
        (first.y as i64 + first.height as i64).max(second.y as i64 + second.height as i64);
    const HALF_MAX: i64 = (i32::MAX / 2) as i64;
    if right - left > i32::MAX as i64 {
        left = left.max(-HALF_MAX);
        right = right.min(HALF_MAX);
    }
    if bottom - top > i32::MAX as i64 {
        top = top.max(-HALF_MAX);
        bottom = bottom.min(HALF_MAX);
    }
    PxRect::new(
        left.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        top.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        (right - left).clamp(0, i32::MAX as i64) as i32,
        (bottom - top).clamp(0, i32::MAX as i64) as i32,
    )
}

fn rect_area(rectangle: PxRect) -> u64 {
    (rectangle.width.max(0) as u64).saturating_mul(rectangle.height.max(0) as u64)
}

fn merge_overlapping_only(rects: &mut Vec<PxRect>) {
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for first_index in 0..rects.len() {
            for second_index in (first_index + 1)..rects.len() {
                if rects_overlap_or_touch(rects[first_index], rects[second_index]) {
                    rects[first_index] = rect_union(rects[first_index], rects[second_index]);
                    rects.swap_remove(second_index);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
}

fn merge_rects(rects: &mut Vec<PxRect>, viewport: PxRect) {
    rects.retain_mut(|rectangle| {
        *rectangle = rectangle.intersect(viewport);
        !rectangle.is_empty()
    });
    merge_overlapping_only(rects);

    while rects.len() > MAX_DAMAGE_RECTS {
        let mut best_pair = (0usize, 1usize);
        let mut best_overhead = u64::MAX;
        for first_index in 0..rects.len() {
            for second_index in (first_index + 1)..rects.len() {
                let union = rect_union(rects[first_index], rects[second_index]);
                let overhead = rect_area(union)
                    .saturating_sub(rect_area(rects[first_index]) + rect_area(rects[second_index]));
                if overhead < best_overhead {
                    best_overhead = overhead;
                    best_pair = (first_index, second_index);
                }
            }
        }
        let (first_index, second_index) = best_pair;
        rects[first_index] = rect_union(rects[first_index], rects[second_index]);
        rects.swap_remove(second_index);
        merge_overlapping_only(rects);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triple_buffered_drawable_tracker_merges_per_drawable_damage() {
        let size = SurfaceSize {
            width: 400,
            height: 300,
        };
        let clear = [0.1, 0.1, 0.12, 1.0];
        let mut tracker = DrawableDamageTracker::new();
        let mut rectangles = Vec::new();

        let texture_a: usize = 0x1000;
        let texture_b: usize = 0x2000;
        let texture_c: usize = 0x3000;

        // Frame 1 on texture_a: unseen drawable -> Full
        let frame_1 = tracker.begin_frame(size, clear, &[]);
        assert_eq!(
            tracker.plan_for_drawable(texture_a, size, &[], &mut rectangles),
            DamagePlan::Full
        );
        tracker.mark_drawable_rendered(texture_a, frame_1);

        // Frame 2 on texture_b: unseen drawable -> Full even though damage is partial
        let frame_2 = tracker.begin_frame(
            size,
            clear,
            &[DamageRect {
                x: 10,
                y: 10,
                width: 30,
                height: 20,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(texture_b, size, &[], &mut rectangles),
            DamagePlan::Full
        );
        tracker.mark_drawable_rendered(texture_b, frame_2);

        // Frame 3 on texture_a (which still holds frame_1): must merge frame_2 + frame_3!
        let frame_3 = tracker.begin_frame(
            size,
            clear,
            &[DamageRect {
                x: 200,
                y: 150,
                width: 40,
                height: 30,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(texture_a, size, &[], &mut rectangles),
            DamagePlan::Partial
        );
        assert_eq!(rectangles.len(), 2);
        let scissors = DrawableDamageTracker::to_mtl_scissors(&rectangles, size);
        assert_eq!(scissors.len(), 2);
        tracker.mark_drawable_rendered(texture_a, frame_3);

        // Frame 4 on texture_c: unseen -> Full
        let frame_4 = tracker.begin_frame(
            size,
            clear,
            &[DamageRect {
                x: 12,
                y: 12,
                width: 10,
                height: 10,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(texture_c, size, &[], &mut rectangles),
            DamagePlan::Full
        );
        tracker.mark_drawable_rendered(texture_c, frame_4);

        // Clear color change invalidates all drawables
        let _frame_5 = tracker.begin_frame(
            size,
            [0.2, 0.2, 0.2, 1.0],
            &[DamageRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(texture_a, size, &[], &mut rectangles),
            DamagePlan::Full
        );
        assert_eq!(tracker.tracked_drawable_count(), 0);
    }

    #[test]
    fn backdrop_blur_overlap_expands_damage_and_caps_at_16_rects() {
        let size = SurfaceSize {
            width: 800,
            height: 600,
        };
        let clear = [0.0, 0.0, 0.0, 1.0];
        let mut tracker = DrawableDamageTracker::new();
        let mut rectangles = Vec::new();
        let texture: usize = 0x4200;

        let frame_1 = tracker.begin_frame(size, clear, &[]);
        tracker.mark_drawable_rendered(texture, frame_1);

        // Damage overlapping a backdrop blur composite expands to cover blur reach
        let blur_composite = LayerComposite {
            layer: 0,
            bounds: [100.0, 100.0, 80.0, 60.0],
            backdrop_sigma: 6.0,
            flags: LayerComposite::BACKDROP_FLAG,
            ..LayerComposite::default()
        };
        let frame_2 = tracker.begin_frame(
            size,
            clear,
            &[DamageRect {
                x: 110,
                y: 110,
                width: 10,
                height: 10,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(texture, size, &[blur_composite], &mut rectangles),
            DamagePlan::Partial
        );
        assert_eq!(rectangles.len(), 1);
        assert!(rectangles[0].x <= 80 && rectangles[0].width >= 120);
        tracker.mark_drawable_rendered(texture, frame_2);

        // 24 disjoint small damage rects must merge down to <= MAX_DAMAGE_RECTS (16)
        let many: Vec<DamageRect> = (0..24)
            .map(|index| DamageRect {
                x: (index % 6) * 100,
                y: (index / 6) * 100,
                width: 10,
                height: 10,
            })
            .collect();
        let frame_3 = tracker.begin_frame(size, clear, &many);
        assert_eq!(
            tracker.plan_for_drawable(texture, size, &[], &mut rectangles),
            DamagePlan::Partial
        );
        assert!(rectangles.len() <= MAX_DAMAGE_RECTS);
        tracker.mark_drawable_rendered(texture, frame_3);

        // Damage > 85% falls back to Full
        let _frame_4 = tracker.begin_frame(
            size,
            clear,
            &[DamageRect {
                x: 0,
                y: 0,
                width: 780,
                height: 580,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(texture, size, &[], &mut rectangles),
            DamagePlan::Full
        );
    }

    #[test]
    fn extreme_damage_rects_do_not_overflow_and_eviction_bounds_drawables() {
        let size = SurfaceSize {
            width: 100,
            height: 70,
        };
        let clear = [0.0, 0.0, 0.0, 1.0];
        let mut tracker = DrawableDamageTracker::new();
        let mut rectangles = Vec::new();

        let frame_1 = tracker.begin_frame(size, clear, &[]);
        tracker.mark_drawable_rendered(0x100, frame_1);

        let _frame_2 = tracker.begin_frame(
            size,
            clear,
            &[DamageRect {
                x: -10,
                y: -10,
                width: u32::MAX,
                height: u32::MAX,
            }],
        );
        assert_eq!(
            tracker.plan_for_drawable(0x100, size, &[], &mut rectangles),
            DamagePlan::Full
        );

        // Tracking more than 8 drawables evicts oldest slots cleanly.
        for index in 1usize..=12 {
            let frame_id = tracker.begin_frame(size, clear, &[]);
            tracker.mark_drawable_rendered(index * 0x100, frame_id);
        }
        assert!(tracker.tracked_drawable_count() <= MAX_TRACKED_DRAWABLES);
        assert_eq!(tracker.drawable_frame_id(0), 0);
    }
}
