//! `CAMetalLayer` reusable drawable frame-number tracker and partial damage-rect redraw planner.
//!
//! Because `CAMetalLayer.nextDrawable` does NOT guarantee preserved pixel contents across frames
//! and a deallocated `MTLTexture*` virtual address can be reused for a fresh backing allocation,
//! `MetalRenderer` defaults to full redraw unless the caller explicitly opts into preserved-
//! drawable mode. When enabled, [`DrawableDamageTracker`] keys each drawable by a [`DrawableKey`]
//! combining the texture pointer, its backing-surface ID (such as `IOSurfaceGetID`), and an
//! invalidation generation incremented on every resize, layer switch, clear-color change, or
//! explicit reset—preventing stale freed-pointer false hits.

#[cfg(test)]
mod tests;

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
        if !bounds.iter().all(|value| value.is_finite()) || bounds[2] <= 0.0 || bounds[3] <= 0.0 {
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
        let left = i64::from(self.x).max(i64::from(other.x));
        let top = i64::from(self.y).max(i64::from(other.y));
        let right = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(other.x) + i64::from(other.width));
        let bottom = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(other.y) + i64::from(other.height));
        if right > left && bottom > top {
            Self::new(
                left.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                top.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                (right - left).min(i64::from(i32::MAX)) as i32,
                (bottom - top).min(i64::from(i32::MAX)) as i32,
            )
        } else {
            Self::default()
        }
    }

    pub fn inflate(self, amount: i32) -> Self {
        if self.is_empty() {
            return Self::default();
        }
        let amount_i64 = i64::from(amount);
        let mut left = (i64::from(self.x) - amount_i64)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut top = (i64::from(self.y) - amount_i64)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut right = (i64::from(self.x) + i64::from(self.width) + amount_i64)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut bottom = (i64::from(self.y) + i64::from(self.height) + amount_i64)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));

        const HALF_MAX: i64 = (i32::MAX / 2) as i64;
        if right - left > i64::from(i32::MAX) {
            left = left.max(-HALF_MAX);
            right = right.min(HALF_MAX);
        }
        if bottom - top > i64::from(i32::MAX) {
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

/// Drawable texture identity pairing a raw `MTLTexture*` address with a non-zero backing-surface
/// token (such as `IOSurfaceGetID([texture iosurface])`) to prevent raw freed-pointer ABA hits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DrawableKey {
    pub texture_pointer: usize,
    pub backing_id: u64,
}

impl DrawableKey {
    pub const fn new(texture_pointer: usize, backing_id: u64) -> Self {
        Self {
            texture_pointer,
            backing_id,
        }
    }

    /// Returns `true` only when both the texture pointer and backing-surface identity are non-zero.
    pub const fn is_valid(self) -> bool {
        self.texture_pointer != 0 && self.backing_id != 0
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
    /// Clears all frame history (e.g. on surface resize, layer switch, or explicit reset).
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

        expand_for_backdrop_blurs(out_rects, layer0_composites, viewport);
        merge_rects(out_rects, viewport);

        let viewport_area = u64::from(size.width).saturating_mul(u64::from(size.height));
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
    key: DrawableKey,
    generation: u64,
    frame_id: u64,
    last_used_sequence: u64,
}

/// Tracks reusable `CAMetalLayer` drawable identities alongside a [`DamageHistory`] ring buffer
/// to plan partial redraws when preserved-drawable mode is explicitly enabled.
#[derive(Default)]
pub struct DrawableDamageTracker {
    history: DamageHistory,
    layer_identity: usize,
    generation: u64,
    tracked_size: SurfaceSize,
    drawables: Vec<DrawableSlot>,
    use_sequence: u64,
}

impl DrawableDamageTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets damage history, clears all remembered drawable identities, and increments the
    /// invalidation epoch so no prior drawable slot can match again.
    pub fn reset(&mut self) {
        self.history.reset();
        self.drawables.clear();
        self.tracked_size = SurfaceSize {
            width: 0,
            height: 0,
        };
        self.generation = self.generation.wrapping_add(1);
    }

    /// Associates this tracker with a `CAMetalLayer` identity (e.g. its raw pointer). If the layer
    /// changed since the previous call, invalidates all history and remembered drawable slots.
    pub fn set_layer_identity(&mut self, layer_identity: usize) {
        if self.layer_identity != layer_identity {
            self.layer_identity = layer_identity;
            self.reset();
        }
    }

    /// Returns the current invalidation generation counter.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Returns the number of currently tracked drawable textures.
    pub fn tracked_drawable_count(&self) -> usize {
        self.drawables.len()
    }

    /// Returns the last-rendered frame ID remembered for `key` in the current generation (`0` if
    /// unseen, invalid, or if the pointer's backing surface changed).
    pub fn drawable_frame_id(&self, key: DrawableKey) -> u64 {
        if !key.is_valid() {
            return 0;
        }
        self.drawables
            .iter()
            .find(|slot| slot.key == key && slot.generation == self.generation)
            .map_or(0, |slot| slot.frame_id)
    }

