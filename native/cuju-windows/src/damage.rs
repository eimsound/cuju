//! D3D11 Flip-Sequential swap-chain (`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`) `Present1` dirty-rect
//! damage planner and DXGI occlusion / device-lost / WARP fallback state machine.

use cuju_platform::{DamageRect, SurfaceSize};

use crate::abi::{RECT, hresult};

/// Maximum number of dirty rects kept before coalescing to a full-frame present.
pub const MAX_DIRTY_RECTS: usize = 16;

/// Area ratio threshold (`85%`) above which dirty-rect rendering falls back to a full-frame redraw.
pub const FULL_FRAME_FALLBACK_RATIO: f64 = 0.85;

/// Occlusion polling interval (`250 ms`) when `Present1` returns `DXGI_STATUS_OCCLUDED`.
pub const OCCLUSION_POLL_INTERVAL_MS: u32 = 250;

/// Planned render & `IDXGISwapChain1::Present1` dirty rectangles for one frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentDamagePlan {
    /// True when the entire back buffer must be redrawn and `Present1` must pass `DirtyRectsCount = 0`
    /// (required on the very first present after swap-chain creation or `ResizeBuffers`, after
    /// device recovery, or when accumulated damage exceeds 85% of the surface area).
    pub full_frame: bool,
    /// Non-overlapping, surface-clamped rectangles to repaint into the current back buffer
    /// (accumulated across all flip-model back-buffer ages since this buffer was last drawn).
    pub render_rects: Vec<RECT>,
    /// Non-overlapping, surface-clamped rectangles to pass in `DXGI_PRESENT_PARAMETERS::pDirtyRects`
    /// (empty when `full_frame == true` so DXGI presents the entire frame).
    pub present_dirty_rects: Vec<RECT>,
}

/// Tracks per-frame damage history across `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` back buffers.
///
/// Key DXGI flip-model invariants enforced here:
/// 1. **First-present rule**: DXGI forbids passing `DirtyRectsCount > 0` on the very first
///    `Present1` after `CreateSwapChainForHwnd` / `CreateSwapChainForComposition` or after
///    `ResizeBuffers` (passing dirty rects returns `DXGI_ERROR_INVALID_CALL`).
/// 2. **Back-buffer age**: With `buffer_count` sequential buffers (`2` by default), the buffer
///    about to be drawn holds the contents of frame `k - buffer_count`, so `render_rects` must
///    cover the union of damage from the last `buffer_count` frames, whereas `present_dirty_rects`
///    only needs the current frame's damage (since the compositor compares against frame `k - 1`).
/// 3. **Backdrop blur expansion**: Any damage rectangle intersecting or containing a backdrop blur
///    of radius `sigma` is inflated by `ceil(3 * sigma)` pixels so blur kernel taps never sample
///    stale pixels across a scissor boundary.
/// 4. **Non-overlapping guarantee**: Produced `RECT`s are clamped to `[0..width, 0..height]` and
///    resolved to be strictly non-overlapping (coalescing overlapping rectangles cleanly).
#[derive(Clone, Debug)]
pub struct SwapChainDamageTracker {
    size: SurfaceSize,
    buffer_count: usize,
    /// Number of successful presents since creation/resize/reset (`0` = first present pending).
    presents_since_reset: u64,
    /// Frame index last drawn into each sequential back buffer (`None` = uninitialized/unknown).
    buffer_frame_ids: Vec<Option<u64>>,
    /// Ring history of per-frame damage rects (indexed by `frame_id % history_cap`).
    recent_frame_damage: Vec<(u64, Vec<RECT>)>,
    /// Next monotonic frame sequence ID (`1`-based).
    next_frame_id: u64,
    /// Whether DXGI reported `DXGI_STATUS_OCCLUDED` on the last present.
    occluded: bool,
}

impl SwapChainDamageTracker {
    /// Creates a new tracker for a flip-sequential swap chain of `size` with `buffer_count >= 2`.
    pub fn new(size: SurfaceSize, buffer_count: usize) -> Self {
        let count = buffer_count.max(2);
        Self {
            size,
            buffer_count: count,
            presents_since_reset: 0,
            buffer_frame_ids: vec![None; count],
            recent_frame_damage: Vec::with_capacity(count + 2),
            next_frame_id: 1,
            occluded: false,
        }
    }

    /// Current surface dimensions in physical pixels.
    #[inline]
    pub const fn surface_size(&self) -> SurfaceSize {
        self.size
    }

    /// Number of sequential swap-chain back buffers tracked.
    #[inline]
    pub const fn buffer_count(&self) -> usize {
        self.buffer_count
    }

