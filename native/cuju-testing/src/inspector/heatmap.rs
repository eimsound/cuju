//! Rolling, decaying damage heatmap backed by CleverLang
//! (`native/cuju-testing/clever/src/inspector/heatmap.clvr`).

use cuju_platform::DamageRect;

use crate::clever_ffi;

const DEFAULT_HEATMAP_DECAY: f32 = 0.82;
const DEFAULT_HEATMAP_STEP: f32 = 0.35;
const DEFAULT_HEATMAP_MIN_HEAT: f32 = 0.02;
const DEFAULT_HEATMAP_MAX_ENTRIES: usize = 256;

/// One active region tracked by [`DamageHeatmap`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageHeatEntry {
    pub rectangle: DamageRect,
    /// Normalized heat intensity in `(0.0, 1.0]`.
    pub heat: f32,
    /// Total frames this exact rectangle was damaged while hot.
    pub hits: u32,
    pub last_frame_id: u64,
}

/// Rolling damage heatmap that decays previous frame heat and accumulates repeated repaints.
#[derive(Clone, Debug, PartialEq)]
pub struct DamageHeatmap {
    pub(super) decay_factor: f32,
    pub(super) heat_step: f32,
    pub(super) min_heat: f32,
    pub(super) max_entries: usize,
    pub(super) entries: Vec<DamageHeatEntry>,
}

impl Default for DamageHeatmap {
    fn default() -> Self {
        Self::new(DEFAULT_HEATMAP_DECAY, DEFAULT_HEATMAP_STEP)
    }
}

impl DamageHeatmap {
    /// Creates a rolling heatmap with per-frame multiplicative `decay_factor` in `(0.0, 1.0)`
    /// and per-hit additive `heat_step` in `(0.0, 1.0]`.
    pub fn new(decay_factor: f32, heat_step: f32) -> Self {
        let (decay, step) = clever_ffi::insp_heatmap_sanitize(decay_factor, heat_step);
        Self {
            decay_factor: decay,
            heat_step: step,
            min_heat: DEFAULT_HEATMAP_MIN_HEAT,
            max_entries: DEFAULT_HEATMAP_MAX_ENTRIES,
            entries: Vec::new(),
        }
    }

    /// Decays all existing entries and accumulates new `damage_rectangles` for `frame_id`.
    pub fn record_frame(&mut self, frame_id: u64, damage_rectangles: &[DamageRect]) {
        let mut entries_wire = Vec::with_capacity(4 + self.entries.len() * 32);
        entries_wire.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for entry in &self.entries {
            entries_wire.extend_from_slice(&entry.rectangle.x.to_le_bytes());
            entries_wire.extend_from_slice(&entry.rectangle.y.to_le_bytes());
            entries_wire.extend_from_slice(&entry.rectangle.width.to_le_bytes());
            entries_wire.extend_from_slice(&entry.rectangle.height.to_le_bytes());
            entries_wire.extend_from_slice(&entry.heat.to_bits().to_le_bytes());
            entries_wire.extend_from_slice(&entry.hits.to_le_bytes());
            entries_wire.extend_from_slice(&entry.last_frame_id.to_le_bytes());
        }

        let mut damage_wire = Vec::with_capacity(4 + damage_rectangles.len() * 16);
        damage_wire.extend_from_slice(&(damage_rectangles.len() as u32).to_le_bytes());
        for rectangle in damage_rectangles {
            damage_wire.extend_from_slice(&rectangle.x.to_le_bytes());
            damage_wire.extend_from_slice(&rectangle.y.to_le_bytes());
            damage_wire.extend_from_slice(&rectangle.width.to_le_bytes());
            damage_wire.extend_from_slice(&rectangle.height.to_le_bytes());
        }

        let output = clever_ffi::insp_heatmap_record(
            self.decay_factor,
            self.heat_step,
            self.min_heat,
            self.max_entries as u32,
            frame_id,
            &entries_wire,
            &damage_wire,
        );
        if output.len() < 4 {
            return;
        }
        let count = u32::from_le_bytes([output[0], output[1], output[2], output[3]]) as usize;
        if output.len() < 4 + count * 32 {
            return;
        }
        self.entries.clear();
        self.entries.reserve(count);
        for i in 0..count {
            let offset = 4 + i * 32;
            let x = i32::from_le_bytes([
                output[offset],
                output[offset + 1],
                output[offset + 2],
                output[offset + 3],
            ]);
            let y = i32::from_le_bytes([
                output[offset + 4],
                output[offset + 5],
                output[offset + 6],
                output[offset + 7],
            ]);
            let width = u32::from_le_bytes([
                output[offset + 8],
                output[offset + 9],
                output[offset + 10],
                output[offset + 11],
            ]);
            let height = u32::from_le_bytes([
                output[offset + 12],
                output[offset + 13],
                output[offset + 14],
                output[offset + 15],
            ]);
            let heat = f32::from_bits(u32::from_le_bytes([
                output[offset + 16],
                output[offset + 17],
                output[offset + 18],
                output[offset + 19],
            ]));
            let hits = u32::from_le_bytes([
                output[offset + 20],
                output[offset + 21],
                output[offset + 22],
                output[offset + 23],
            ]);
            let last_frame_id = u64::from_le_bytes([
                output[offset + 24],
                output[offset + 25],
                output[offset + 26],
                output[offset + 27],
                output[offset + 28],
                output[offset + 29],
                output[offset + 30],
                output[offset + 31],
            ]);
            self.entries.push(DamageHeatEntry {
                rectangle: DamageRect {
                    x,
                    y,
                    width,
                    height,
                },
                heat,
                hits,
                last_frame_id,
            });
        }
    }

    /// Returns all currently active hot damage regions.
    pub fn entries(&self) -> &[DamageHeatEntry] {
        &self.entries
    }

    /// Returns the peak heat value across all tracked regions (`0.0` if empty).
    pub fn max_heat(&self) -> f32 {
        self.entries
            .iter()
            .map(|entry| entry.heat)
            .fold(0.0f32, f32::max)
    }

    /// Clears all tracked heat entries.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
