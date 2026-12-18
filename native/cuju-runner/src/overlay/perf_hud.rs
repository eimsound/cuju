//! Performance HUD: frame statistics and scene composition backed by CleverLang
//! (`native/cuju-runner/clever/src/perf_hud.clvr`).

use std::collections::VecDeque;

use cuju_platform::{
    KeyModifiers, SHORTCUT_PRIMARY, SHORTCUT_SHIFT, SceneData, ShortcutPlatformKind,
    shortcut_matches,
};

use crate::clever_ffi::{self, PerfHudStatsPod};
use crate::overlay::draw::next_scene_order;
use crate::overlay::{KEY_CODE_F12, KEY_CODE_P};

const PERF_HISTORY_CAPACITY: usize = 60;

/// Toggleable real-time Performance HUD state tracking rolling frame time, retained-UI hit
/// counters (`memo_hits`, `patch_hits`, `full_rebuilds`), and incremental `damage_ratio`.
#[derive(Clone, Debug, PartialEq)]
pub struct PerfHudState {
    pub enabled: bool,
    pub frame_count: u64,
    pub last_frame_milliseconds: f32,
    pub exponential_moving_average_frame_milliseconds: f32,
    pub peak_frame_milliseconds: f32,
    pub memo_hits: u32,
    pub patch_hits: u32,
    pub full_rebuilds: u32,
    pub damage_ratio: f32,
    recent_frame_milliseconds: VecDeque<f32>,
}

impl Default for PerfHudState {
    fn default() -> Self {
        Self::new(false)
    }
}

impl PerfHudState {
    /// Creates a new [`PerfHudState`] with initial visibility `enabled`.
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            frame_count: 0,
            last_frame_milliseconds: 0.0,
            exponential_moving_average_frame_milliseconds: 0.0,
            peak_frame_milliseconds: 0.0,
            memo_hits: 0,
            patch_hits: 0,
            full_rebuilds: 0,
            damage_ratio: 0.0,
            recent_frame_milliseconds: VecDeque::with_capacity(PERF_HISTORY_CAPACITY),
        }
    }

    /// Returns `true` when the Performance HUD is enabled.
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Explicitly enables or disables the Performance HUD.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Toggles HUD visibility and returns the new `enabled` state.
    pub fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.enabled
    }

    /// Returns `true` if `(key_code, modifiers)` matches a Performance HUD toggle shortcut:
    /// `F12` (unmodified) or `Primary+Shift+P` (`Ctrl+Shift+P` on Linux/Windows/Web,
    /// `Cmd+Shift+P` on macOS).
    pub const fn is_toggle_shortcut(
        key_code: u32,
        modifiers: KeyModifiers,
        platform: ShortcutPlatformKind,
    ) -> bool {
        shortcut_matches(KEY_CODE_F12, 0, key_code, modifiers, platform)
            || shortcut_matches(
                KEY_CODE_P,
                SHORTCUT_PRIMARY | SHORTCUT_SHIFT,
                key_code,
                modifiers,
                platform,
            )
    }

    fn to_pod_and_history(&self) -> (PerfHudStatsPod, [u32; PERF_HISTORY_CAPACITY]) {
        let mut history = [0u32; PERF_HISTORY_CAPACITY];
        let count = self
            .recent_frame_milliseconds
            .len()
            .min(PERF_HISTORY_CAPACITY);
        let skip = self.recent_frame_milliseconds.len() - count;
        for (destination, &milliseconds) in history
            .iter_mut()
            .zip(self.recent_frame_milliseconds.iter().skip(skip))
        {
            *destination = milliseconds.to_bits();
        }
        let snapshot = PerfHudStatsPod {
            frameCountLow: self.frame_count as u32,
            frameCountHigh: (self.frame_count >> 32) as u32,
            lastFrameMillisecondsBits: self.last_frame_milliseconds.to_bits(),
            exponentialMovingAverageFrameMillisecondsBits: self
                .exponential_moving_average_frame_milliseconds
                .to_bits(),
            peakFrameMillisecondsBits: self.peak_frame_milliseconds.to_bits(),
            memoHits: self.memo_hits,
            patchHits: self.patch_hits,
            fullRebuilds: self.full_rebuilds,
            damageRatioBits: self.damage_ratio.to_bits(),
            historyLength: count as u32,
        };
        (snapshot, history)
    }

    /// Records telemetry from a completed frame.
    pub fn record_frame(
        &mut self,
        frame_milliseconds: f32,
        memo_hits: u32,
        patch_hits: u32,
        full_rebuilds: u32,
        damage_ratio: f32,
    ) {
        let (snapshot, mut history) = self.to_pod_and_history();
        let next = clever_ffi::perf_hud_record_frame(
            snapshot,
            &mut history,
            frame_milliseconds,
            memo_hits,
            patch_hits,
            full_rebuilds,
            damage_ratio,
        );
        self.frame_count = u64::from(next.frameCountLow) | (u64::from(next.frameCountHigh) << 32);
        self.last_frame_milliseconds = f32::from_bits(next.lastFrameMillisecondsBits);
        self.exponential_moving_average_frame_milliseconds =
            f32::from_bits(next.exponentialMovingAverageFrameMillisecondsBits);
        self.peak_frame_milliseconds = f32::from_bits(next.peakFrameMillisecondsBits);
        self.memo_hits = next.memoHits;
        self.patch_hits = next.patchHits;
        self.full_rebuilds = next.fullRebuilds;
        self.damage_ratio = f32::from_bits(next.damageRatioBits);

        let new_length = (next.historyLength as usize).min(PERF_HISTORY_CAPACITY);
        self.recent_frame_milliseconds.clear();
        for &bits in &history[..new_length] {
            self.recent_frame_milliseconds
                .push_back(f32::from_bits(bits));
        }
    }

    /// Returns the recent rolling frame-time history in milliseconds (newest last).
    pub fn recent_frame_ms(&self) -> &VecDeque<f32> {
        &self.recent_frame_milliseconds
    }

    /// Returns the estimated FPS from `exponential_moving_average_frame_milliseconds`
    /// (clamped safely for near-zero times).
    pub fn estimated_fps(&self) -> f32 {
        clever_ffi::perf_hud_estimated_fps(self.exponential_moving_average_frame_milliseconds)
    }

    /// Computes the fraction of viewport pixels covered by `scene.damage_rectangles` (`0.0..=1.0`).
    pub fn compute_damage_ratio(
        scene: &SceneData,
        width: u32,
        height: u32,
        full_redraw: bool,
    ) -> f32 {
        clever_ffi::perf_hud_compute_damage_ratio(
            &scene.damage_rectangles,
            width,
            height,
            full_redraw,
        )
    }
}

/// Composes the compact top-right Performance HUD directly onto `scene` when `state.is_enabled()`.
///
/// Leaves `scene` completely untouched and returns `false` when disabled.
pub fn compose_perf_hud(
    scene: &mut SceneData,
    width: u32,
    height: u32,
    scale: f32,
    state: &PerfHudState,
) -> bool {
    if !state.is_enabled() || width == 0 || height == 0 {
        return false;
    }

    let clip_index = scene.clips.len() as u32;
    let start_order = next_scene_order(scene);
    let (snapshot, history) = state.to_pod_and_history();
    let history_length = (snapshot.historyLength as usize).min(PERF_HISTORY_CAPACITY);
    clever_ffi::compose_perf_hud(
        scene,
        width,
        height,
        scale,
        clip_index,
        start_order,
        state.is_enabled(),
        snapshot,
        &history[..history_length],
    )
}