    /// Returns `true` when the next `Present1` is the first present after creation/resize/reset.
    #[inline]
    pub const fn is_first_present(&self) -> bool {
        self.presents_since_reset == 0
    }

    /// Returns `true` when DXGI has flagged the swap chain as occluded (`DXGI_STATUS_OCCLUDED`).
    #[inline]
    pub const fn is_occluded(&self) -> bool {
        self.occluded
    }

    /// Resets history after swap-chain creation, `ResizeBuffers`, or device-lost recovery.
    pub fn reset_for_resize(&mut self, new_size: SurfaceSize) {
        self.size = new_size;
        self.presents_since_reset = 0;
        self.buffer_frame_ids.fill(None);
        self.recent_frame_damage.clear();
    }

    /// Plans the render scissor rects and `Present1` dirty rects for the upcoming frame.
    ///
    /// - `scene_damage`: damage rectangles emitted by the UI core (`&[]` means full frame).
    /// - `max_backdrop_sigma`: maximum Gaussian blur `sigma` of any active backdrop blur layer in
    ///   this frame (`0.0` when none).
    /// - `force_full`: explicitly requests a full-frame redraw.
    pub fn plan_frame(
        &self,
        scene_damage: &[DamageRect],
        max_backdrop_sigma: f32,
        force_full: bool,
    ) -> PresentDamagePlan {
        let w = self.size.width as i32;
        let h = self.size.height as i32;
        if w <= 0 || h <= 0 {
            return PresentDamagePlan {
                full_frame: true,
                render_rects: Vec::new(),
                present_dirty_rects: Vec::new(),
            };
        }

        let full_rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let total_area = full_rect.area();

        // First present after creation/resize MUST be full-frame with DirtyRectsCount = 0.
        let slot = (self.presents_since_reset as usize) % self.buffer_count;
        let slot_last_frame = self.buffer_frame_ids[slot];

        if force_full || self.presents_since_reset == 0 || scene_damage.is_empty() {
            return PresentDamagePlan {
                full_frame: true,
                render_rects: vec![full_rect],
                present_dirty_rects: Vec::new(),
            };
        }

        let blur_margin = if max_backdrop_sigma.is_finite() && max_backdrop_sigma > 0.0 {
            (max_backdrop_sigma * 3.0).ceil() as i32
        } else {
            0
        };

        let mut current_rects = normalize_and_resolve_overlaps(scene_damage, w, h, blur_margin);
        if current_rects.is_empty() {
            // Scene reported degenerate/off-screen damage; treat as full-frame safely.
            return PresentDamagePlan {
                full_frame: true,
                render_rects: vec![full_rect],
                present_dirty_rects: Vec::new(),
            };
        }

        // If the current back buffer has never been drawn yet (e.g. buffer #1 on present #2),
        // we must repaint the full back buffer, though Present1 may still pass dirty rects if
        // present #1 already ran (wait: repainting full back buffer means the full buffer is
        // valid, and Present1 dirty rects only tell DWM what changed vs front buffer!).
        // However, if the current damage alone exceeds 85% or MAX_DIRTY_RECTS, fall back to full.
        if exceeds_full_fallback(&current_rects, total_area) {
            return PresentDamagePlan {
                full_frame: true,
                render_rects: vec![full_rect],
                present_dirty_rects: Vec::new(),
            };
        }

        let Some(known_frame) = slot_last_frame else {
            // Buffer #1 has unknown contents on the second present: repaint the full back buffer,
            // while still providing valid non-overlapping dirty rects to Present1.
            return PresentDamagePlan {
                full_frame: false,
                render_rects: vec![full_rect],
                present_dirty_rects: current_rects,
            };
        };

        // Union damage from all frames strictly newer than `known_frame`, plus `current_rects`.
        let mut combined_raw: Vec<RECT> = current_rects.clone();
        let mut history_complete = true;
        let expected_missing = self.next_frame_id.saturating_sub(known_frame + 1);
        let mut matched_frames = 0u64;
        for (fid, rects) in &self.recent_frame_damage {
            if *fid > known_frame {
                combined_raw.extend_from_slice(rects);
                matched_frames += 1;
            }
        }
        if matched_frames < expected_missing {
            history_complete = false;
        }

        if !history_complete {
            return PresentDamagePlan {
                full_frame: true,
                render_rects: vec![full_rect],
                present_dirty_rects: Vec::new(),
            };
        }

        let render_rects = resolve_overlaps_rects(combined_raw, w, h);
        if render_rects.is_empty() || exceeds_full_fallback(&render_rects, total_area) {
            current_rects.clear();
            return PresentDamagePlan {
                full_frame: true,
                render_rects: vec![full_rect],
                present_dirty_rects: current_rects,
            };
        }

        PresentDamagePlan {
            full_frame: false,
            render_rects,
            present_dirty_rects: current_rects,
        }
    }

