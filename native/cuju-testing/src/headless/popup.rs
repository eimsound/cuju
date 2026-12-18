//! `HeadlessPopup` and popup placement resolution.
//!
//! Pure placement geometry (`resolve_popup_placement` and popup surface size calculation) lives
//! in `native/cuju-testing/clever/src/headless/popup.clvr`; this module retains only the
//! `Rc`/`RefCell`/window-registry trait wiring.

use std::time::Duration;

use cuju_platform::{
    CursorShape, MaterialSupport, PlatformError, PlatformPopup, PlatformWindow, PopupPlacement,
    PopupRequest, PopupSide, SurfaceHandle, SurfaceSize, TextInputRect, WindowEvent,
    WindowMaterial, WindowState,
};

use crate::clever_ffi::{self, HlPopupRequest};
use crate::headless::window::HeadlessWindow;

/// Owned headless popup implementing [`cuju_platform::PlatformPopup`] and [`cuju_platform::PlatformWindow`].
#[derive(Clone)]
pub struct HeadlessPopup {
    pub(super) window: HeadlessWindow,
}

impl HeadlessPopup {
    /// Latest [`PopupRequest`] applied to this popup.
    pub fn request(&self) -> PopupRequest {
        self.window
            .entry
            .record
            .borrow()
            .popup_request
            .unwrap_or_default()
    }

    /// Number of times the popup has been placed (initial creation counts as 1).
    pub fn reposition_count(&self) -> usize {
        self.window.entry.record.borrow().reposition_count
    }

    /// Whether the popup has been closed.
    pub fn is_closed(&self) -> bool {
        self.window.is_closed()
    }
}

impl PlatformWindow for HeadlessPopup {
    fn id(&self) -> u64 {
        self.window.id()
    }

    fn surface_handle(&self) -> SurfaceHandle {
        self.window.surface_handle()
    }

    fn surface_size(&self) -> SurfaceSize {
        self.window.surface_size()
    }

    fn scale_factor(&self) -> f32 {
        self.window.scale_factor()
    }

    fn is_focused(&self) -> bool {
        self.window.is_focused()
    }

    fn state(&self) -> WindowState {
        self.window.state()
    }

    fn request_frame(&mut self) {
        self.window.request_frame();
    }

    fn request_frame_after(&mut self, delay: Duration) {
        self.window.request_frame_after(delay);
    }

    fn close(&mut self) {
        let (self_id, parent_id) = {
            let record = self.window.entry.record.borrow();
            (record.id, record.parent_window_id)
        };
        if let Some(parent_window_id) = parent_id
            && let Some(parent) = self
                .window
                .shared
                .borrow()
                .windows
                .get(&parent_window_id)
                .cloned()
        {
            parent
                .record
                .borrow_mut()
                .child_popups
                .retain(|&id| id != self_id);
        }
        self.window.close();
    }

    fn set_title(&mut self, title: &str) {
        self.window.set_title(title);
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        self.window.set_cursor(shape);
    }

    fn set_ime_state(&mut self, text_input_rectangle: TextInputRect) {
        self.window.set_ime_state(text_input_rectangle);
    }

    fn set_appearance(&mut self, dark: bool) {
        self.window.set_appearance(dark);
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        self.window.material_support(material)
    }

    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        self.window.set_window_material(material, blur_radius);
    }
}

impl PlatformPopup for HeadlessPopup {
    fn popup_id(&self) -> u64 {
        self.window.entry.record.borrow().popup_id.unwrap_or(0)
    }

    fn placement(&self) -> PopupPlacement {
        self.window
            .entry
            .record
            .borrow()
            .popup_placement
            .unwrap_or_default()
    }

    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError> {
        let work_area = self.window.shared.borrow().work_area;
        let placement = resolve_popup_placement(request, work_area);

        let (resized, new_size, scale) = {
            let mut record = self.window.entry.record.borrow_mut();
            if record.closed {
                return Err(PlatformError::SurfaceLost(String::from(
                    "cannot reposition a closed popup",
                )));
            }
            let scale = record.scale_factor;
            let surface_size = clever_ffi::hl_popup_surface_size(
                placement.bounds[2],
                placement.bounds[3],
                request.margin,
                scale,
            );
            let new_size = SurfaceSize {
                width: surface_size.width,
                height: surface_size.height,
            };
            let resized = new_size != record.surface_size;
            record.surface_size = new_size;
            record.popup_request = Some(*request);
            record.popup_placement = Some(placement);
            record.reposition_count += 1;
            (resized, new_size, scale)
        };

        if resized {
            self.window.entry.deliver(WindowEvent::Resize {
                width_pixels: new_size.width,
                height_pixels: new_size.height,
                scale,
            });
        }
        Ok(())
    }
}

