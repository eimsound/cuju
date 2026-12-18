//! `CAMetalLayer` reusable drawable frame-number tracker and partial damage-rect planner.

use cuju_platform::{DamageRect, LayerComposite, SurfaceSize};

/// Number of recent frames retained in the damage history ring buffer.
const HISTORY_LEN: usize = 16;

/// Maximum disjoint/merged scissor rectangles submitted per partial frame.
pub const MAX_DAMAGE_RECTS: usize = 16;

/// Partial redraw threshold: damage exceeding 85% of the viewport falls back to full redraw.
const MAX_DAMAGE_PERCENT: u64 = 85;

/// Maximum number of reusable `CAMetalLayer` drawable textures tracked simultaneously.
const MAX_TRACKED_DRAWABLES: usize = 8;

/// Integer device-pixel rectangle with overflow-safe arithmetic.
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

    /// Smallest integer pixel rectangle covering floating-point `[x, y, w, h]`.
    pub fn cover(bounds: [f32; 4]) -> Self {
        if !bounds.iter().all(|v| v.is_finite()) || bounds[2] <= 0.0 || bounds[3] <= 0.0 {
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
        let right =
            (i64::from(self.x) + i64::from(self.width)).min(i64::from(other.x) + i64::from(other.width));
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
        let amt = i64::from(amount);
        let mut left = (i64::from(self.x) - amt).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut top = (i64::from(self.y) - amt).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut right = (i64::from(self.x) + i64::from(self.width) + amt)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut bottom = (i64::from(self.y) + i64::from(self.height) + amt)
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
}

#[derive(Clone, Debug, Default)]
struct DamageFrameEntry {
    frame_id: u64,
    full_redraw: bool,
    rects: Vec<PxRect>,
}

/// Decision returned by [`DamageHistory::plan_for_target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamagePlan {
    /// Target must be cleared and redrawn in full (`MTLLoadActionClear`).
    Full,
    /// Target holds a valid prior frame; redraw only the merged rectangles (`MTLLoadActionLoad`).
    Partial,
}

/// Ring buffer tracking per-frame damage rectangles across multi-buffered drawables.
pub struct DamageHistory {
    current_frame_id: u64,
    last_size: SurfaceSize,
    last_clear_rgba: Option<[f32; 4]>,
    entries: [DamageFrameEntry; HISTORY_LEN],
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
    /// Clears all recorded history (e.g. on resize or surface reset).
    pub fn reset(&mut self) {
        self.last_clear_rgba = None;
        for entry in &mut self.entries {
            entry.frame_id = 0;
            entry.full_redraw = true;
            entry.rects.clear();
        }
    }

    /// Returns the most recently recorded monotonic frame number.
    pub const fn current_frame_id(&self) -> u64 {
        self.current_frame_id
    }

    /// Records the incoming frame's damage list and returns its new monotonic `frame_id`.
    /// Empty `damage_rects`, viewport resize, or clear-color changes record a full redraw.
    pub fn record_frame(
        &mut self,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        damage_rects: &[DamageRect],
    ) -> u64 {
        self.current_frame_id += 1;
        let frame_id = self.current_frame_id;
        let slot = (frame_id as usize) % HISTORY_LEN;

        let size_changed = self.last_size != size;
        let clear_changed = self.last_clear_rgba != Some(clear_rgba);
        self.last_size = size;
        self.last_clear_rgba = Some(clear_rgba);

        let entry = &mut self.entries[slot];
        entry.frame_id = frame_id;
        entry.rects.clear();

        if size_changed || clear_changed || damage_rects.is_empty() {
            entry.full_redraw = true;
            return frame_id;
        }

        let viewport = PxRect::from_surface(size);
        entry.full_redraw = false;
        for r in damage_rects {
            let clamped = clamp_damage_rect(*r, viewport);
            if !clamped.is_empty() {
                entry.rects.push(clamped);
            }
        }
        frame_id
    }

    /// Computes whether a target currently displaying `target_frame_id` can perform a partial
    /// damage-rect redraw for `current_frame_id`, populating `out_rects` with disjoint merged
    /// scissor rectangles when returning [`DamagePlan::Partial`].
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
        if span as usize >= HISTORY_LEN {
            return DamagePlan::Full;
        }