    /// Records the incoming frame's damage list and returns its new monotonic `frame_id`.
    /// When the surface size or clear color changed, invalidates all remembered drawables.
    pub fn begin_frame(
        &mut self,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        damage_rects: &[DamageRect],
    ) -> u64 {
        let size_changed = self.tracked_size != size;
        let (frame_id, history_invalidated) =
            self.history.record_frame(size, clear_rgba, damage_rects);
        if size_changed || history_invalidated {
            self.drawables.clear();
            self.generation = self.generation.wrapping_add(1);
            self.tracked_size = size;
        }
        frame_id
    }

    /// Plans a full or partial redraw for `key`.
    ///
    /// Always returns [`DamagePlan::Full`] if `key` lacks a valid backing-surface ID, if the
    /// surface size does not match the last recorded frame, or if `key.texture_pointer` was
    /// previously bound to a different `backing_id` (preventing raw freed-pointer reuse hits).
    pub fn plan_for_drawable(
        &self,
        key: DrawableKey,
        size: SurfaceSize,
        layer0_composites: &[LayerComposite],
        out_rects: &mut Vec<PxRect>,
    ) -> DamagePlan {
        if !key.is_valid() || self.tracked_size != size {
            out_rects.clear();
            return DamagePlan::Full;
        }
        let last_frame = self.drawable_frame_id(key);
        self.history
            .plan_for_target(last_frame, size, layer0_composites, out_rects)
    }

    /// Records that `key` now holds the rendered contents of `frame_id`.
    ///
    /// Overwrites any existing slot with the same `texture_pointer` so a reused virtual address
    /// immediately supersedes any stale `backing_id` record.
    pub fn mark_drawable_rendered(&mut self, key: DrawableKey, frame_id: u64) {
        if !key.is_valid() {
            return;
        }
        self.use_sequence = self.use_sequence.wrapping_add(1);
        let new_slot = DrawableSlot {
            key,
            generation: self.generation,
            frame_id,
            last_used_sequence: self.use_sequence,
        };
        if let Some(existing) = self
            .drawables
            .iter_mut()
            .find(|slot| slot.key.texture_pointer == key.texture_pointer)
        {
            *existing = new_slot;
            return;
        }
        if self.drawables.len() < MAX_TRACKED_DRAWABLES {
            self.drawables.push(new_slot);
        } else if let Some(oldest) = self
            .drawables
            .iter_mut()
            .min_by_key(|slot| slot.last_used_sequence)
        {
            *oldest = new_slot;
        }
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
    let left = i64::from(rectangle.x).max(i64::from(viewport.x));
    let top = i64::from(rectangle.y).max(i64::from(viewport.y));
    let right = (i64::from(rectangle.x) + i64::from(rectangle.width))
        .min(i64::from(viewport.x) + i64::from(viewport.width));
    let bottom = (i64::from(rectangle.y) + i64::from(rectangle.height))
        .min(i64::from(viewport.y) + i64::from(viewport.height));
    if right > left && bottom > top {
        PxRect::new(
            left.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            top.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            (right - left).min(i64::from(i32::MAX)) as i32,
            (bottom - top).min(i64::from(i32::MAX)) as i32,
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
            let blur_right = i64::from(blur_reach.x) + i64::from(blur_reach.width);
            let blur_bottom = i64::from(blur_reach.y) + i64::from(blur_reach.height);
            for rectangle in rects.iter() {
                if !rectangle.intersect(blur_reach).is_empty() {
                    touches = true;
                    if i64::from(rectangle.x) <= i64::from(blur_reach.x)
                        && i64::from(rectangle.y) <= i64::from(blur_reach.y)
                        && i64::from(rectangle.x) + i64::from(rectangle.width) >= blur_right
                        && i64::from(rectangle.y) + i64::from(rectangle.height) >= blur_bottom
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
    i64::from(first.x) <= i64::from(second.x) + i64::from(second.width)
        && i64::from(second.x) <= i64::from(first.x) + i64::from(first.width)
        && i64::from(first.y) <= i64::from(second.y) + i64::from(second.height)
        && i64::from(second.y) <= i64::from(first.y) + i64::from(first.height)
}

fn rect_union(first: PxRect, second: PxRect) -> PxRect {
    let mut left = i64::from(first.x).min(i64::from(second.x));
    let mut top = i64::from(first.y).min(i64::from(second.y));
    let mut right = (i64::from(first.x) + i64::from(first.width))
        .max(i64::from(second.x) + i64::from(second.width));
    let mut bottom = (i64::from(first.y) + i64::from(first.height))
        .max(i64::from(second.y) + i64::from(second.height));
    const HALF_MAX: i64 = (i32::MAX / 2) as i64;
    if right - left > i64::from(i32::MAX) {
        left = left.max(-HALF_MAX);
        right = right.min(HALF_MAX);
    }
    if bottom - top > i64::from(i32::MAX) {
        top = top.max(-HALF_MAX);
        bottom = bottom.min(HALF_MAX);
    }
    PxRect::new(
        left.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        top.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        (right - left).clamp(0, i64::from(i32::MAX)) as i32,
        (bottom - top).clamp(0, i64::from(i32::MAX)) as i32,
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