/// Deterministic popup placement solver honoring side, alignment, gap, offset, flip, slide, and shrink.
pub fn resolve_popup_placement(request: &PopupRequest, work_area: [f32; 4]) -> PopupPlacement {
    let ffi_request = HlPopupRequest {
        anchorXBits: request.anchor[0].to_bits(),
        anchorYBits: request.anchor[1].to_bits(),
        anchorWidthBits: request.anchor[2].to_bits(),
        anchorHeightBits: request.anchor[3].to_bits(),
        sizeWidthBits: request.size[0].to_bits(),
        sizeHeightBits: request.size[1].to_bits(),
        side: u32::from(request.side as u8),
        alignment: u32::from(request.alignment as u8),
        gapBits: request.gap.to_bits(),
        offsetXBits: request.offset[0].to_bits(),
        offsetYBits: request.offset[1].to_bits(),
        adjustments: u32::from(request.adjustments.bits()),
        workXBits: work_area[0].to_bits(),
        workYBits: work_area[1].to_bits(),
        workWidthBits: work_area[2].to_bits(),
        workHeightBits: work_area[3].to_bits(),
    };
    let result = clever_ffi::hl_resolve_popup_placement(ffi_request);
    PopupPlacement {
        bounds: [
            f32::from_bits(result.xBits),
            f32::from_bits(result.yBits),
            f32::from_bits(result.widthBits),
            f32::from_bits(result.heightBits),
        ],
        side: PopupSide::from_u32(result.side).unwrap_or(PopupSide::Below),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;

    use cuju_platform::{PopupAdjustments, PopupAlignment};

    use super::*;

    fn strip_clever_const_prefix(code: &str) -> Option<&str> {
        let mut cursor = code;
        loop {
            if let Some(rest) = cursor.strip_prefix("const ") {
                return Some(rest);
            }
            let next = cursor
                .strip_prefix("public ")
                .or_else(|| cursor.strip_prefix("private "))
                .or_else(|| cursor.strip_prefix("internal "))
                .or_else(|| cursor.strip_prefix("transparent "))
                .or_else(|| cursor.strip_prefix("inline "))
                .or_else(|| cursor.strip_prefix("comptime "))
                .or_else(|| cursor.strip_prefix("export "));
            cursor = next?.trim_start();
        }
    }

    fn parse_clever_u32_consts(relative_path: &str) -> BTreeMap<String, u32> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative_path);
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        let mut map = BTreeMap::new();
        for line in source.lines() {
            let code = line.split("//").next().unwrap_or("").trim();
            let Some(rest) = strip_clever_const_prefix(code) else {
                continue;
            };
            let Some((left, right)) = rest.split_once('=') else {
                continue;
            };
            let name = left.split(':').next().unwrap_or("").trim();
            let raw = right.trim().trim_end_matches("u32").replace('_', "");
            let parsed =
                if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    raw.parse::<u32>().ok()
                };
            if let Some(value) = parsed {
                map.insert(name.to_owned(), value);
            }
        }
        map
    }

    fn assert_exact_prefix(
        actual: &BTreeMap<String, u32>,
        prefix: &str,
        expected: &[(&str, u32)],
        label: &str,
    ) {
        let mut seen = BTreeSet::new();
        for &(name, value) in expected {
            assert!(seen.insert(name), "{label}: duplicate expected `{name}`");
            let actual_value = actual
                .get(name)
                .unwrap_or_else(|| panic!("{label}: missing Clever constant `{name}`"));
            assert_eq!(
                *actual_value, value,
                "{label}: Clever `{name}` ({actual_value}) != Rust ({value})"
            );
        }
        let extra: Vec<&String> = actual
            .keys()
            .filter(|key| key.starts_with(prefix) && !seen.contains(key.as_str()))
            .collect();
        assert!(
            extra.is_empty(),
            "{label}: unexpected `{prefix}*` Clever constants: {extra:?}"
        );
    }

    #[test]
    fn popup_side_discriminants_roundtrip_against_clever_and_platform() {
        let popup_consts = parse_clever_u32_consts("clever/src/headless/popup.clvr");
        let work_area = [0.0, 0.0, 800.0, 600.0];
        let sides = [
            ("POPUP_SIDE_BELOW", PopupSide::Below),
            ("POPUP_SIDE_ABOVE", PopupSide::Above),
            ("POPUP_SIDE_LEFT", PopupSide::Left),
            ("POPUP_SIDE_RIGHT", PopupSide::Right),
        ];

        let expected_sides: Vec<(&str, u32)> = sides
            .iter()
            .map(|&(name, side)| {
                let wire = side.as_u32();
                assert_eq!(PopupSide::from_u32(wire), Some(side));

                let request = PopupRequest {
                    anchor: [300.0, 250.0, 80.0, 30.0],
                    size: [100.0, 60.0],
                    side,
                    alignment: PopupAlignment::Leading,
                    gap: 4.0,
                    offset: [0.0, 0.0],
                    margin: 0.0,
                    adjustments: PopupAdjustments::NONE,
                    opaque: true,
                    light_dismiss: true,
                };
                let placement = resolve_popup_placement(&request, work_area);
                assert_eq!(placement.side, side);
                (name, wire)
            })
            .collect();

        assert_eq!(PopupSide::from_u32(u32::MAX), None);

        assert_exact_prefix(
            &popup_consts,
            "POPUP_SIDE_",
            &expected_sides,
            "headless/popup.clvr POPUP_SIDE_*",
        );
        assert_exact_prefix(
            &popup_consts,
            "POPUP_ALIGN_",
            &[
                (
                    "POPUP_ALIGN_LEADING",
                    u32::from(PopupAlignment::Leading as u8),
                ),
                (
                    "POPUP_ALIGN_CENTER",
                    u32::from(PopupAlignment::Center as u8),
                ),
                (
                    "POPUP_ALIGN_TRAILING",
                    u32::from(PopupAlignment::Trailing as u8),
                ),
            ],
            "headless/popup.clvr POPUP_ALIGN_*",
        );
        assert_exact_prefix(
            &popup_consts,
            "POPUP_ADJ_",
            &[
                ("POPUP_ADJ_FLIP", u32::from(PopupAdjustments::FLIP.bits())),
                ("POPUP_ADJ_SLIDE", u32::from(PopupAdjustments::SLIDE.bits())),
                (
                    "POPUP_ADJ_SHRINK",
                    u32::from(PopupAdjustments::SHRINK.bits()),
                ),
            ],
            "headless/popup.clvr POPUP_ADJ_*",
        );
    }
}