        for fid in (target_frame_id + 1)..=self.current_frame_id {
            let entry = &self.entries[(fid as usize) % HISTORY_LEN];
            if entry.frame_id != fid || entry.full_redraw {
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
        let viewport_area = u64::from(size.width).saturating_mul(u64::from(size.height));
        let damaged_area: u64 = out_rects
            .iter()
            .map(|r| (r.width.max(0) as u64).saturating_mul(r.height.max(0) as u64))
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
struct DrawableRecord {
    texture_key: usize,
    last_frame_id: u64,
    last_used_seq: u64,
}

/// Tracks which frame number each reusable `CAMetalLayer` drawable texture currently holds.
#[derive(Default)]
pub struct DrawableDamageTracker {
    history: DamageHistory,
    tracked_size: SurfaceSize,
    drawables: Vec<DrawableRecord>,
    use_seq: u64,
}

impl DrawableDamageTracker {
    /// Creates an empty drawable damage tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets all drawable frame associations and damage history (e.g. on layer resize).
    pub fn reset(&mut self) {
        self.history.reset();
        self.drawables.clear();
        self.tracked_size = SurfaceSize {
            width: 0,
            height: 0,
        };
    }

    /// Returns the last rendered frame ID associated with `texture_key`, or `0` if unseen.
    pub fn drawable_frame_id(&self, texture_key: usize) -> u64 {
        self.drawables
            .iter()
            .find(|d| d.texture_key == texture_key)
            .map_or(0, |d| d.last_frame_id)
    }

    /// Begins a new frame for `drawable_texture_key` (the raw `id<MTLTexture>` pointer cast to
    /// `usize`), returning `(frame_id, DamagePlan)` and populating `out_rects` when `Partial`.
    pub fn begin_frame(
        &mut self,
        drawable_texture_key: usize,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        damage_rects: &[DamageRect],
        layer0_composites: &[LayerComposite],
        out_rects: &mut Vec<PxRect>,
    ) -> (u64, DamagePlan) {
        if self.tracked_size != size {
            self.drawables.clear();
            self.tracked_size = size;
        }

        let frame_id = self.history.record_frame(size, clear_rgba, damage_rects);
        let prev_fid = self.drawable_frame_id(drawable_texture_key);
        let plan = self
            .history
            .plan_for_target(prev_fid, size, layer0_composites, out_rects);
        (frame_id, plan)
    }

    /// Marks `drawable_texture_key` as now holding `frame_id` after successful command encoding.
    pub fn commit_drawable(&mut self, drawable_texture_key: usize, frame_id: u64) {
        if drawable_texture_key == 0 {
            return;
        }
        self.use_seq = self.use_seq.wrapping_add(1);
        if let Some(rec) = self
            .drawables
            .iter_mut()
            .find(|d| d.texture_key == drawable_texture_key)
        {
            rec.last_frame_id = frame_id;
            rec.last_used_seq = self.use_seq;
            return;
        }
        let new_rec = DrawableRecord {
            texture_key: drawable_texture_key,
            last_frame_id: frame_id,
            last_used_seq: self.use_seq,
        };
        if self.drawables.len() < MAX_TRACKED_DRAWABLES {
            self.drawables.push(new_rec);
        } else if let Some(lru) = self.drawables.iter_mut().min_by_key(|d| d.last_used_seq) {
            *lru = new_rec;
        }
    }
}

fn clamp_damage_rect(r: DamageRect, viewport: PxRect) -> PxRect {
    if r.width == 0 || r.height == 0 || viewport.is_empty() {
        return PxRect::default();
    }
    let left = i64::from(r.x).max(i64::from(viewport.x));
    let top = i64::from(r.y).max(i64::from(viewport.y));
    let right =
        (i64::from(r.x) + i64::from(r.width)).min(i64::from(viewport.x) + i64::from(viewport.width));
    let bottom = (i64::from(r.y) + i64::from(r.height))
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
        for comp in composites {
            if comp.layer != 0 || (comp.flags & LayerComposite::BACKDROP_FLAG) == 0 {
                continue;
            }
            let sigma = comp.backdrop_sigma.max(0.0);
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
            let blur_reach = PxRect::cover(comp.bounds).inflate(margin).intersect(viewport);
            if blur_reach.is_empty() {
                continue;
            }

            let mut touches = false;
            let mut already_covers = false;
            let blur_right = i64::from(blur_reach.x) + i64::from(blur_reach.width);
            let blur_bottom = i64::from(blur_reach.y) + i64::from(blur_reach.height);
            for r in rects.iter() {
                if !r.intersect(blur_reach).is_empty() {
                    touches = true;
                    if i64::from(r.x) <= i64::from(blur_reach.x)
                        && i64::from(r.y) <= i64::from(blur_reach.y)
                        && i64::from(r.x) + i64::from(r.width) >= blur_right
                        && i64::from(r.y) + i64::from(r.height) >= blur_bottom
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

fn rects_overlap_or_touch(a: PxRect, b: PxRect) -> bool {
    i64::from(a.x) <= i64::from(b.x) + i64::from(b.width)
        && i64::from(b.x) <= i64::from(a.x) + i64::from(a.width)
        && i64::from(a.y) <= i64::from(b.y) + i64::from(b.height)
        && i64::from(b.y) <= i64::from(a.y) + i64::from(a.height)
}

fn rect_union(a: PxRect, b: PxRect) -> PxRect {
    let mut left = i64::from(a.x).min(i64::from(b.x));
    let mut top = i64::from(a.y).min(i64::from(b.y));
    let mut right =
        (i64::from(a.x) + i64::from(a.width)).max(i64::from(b.x) + i64::from(b.width));
    let mut bottom =
        (i64::from(a.y) + i64::from(a.height)).max(i64::from(b.y) + i64::from(b.height));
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

fn rect_area(r: PxRect) -> u64 {
    (r.width.max(0) as u64).saturating_mul(r.height.max(0) as u64)
}

fn merge_overlapping_only(rects: &mut Vec<PxRect>) {
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                if rects_overlap_or_touch(rects[i], rects[j]) {
                    rects[i] = rect_union(rects[i], rects[j]);
                    rects.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
}

fn merge_rects(rects: &mut Vec<PxRect>, viewport: PxRect) {
    rects.retain_mut(|r| {
        *r = r.intersect(viewport);
        !r.is_empty()
    });
    merge_overlapping_only(rects);

    while rects.len() > MAX_DAMAGE_RECTS {
        let mut best_pair = (0usize, 1usize);
        let mut best_overhead = u64::MAX;
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let u = rect_union(rects[i], rects[j]);
                let overhead =
                    rect_area(u).saturating_sub(rect_area(rects[i]) + rect_area(rects[j]));
                if overhead < best_overhead {
                    best_overhead = overhead;
                    best_pair = (i, j);
                }
            }
        }
        let (i, j) = best_pair;
        rects[i] = rect_union(rects[i], rects[j]);
        rects.swap_remove(j);
        merge_overlapping_only(rects);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawable_tracker_merges_triple_buffered_damage_and_respects_85_percent_cap() {
        let size = SurfaceSize {
            width: 300,
            height: 300,
        };
        let clear = [0.1, 0.1, 0.1, 1.0];
        let mut tracker = DrawableDamageTracker::new();
        let mut rects = Vec::new();

        // Drawable A unseen -> Full
        let (f1, p1) = tracker.begin_frame(0xA001, size, clear, &[], &[], &mut rects);
        assert_eq!(p1, DamagePlan::Full);
        tracker.commit_drawable(0xA001, f1);

        // Drawable B unseen -> Full even when frame 2 has small damage
        let (f2, p2) = tracker.begin_frame(
            0xB002,
            size,
            clear,
            &[DamageRect {
                x: 10,
                y: 10,
                width: 20,
                height: 20,
            }],
            &[],
            &mut rects,
        );
        assert_eq!(p2, DamagePlan::Full);
        tracker.commit_drawable(0xB002, f2);

        // Drawable A returns on frame 3 -> merges f2 + f3
        let (f3, p3) = tracker.begin_frame(
            0xA001,
            size,
            clear,
            &[DamageRect {
                x: 100,
                y: 100,
                width: 20,
                height: 20,
            }],
            &[],
            &mut rects,
        );
        assert_eq!(p3, DamagePlan::Partial);
        assert_eq!(rects.len(), 2);
        tracker.commit_drawable(0xA001, f3);

        // > 85% damage triggers Full fallback
        let (f4, p4) = tracker.begin_frame(
            0xB002,
            size,
            clear,
            &[DamageRect {
                x: 0,
                y: 0,
                width: 290,
                height: 290,
            }],
            &[],
            &mut rects,
        );
        assert_eq!(p4, DamagePlan::Full);
        assert!(rects.is_empty());
        tracker.commit_drawable(0xB002, f4);
    }

    #[test]
    fn damage_expands_for_backdrop_blur_and_caps_at_16_rects() {
        let size = SurfaceSize {
            width: 500,
            height: 500,
        };
        let clear = [0.0, 0.0, 0.0, 1.0];
        let mut tracker = DrawableDamageTracker::new();
        let mut rects = Vec::new();

        let (f1, _) = tracker.begin_frame(0x1, size, clear, &[], &[], &mut rects);
        tracker.commit_drawable(0x1, f1);

        let blur_comp = LayerComposite {
            layer: 0,
            flags: LayerComposite::BACKDROP_FLAG,
            bounds: [100.0, 100.0, 50.0, 50.0],
            backdrop_sigma: 6.0,
            ..LayerComposite::default()
        };
        let (f2, plan) = tracker.begin_frame(
            0x1,
            size,
            clear,
            &[DamageRect {
                x: 110,
                y: 110,
                width: 10,
                height: 10,
            }],
            &[blur_comp],
            &mut rects,
        );
        assert_eq!(plan, DamagePlan::Partial);
        assert_eq!(rects.len(), 1);
        // Must have inflated around [100..150] by ceil(3*6) + 1 + 1 = 20px -> [80..170]
        assert_eq!(rects[0], PxRect::new(80, 80, 90, 90));
        tracker.commit_drawable(0x1, f2);

        // 25 disjoint small rects must merge down to <= 16
        let many: Vec<DamageRect> = (0..25)
            .map(|i| DamageRect {
                x: (i % 5) * 40,
                y: (i / 5) * 40,
                width: 10,
                height: 10,
            })
            .collect();
        let (_, plan_many) = tracker.begin_frame(0x1, size, clear, &many, &[], &mut rects);
        assert_eq!(plan_many, DamagePlan::Partial);
        assert!(rects.len() <= MAX_DAMAGE_RECTS);
    }
}