    /// Records the result of `IDXGISwapChain1::Present1` for the planned frame.
    ///
    /// Updates back-buffer frame tracking on `S_OK` or `DXGI_STATUS_OCCLUDED`, and updates the
    /// occlusion state flag accordingly.
    pub fn record_present_result(&mut self, hr: i32, plan: &PresentDamagePlan) {
        if hr == hresult::DXGI_STATUS_OCCLUDED {
            self.occluded = true;
        } else if hr >= 0 {
            self.occluded = false;
        } else {
            // Present failed (e.g. device lost); do not advance swap-chain buffer history.
            return;
        }

        let frame_id = self.next_frame_id;
        self.next_frame_id = self.next_frame_id.wrapping_add(1).max(1);

        let slot = (self.presents_since_reset as usize) % self.buffer_count;
        self.buffer_frame_ids[slot] = Some(frame_id);
        self.presents_since_reset = self.presents_since_reset.saturating_add(1);

        let stored_damage = if plan.full_frame {
            vec![RECT {
                left: 0,
                top: 0,
                right: self.size.width as i32,
                bottom: self.size.height as i32,
            }]
        } else {
            plan.present_dirty_rects.clone()
        };
        self.recent_frame_damage.push((frame_id, stored_damage));
        let max_history = self.buffer_count + 2;
        if self.recent_frame_damage.len() > max_history {
            let excess = self.recent_frame_damage.len() - max_history;
            self.recent_frame_damage.drain(..excess);
        }
    }

    /// Updates occlusion state after a `Present(0, DXGI_PRESENT_TEST)` visibility poll.
    /// Returns `true` if the window transitioned from occluded back to visible.
    pub fn record_occlusion_poll(&mut self, hr: i32) -> bool {
        if hr == hresult::S_OK {
            let was_occluded = self.occluded;
            self.occluded = false;
            was_occluded
        } else if hr == hresult::DXGI_STATUS_OCCLUDED {
            self.occluded = true;
            false
        } else {
            false
        }
    }
}

/// Active D3D11 driver selection mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DriverKind {
    Hardware,
    WarpSoftware,
}

/// Next action decided by [`DeviceRecoveryState`] after a DXGI/D3D11 error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Error is not a device-loss error; propagate it normally.
    PropagateError,
    /// Rebuild device, pipelines, swap chain, and textures on the specified driver kind.
    RecreateDevice { driver: DriverKind, generation: u32 },
    /// Exhausted both hardware retries and WARP fallback; surface fatal `SurfaceLost`.
    FatalExhausted,
}

/// State machine handling `DXGI_ERROR_DEVICE_REMOVED` / `DXGI_ERROR_DEVICE_RESET` recovery
/// with bounded hardware retries followed by automatic WARP (`D3D_DRIVER_TYPE_WARP`) fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRecoveryState {
    driver: DriverKind,
    generation: u32,
    consecutive_hardware_losses: u32,
    max_hardware_retries: u32,
    warp_failed: bool,
}

impl Default for DeviceRecoveryState {
    fn default() -> Self {
        Self::new(DriverKind::Hardware, 2)
    }
}

impl DeviceRecoveryState {
    /// Creates a new recovery state machine with `initial_driver` and `max_hardware_retries`.
    pub const fn new(initial_driver: DriverKind, max_hardware_retries: u32) -> Self {
        Self {
            driver: initial_driver,
            generation: 0,
            consecutive_hardware_losses: 0,
            max_hardware_retries,
            warp_failed: false,
        }
    }

    /// Current active driver kind (`Hardware` or `WarpSoftware`).
    #[inline]
    pub const fn driver(&self) -> DriverKind {
        self.driver
    }

    /// Number of successful device generations created so far (`0` = initial).
    #[inline]
    pub const fn generation(&self) -> u32 {
        self.generation
    }

    /// Returns `true` when `hr` indicates a recoverable DXGI device removal or reset.
    #[inline]
    pub const fn is_device_lost_hr(hr: i32) -> bool {
        hr == hresult::DXGI_ERROR_DEVICE_REMOVED || hr == hresult::DXGI_ERROR_DEVICE_RESET
    }

    /// Records a successful frame present, resetting consecutive loss counters.
    pub fn record_healthy_present(&mut self) {
        self.consecutive_hardware_losses = 0;
        self.warp_failed = false;
    }

    /// Evaluates an `HRESULT` returned by DXGI/D3D11 and advances the recovery state machine.
    pub fn on_hresult(&mut self, hr: i32) -> RecoveryAction {
        if !Self::is_device_lost_hr(hr) {
            return RecoveryAction::PropagateError;
        }
        self.trigger_recovery()
    }

    /// Triggers a device-loss recovery transition (Hardware retry → WARP software fallback → Fatal).
    pub fn trigger_recovery(&mut self) -> RecoveryAction {
        match self.driver {
            DriverKind::Hardware => {
                self.consecutive_hardware_losses =
                    self.consecutive_hardware_losses.saturating_add(1);
                if self.consecutive_hardware_losses <= self.max_hardware_retries {
                    self.generation = self.generation.saturating_add(1);
                    RecoveryAction::RecreateDevice {
                        driver: DriverKind::Hardware,
                        generation: self.generation,
                    }
                } else {
                    self.driver = DriverKind::WarpSoftware;
                    self.generation = self.generation.saturating_add(1);
                    RecoveryAction::RecreateDevice {
                        driver: DriverKind::WarpSoftware,
                        generation: self.generation,
                    }
                }
            }
            DriverKind::WarpSoftware => {
                if self.warp_failed {
                    RecoveryAction::FatalExhausted
                } else {
                    self.warp_failed = true;
                    self.generation = self.generation.saturating_add(1);
                    RecoveryAction::RecreateDevice {
                        driver: DriverKind::WarpSoftware,
                        generation: self.generation,
                    }
                }
            }
        }
    }

    /// Called if hardware device creation itself fails during startup or recovery so the renderer
    /// immediately switches to WARP software rasterization.
    pub fn fallback_to_warp(&mut self) -> RecoveryAction {
        if self.driver == DriverKind::WarpSoftware && self.warp_failed {
            return RecoveryAction::FatalExhausted;
        }
        self.driver = DriverKind::WarpSoftware;
        self.warp_failed = true;
        self.generation = self.generation.saturating_add(1);
        RecoveryAction::RecreateDevice {
            driver: DriverKind::WarpSoftware,
            generation: self.generation,
        }
    }
}

fn exceeds_full_fallback(rects: &[RECT], total_area: u64) -> bool {
    if total_area == 0 || rects.len() > MAX_DIRTY_RECTS {
        return true;
    }
    let covered: u64 = rects.iter().map(|r| r.area()).sum();
    (covered as f64) / (total_area as f64) > FULL_FRAME_FALLBACK_RATIO
}

fn clamp_damage_rect(d: DamageRect, width: i32, height: i32, margin: i32) -> Option<RECT> {
    if d.width == 0 || d.height == 0 {
        return None;
    }
    let dw = d.width.min(i32::MAX as u32) as i32;
    let dh = d.height.min(i32::MAX as u32) as i32;
    let left = d.x.saturating_sub(margin).clamp(0, width);
    let top = d.y.saturating_sub(margin).clamp(0, height);
    let right =
        d.x.saturating_add(dw)
            .saturating_add(margin)
            .clamp(0, width);
    let bottom =
        d.y.saturating_add(dh)
            .saturating_add(margin)
            .clamp(0, height);
    if right <= left || bottom <= top {
        None
    } else {
        Some(RECT {
            left,
            top,
            right,
            bottom,
        })
    }
}

fn rects_overlap_or_touch(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn union_rect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn normalize_and_resolve_overlaps(
    damage: &[DamageRect],
    width: i32,
    height: i32,
    margin: i32,
) -> Vec<RECT> {
    let raw: Vec<RECT> = damage
        .iter()
        .filter_map(|&d| clamp_damage_rect(d, width, height, margin))
        .collect();
    resolve_overlaps_rects(raw, width, height)
}

/// Resolves all overlapping rectangles into a strictly non-overlapping clamped `RECT` list
/// (required by `IDXGISwapChain1::Present1` dirty-rect contract).
pub fn resolve_overlaps_rects(raw: Vec<RECT>, width: i32, height: i32) -> Vec<RECT> {
    let mut rects: Vec<RECT> = raw
        .into_iter()
        .filter_map(|r| {
            let clamped = RECT {
                left: r.left.clamp(0, width),
                top: r.top.clamp(0, height),
                right: r.right.clamp(0, width),
                bottom: r.bottom.clamp(0, height),
            };
            (!clamped.is_empty()).then_some(clamped)
        })
        .collect();

    // Iteratively merge any overlapping pair until a fixed point is reached.
    let mut changed = true;
    while changed {
        changed = false;
        let mut i = 0;
        'outer: while i < rects.len() {
            let mut j = i + 1;
            while j < rects.len() {
                if rects_overlap_or_touch(rects[i], rects[j]) {
                    let merged = union_rect(rects[i], rects[j]);
                    rects[i] = merged;
                    rects.remove(j);
                    changed = true;
                    continue 'outer;
                }
                j += 1;
            }
            i += 1;
        }
    }

    rects
}
