//! Safe, mutex-serialized Rust FFI wrappers over `native/cuju-wayland/clever/`.

use std::mem::MaybeUninit;
use std::sync::Mutex;

use cuju_platform::{
    CursorShape, FrameHit, PointerButton, PopupAdjustments, PopupAlignment, PopupPlacement,
    PopupRequest, PopupSide, TextInputRect, WindowActionKind, WindowState,
};

use crate::popup::PositionerSpec;

#[allow(clippy::all, dead_code)]
mod ffi {
    include!(concat!(env!("OUT_DIR"), "/cuju_wayland_clever.rs"));
}

static CLEVER_LOCK: Mutex<()> = Mutex::new(());

// Sentinel constants shared with `native/cuju-wayland/clever/src/csd.clvr`.
#[cfg(test)]
const CURSOR_SHAPE_NONE: u32 = u32::MAX;
const WINDOW_ACTION_NONE: u32 = u32::MAX;
const CSD_DOWN_ACTION_NONE: u32 = 0;
const CSD_DOWN_ACTION_TOGGLE_STATE: u32 = 1;
const CSD_DOWN_ACTION_BEGIN_DRAG: u32 = 2;
const CSD_DOWN_ACTION_BEGIN_RESIZE: u32 = 3;
const CSD_DOWN_ACTION_SHOW_WINDOW_MENU: u32 = 4;

/// Runs a Clever FFI call under the crate-local mutex and calls `clv_reset()` on any non-zero
/// `--trap=return` status before panicking.
fn call_clever<T>(operation_name: &'static str, call: impl FnOnce() -> (u32, T)) -> T {
    let _guard = CLEVER_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (status, value) = call();
    if status != 0 {
        // SAFETY: `CLEVER_LOCK` is held and `clv_reset` restores the per-unit trap state.
        unsafe { ffi::clv_reset() };
        panic!("cuju-wayland Clever FFI `{operation_name}` trapped with status {status}");
    }
    value
}

fn frame_hit_from_u32(value: u32) -> FrameHit {
    match value {
        0 => FrameHit::Client,
        1 => FrameHit::Caption,
        2 => FrameHit::Close,
        3 => FrameHit::Maximize,
        4 => FrameHit::Minimize,
        5 => FrameHit::ResizeN,
        6 => FrameHit::ResizeS,
        7 => FrameHit::ResizeE,
        8 => FrameHit::ResizeW,
        9 => FrameHit::ResizeNe,
        10 => FrameHit::ResizeNw,
        11 => FrameHit::ResizeSe,
        12 => FrameHit::ResizeSw,
        _ => FrameHit::Client,
    }
}

fn window_state_from_u32(value: u32) -> WindowState {
    match value {
        0 => WindowState::Normal,
        1 => WindowState::Minimized,
        2 => WindowState::Maximized,
        3 => WindowState::Fullscreen,
        _ => WindowState::Normal,
    }
}

/// Pure CSD pointer-down action returned by Clever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CsdDownAction {
    None,
    ToggleState(WindowState),
    BeginDrag,
    BeginResize(u8),
    ShowWindowMenu,
}

/// Pure CSD pointer-down decision returned by Clever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CsdDownResult {
    pub(crate) consumed: bool,
    pub(crate) pressed: FrameHit,
    pub(crate) action: CsdDownAction,
}

/// Pure CSD pointer-up decision returned by Clever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CsdUpResult {
    pub(crate) pressed: FrameHit,
    pub(crate) post_action: Option<WindowActionKind>,
}

/// Ordered event-emission plan for `WaylandTextInput::on_done`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImeDonePlan {
    pub(crate) clear_before_delete: bool,
    pub(crate) delete_before_bytes: u32,
    pub(crate) delete_after_bytes: u32,
    pub(crate) clear_before_commit: bool,
    pub(crate) emit_commit: bool,
    pub(crate) emit_preedit: bool,
    pub(crate) cursor_start: u32,
    pub(crate) cursor_end: u32,
    pub(crate) clear_after: bool,
    pub(crate) next_had_preedit: bool,
}

// ---- Keyboard ----

pub(crate) fn keysym_to_keycode(keysym: u32) -> u32 {
    call_clever("wayland_keysym_to_keycode", || {
        let mut output = 0u32;
        let status = unsafe { ffi::wayland_keysym_to_keycode(keysym, &raw mut output) };
        (status, output)
    })
}

pub(crate) fn evdev_to_fallback_keycode(linux_code: u32) -> u32 {
    call_clever("wayland_evdev_to_fallback_keycode", || {
        let mut output = 0u32;
        let status = unsafe { ffi::wayland_evdev_to_fallback_keycode(linux_code, &raw mut output) };
        (status, output)
    })
}

// ---- Popup ----

pub(crate) fn anchor_and_gravity(side: PopupSide, alignment: PopupAlignment) -> (u32, u32) {
    let anchor_gravity = call_clever("wayland_anchor_and_gravity", || {
        let mut output = MaybeUninit::<ffi::AnchorGravity>::uninit();
        let status = unsafe {
            ffi::wayland_anchor_and_gravity(
                output.as_mut_ptr(),
                u32::from(side as u8),
                u32::from(alignment as u8),
            )
        };
        let value = if status == 0 {
            // SAFETY: Clever initialized `output` on status 0.
            unsafe { output.assume_init() }
        } else {
            ffi::AnchorGravity {
                anchor: 0,
                gravity: 0,
            }
        };
        (status, value)
    });
    (anchor_gravity.anchor, anchor_gravity.gravity)
}

pub(crate) fn constraint_adjustment(side: PopupSide, adjustments: PopupAdjustments) -> u32 {
    call_clever("wayland_constraint_adjustment", || {
        let mut output = 0u32;
        let status = unsafe {
            ffi::wayland_constraint_adjustment(
                u32::from(side as u8),
                u32::from(adjustments.bits()),
                &raw mut output,
            )
        };
        (status, output)
    })
}

pub(crate) fn compute_positioner_spec(
    request: &PopupRequest,
    owner_geometry_origin: [f32; 2],
) -> PositionerSpec {
    let mut input = ffi::PositionerInput {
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
        marginBits: request.margin.to_bits(),
        adjustments: u32::from(request.adjustments.bits()),
        originXBits: owner_geometry_origin[0].to_bits(),
        originYBits: owner_geometry_origin[1].to_bits(),
    };
    let specification = call_clever("wayland_compute_positioner_spec", || {
        let mut output = MaybeUninit::<ffi::PositionerSpecOut>::uninit();
        let status =
            unsafe { ffi::wayland_compute_positioner_spec(output.as_mut_ptr(), &raw mut input) };
        let value = if status == 0 {
            // SAFETY: Clever initialized `output` on status 0.
            unsafe { output.assume_init() }
        } else {
            ffi::PositionerSpecOut {
                contentWidth: 1,
                contentHeight: 1,
                margin: 0,
                anchorX: 0,
                anchorY: 0,
                anchorWidth: 1,
                anchorHeight: 1,
                anchor: 0,
                gravity: 0,
                offsetX: 0,
                offsetY: 0,
                constraintAdjustment: 0,
            }
        };
        (status, value)
    });
    PositionerSpec {
        content_width: specification.contentWidth,
        content_height: specification.contentHeight,
        margin: specification.margin,
        anchor_x: specification.anchorX,
        anchor_y: specification.anchorY,
        anchor_width: specification.anchorWidth,
        anchor_height: specification.anchorHeight,
        anchor: specification.anchor,
        gravity: specification.gravity,
        offset_x: specification.offsetX,
        offset_y: specification.offsetY,
        constraint_adjustment: specification.constraintAdjustment,
    }
}

pub(crate) fn provisional_placement(request: &PopupRequest) -> PopupPlacement {
    let mut input = ffi::ProvisionalInput {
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
    };
    let output = call_clever("wayland_provisional_placement", || {
        let mut raw = MaybeUninit::<ffi::ProvisionalPlacementOut>::uninit();
        let status =
            unsafe { ffi::wayland_provisional_placement(raw.as_mut_ptr(), &raw mut input) };
        let value = if status == 0 {
            // SAFETY: Clever initialized `raw` on status 0.
            unsafe { raw.assume_init() }
        } else {
            ffi::ProvisionalPlacementOut {
                xBits: 0,
                yBits: 0,
                widthBits: 0,
                heightBits: 0,
                side: 0,
            }
        };
        (status, value)
    });
    PopupPlacement {
        bounds: [
            f32::from_bits(output.xBits),
            f32::from_bits(output.yBits),
            f32::from_bits(output.widthBits),
            f32::from_bits(output.heightBits),
        ],
        side: PopupSide::from_u32(output.side).unwrap_or(PopupSide::Below),
    }
}

pub(crate) fn infer_popup_side(request: &PopupRequest, bounds: [f32; 4]) -> PopupSide {
    let mut input = ffi::InferSideInput {
        requestedSide: u32::from(request.side as u8),
        anchorXBits: request.anchor[0].to_bits(),
        anchorYBits: request.anchor[1].to_bits(),
        anchorWidthBits: request.anchor[2].to_bits(),
        anchorHeightBits: request.anchor[3].to_bits(),
        boundsXBits: bounds[0].to_bits(),
        boundsYBits: bounds[1].to_bits(),
        boundsWidthBits: bounds[2].to_bits(),
        boundsHeightBits: bounds[3].to_bits(),
    };
    let side = call_clever("wayland_infer_popup_side", || {
        let mut output = 0u32;
        let status = unsafe { ffi::wayland_infer_popup_side(&raw mut input, &raw mut output) };
        (status, output)
    });
    PopupSide::from_u32(side).unwrap_or(PopupSide::Below)
}

// ---- CSD ----

#[cfg(test)]
pub(crate) fn frame_hit_to_cursor_shape(hit: FrameHit) -> Option<CursorShape> {
    let raw = call_clever("wayland_csd_frame_hit_to_cursor_shape", || {
        let mut output = 0u32;
        let status = unsafe {
            ffi::wayland_csd_frame_hit_to_cursor_shape(u32::from(hit as u8), &raw mut output)
        };
        (status, output)
    });
    if raw == CURSOR_SHAPE_NONE {
        None
    } else {
        CursorShape::from_u32(raw)
    }
}

#[cfg(test)]
pub(crate) fn frame_hit_to_resize_edge(hit: FrameHit) -> Option<u8> {
    let raw = call_clever("wayland_csd_frame_hit_to_resize_edge", || {
        let mut output = 0u32;
        let status = unsafe {
            ffi::wayland_csd_frame_hit_to_resize_edge(u32::from(hit as u8), &raw mut output)
        };
        (status, output)
    });
    if raw == 0 { None } else { Some(raw as u8) }
}

pub(crate) fn validate_resize_edge(edge_flags: u8) -> Option<u32> {
    let raw = call_clever("wayland_csd_validate_resize_edge", || {
        let mut output = 0u32;
        let status = unsafe {
            ffi::wayland_csd_validate_resize_edge(u32::from(edge_flags), &raw mut output)
        };
        (status, output)
    });
    if raw == 0 { None } else { Some(raw) }
}

pub(crate) fn csd_route_pointer_move(
    hit: FrameHit,
    previous_client_side_decoration_cursor: Option<CursorShape>,
) -> Option<Option<CursorShape>> {
    let (has_previous, previous_value) = match previous_client_side_decoration_cursor {
        Some(shape) => (1u32, shape.as_u32()),
        None => (0u32, 0u32),
    };
    let decision = call_clever("wayland_csd_route_pointer_move", || {
        let mut output = MaybeUninit::<ffi::CsdMoveDecision>::uninit();
        let status = unsafe {
            ffi::wayland_csd_route_pointer_move(
                output.as_mut_ptr(),
                u32::from(hit as u8),
                has_previous,
                previous_value,
            )
        };
        let value = if status == 0 {
            // SAFETY: Clever initialized `output` on status 0.
            unsafe { output.assume_init() }
        } else {
            ffi::CsdMoveDecision {
                updateCursor: 0,
                hasCursor: 0,
                cursorShape: 0,
            }
        };
        (status, value)
    });
    if decision.updateCursor == 0 {
        None
    } else if decision.hasCursor == 0 {
        Some(None)
    } else {
        Some(CursorShape::from_u32(decision.cursorShape))
    }
}

pub(crate) fn csd_route_pointer_down(
    hit: FrameHit,
    button: PointerButton,
    click_count: u32,
    window_state: WindowState,
    previous_pressed: FrameHit,
) -> CsdDownResult {
    let decision = call_clever("wayland_csd_route_pointer_down", || {
        let mut output = MaybeUninit::<ffi::CsdDownDecision>::uninit();
        let status = unsafe {
            ffi::wayland_csd_route_pointer_down(
                output.as_mut_ptr(),
                u32::from(hit as u8),
                button as u32,
                click_count,
                u32::from(window_state as u8),
                u32::from(previous_pressed as u8),
            )
        };
        let value = if status == 0 {
            // SAFETY: Clever initialized `output` on status 0.
            unsafe { output.assume_init() }
        } else {
            ffi::CsdDownDecision {
                consumed: 0,
                pressed: 0,
                actionKind: CSD_DOWN_ACTION_NONE,
                actionArgument: 0,
            }
        };
        (status, value)
    });
    let action = match decision.actionKind {
        CSD_DOWN_ACTION_TOGGLE_STATE => {
            CsdDownAction::ToggleState(window_state_from_u32(decision.actionArgument))
        }
        CSD_DOWN_ACTION_BEGIN_DRAG => CsdDownAction::BeginDrag,
        CSD_DOWN_ACTION_BEGIN_RESIZE => CsdDownAction::BeginResize(decision.actionArgument as u8),
        CSD_DOWN_ACTION_SHOW_WINDOW_MENU => CsdDownAction::ShowWindowMenu,
        _ => CsdDownAction::None,
    };
    CsdDownResult {
        consumed: decision.consumed != 0,
        pressed: frame_hit_from_u32(decision.pressed),
        action,
    }
}

pub(crate) fn csd_route_pointer_up(
    hit: FrameHit,
    button: PointerButton,
    window_state: WindowState,
    previous_pressed: FrameHit,
) -> CsdUpResult {
    let decision = call_clever("wayland_csd_route_pointer_up", || {
        let mut output = MaybeUninit::<ffi::CsdUpDecision>::uninit();
        let status = unsafe {
            ffi::wayland_csd_route_pointer_up(
                output.as_mut_ptr(),
                u32::from(hit as u8),
                button as u32,
                u32::from(window_state as u8),
                u32::from(previous_pressed as u8),
            )
        };
        let value = if status == 0 {
            // SAFETY: Clever initialized `output` on status 0.
            unsafe { output.assume_init() }
        } else {
            ffi::CsdUpDecision {
                pressed: 0,
                postAction: WINDOW_ACTION_NONE,
            }
        };
        (status, value)
    });
    let post_action = if decision.postAction == WINDOW_ACTION_NONE {
        None
    } else {
        WindowActionKind::from_u32(decision.postAction)
    };
    CsdUpResult {
        pressed: frame_hit_from_u32(decision.pressed),
        post_action,
    }
}

// ---- IME ----

pub(crate) fn ime_cursor_rect(
    rectangle: TextInputRect,
    popup_offset: [f32; 2],
) -> (i32, i32, i32, i32) {
    let mut input = ffi::ImeCursorRectInput {
        rectangleXBits: rectangle.x.to_bits(),
        rectangleYBits: rectangle.y.to_bits(),
        rectangleWidthBits: rectangle.width.to_bits(),
        rectangleHeightBits: rectangle.height.to_bits(),
        offsetXBits: popup_offset[0].to_bits(),
        offsetYBits: popup_offset[1].to_bits(),
    };
    let output = call_clever("wayland_ime_cursor_rect", || {
        let mut raw = MaybeUninit::<ffi::ImeCursorRectOut>::uninit();
        let status = unsafe { ffi::wayland_ime_cursor_rect(raw.as_mut_ptr(), &raw mut input) };
        let value = if status == 0 {
            // SAFETY: Clever initialized `raw` on status 0.
            unsafe { raw.assume_init() }
        } else {
            ffi::ImeCursorRectOut {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            }
        };
        (status, value)
    });
    (output.x, output.y, output.width, output.height)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn ime_plan_done(
    has_window: bool,
    ime_active: bool,
    serial_matches: bool,
    had_preedit: bool,
    delete_before: u32,
    delete_after: u32,
    has_commit: bool,
    has_preedit: bool,
    preedit_byte_length: u32,
    cursor_begin: i32,
    cursor_end: i32,
) -> ImeDonePlan {
    let mut input = ffi::ImeDoneInput {
        hasWindow: u32::from(has_window),
        imeActive: u32::from(ime_active),
        serialMatches: u32::from(serial_matches),
        hadPreedit: u32::from(had_preedit),
        deleteBefore: delete_before,
        deleteAfter: delete_after,
        hasCommit: u32::from(has_commit),
        hasPreedit: u32::from(has_preedit),
        preeditByteLength: preedit_byte_length,
        cursorBegin: cursor_begin,
        cursorEnd: cursor_end,
    };
    let plan = call_clever("wayland_ime_plan_done", || {
        let mut raw = MaybeUninit::<ffi::ImeDonePlan>::uninit();
        let status = unsafe { ffi::wayland_ime_plan_done(raw.as_mut_ptr(), &raw mut input) };
        let value = if status == 0 {
            // SAFETY: Clever initialized `raw` on status 0.
            unsafe { raw.assume_init() }
        } else {
            ffi::ImeDonePlan {
                clearBeforeDelete: 0,
                deleteBeforeBytes: 0,
                deleteAfterBytes: 0,
                clearBeforeCommit: 0,
                emitCommit: 0,
                emitPreedit: 0,
                cursorStart: 0,
                cursorEnd: 0,
                clearAfter: 0,
                nextHadPreedit: 0,
            }
        };
        (status, value)
    });
    ImeDonePlan {
        clear_before_delete: plan.clearBeforeDelete != 0,
        delete_before_bytes: plan.deleteBeforeBytes,
        delete_after_bytes: plan.deleteAfterBytes,
        clear_before_commit: plan.clearBeforeCommit != 0,
        emit_commit: plan.emitCommit != 0,
        emit_preedit: plan.emitPreedit != 0,
        cursor_start: plan.cursorStart,
        cursor_end: plan.cursorEnd,
        clear_after: plan.clearAfter != 0,
        next_had_preedit: plan.nextHadPreedit != 0,
    }
}

#[cfg(test)]
mod parity_tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::sys::op;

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
    fn csd_clever_constants_and_sentinels_match_rust_and_platform() {
        let csd = parse_clever_u32_consts("clever/src/csd.clvr");

        // Shared FFI sentinels & CSD down-action discriminants with `clever_ffi.rs`
        assert_eq!(csd["CURSOR_SHAPE_NONE"], CURSOR_SHAPE_NONE);
        assert_eq!(csd["WINDOW_ACTION_NONE"], WINDOW_ACTION_NONE);
        assert_exact_prefix(
            &csd,
            "CSD_DOWN_ACTION_",
            &[
                ("CSD_DOWN_ACTION_NONE", CSD_DOWN_ACTION_NONE),
                ("CSD_DOWN_ACTION_TOGGLE_STATE", CSD_DOWN_ACTION_TOGGLE_STATE),
                ("CSD_DOWN_ACTION_BEGIN_DRAG", CSD_DOWN_ACTION_BEGIN_DRAG),
                ("CSD_DOWN_ACTION_BEGIN_RESIZE", CSD_DOWN_ACTION_BEGIN_RESIZE),
                (
                    "CSD_DOWN_ACTION_SHOW_WINDOW_MENU",
                    CSD_DOWN_ACTION_SHOW_WINDOW_MENU,
                ),
            ],
            "csd.clvr CSD_DOWN_ACTION_*",
        );

        // Platform discriminants & `clever_ffi.rs` decoders
        let frame_hits = [
            ("FRAME_HIT_CLIENT", FrameHit::Client),
            ("FRAME_HIT_CAPTION", FrameHit::Caption),
            ("FRAME_HIT_CLOSE", FrameHit::Close),
            ("FRAME_HIT_MAXIMIZE", FrameHit::Maximize),
            ("FRAME_HIT_MINIMIZE", FrameHit::Minimize),
            ("FRAME_HIT_RESIZE_N", FrameHit::ResizeN),
            ("FRAME_HIT_RESIZE_S", FrameHit::ResizeS),
            ("FRAME_HIT_RESIZE_E", FrameHit::ResizeE),
            ("FRAME_HIT_RESIZE_W", FrameHit::ResizeW),
            ("FRAME_HIT_RESIZE_NE", FrameHit::ResizeNe),
            ("FRAME_HIT_RESIZE_NW", FrameHit::ResizeNw),
            ("FRAME_HIT_RESIZE_SE", FrameHit::ResizeSe),
            ("FRAME_HIT_RESIZE_SW", FrameHit::ResizeSw),
        ];
        let expected_frame_hits: Vec<(&str, u32)> = frame_hits
            .iter()
            .map(|&(name, hit)| {
                let code = u32::from(hit as u8);
                assert_eq!(frame_hit_from_u32(code), hit);
                (name, code)
            })
            .collect();
        assert_exact_prefix(
            &csd,
            "FRAME_HIT_",
            &expected_frame_hits,
            "csd.clvr FRAME_HIT_*",
        );

        assert_exact_prefix(
            &csd,
            "CURSOR_SHAPE_",
            &[
                ("CURSOR_SHAPE_NONE", CURSOR_SHAPE_NONE),
                ("CURSOR_SHAPE_RESIZE_N", CursorShape::ResizeN.as_u32()),
                ("CURSOR_SHAPE_RESIZE_S", CursorShape::ResizeS.as_u32()),
                ("CURSOR_SHAPE_RESIZE_E", CursorShape::ResizeE.as_u32()),
                ("CURSOR_SHAPE_RESIZE_W", CursorShape::ResizeW.as_u32()),
                ("CURSOR_SHAPE_RESIZE_NE", CursorShape::ResizeNe.as_u32()),
                ("CURSOR_SHAPE_RESIZE_NW", CursorShape::ResizeNw.as_u32()),
                ("CURSOR_SHAPE_RESIZE_SE", CursorShape::ResizeSe.as_u32()),
                ("CURSOR_SHAPE_RESIZE_SW", CursorShape::ResizeSw.as_u32()),
            ],
            "csd.clvr CURSOR_SHAPE_*",
        );

        assert_exact_prefix(
            &csd,
            "POINTER_BTN_",
            &[
                ("POINTER_BTN_PRIMARY", PointerButton::Primary as u32),
                ("POINTER_BTN_SECONDARY", PointerButton::Secondary as u32),
            ],
            "csd.clvr POINTER_BTN_*",
        );

        for state in [
            WindowState::Normal,
            WindowState::Minimized,
            WindowState::Maximized,
            WindowState::Fullscreen,
        ] {
            assert_eq!(window_state_from_u32(u32::from(state as u8)), state);
        }
        assert_exact_prefix(
            &csd,
            "WINDOW_STATE_",
            &[
                ("WINDOW_STATE_NORMAL", u32::from(WindowState::Normal as u8)),
                (
                    "WINDOW_STATE_MAXIMIZED",
                    u32::from(WindowState::Maximized as u8),
                ),
            ],
            "csd.clvr WINDOW_STATE_*",
        );

        assert_exact_prefix(
            &csd,
            "WINDOW_ACTION_",
            &[
                ("WINDOW_ACTION_NONE", WINDOW_ACTION_NONE),
                ("WINDOW_ACTION_CLOSE", WindowActionKind::Close as u32),
                ("WINDOW_ACTION_MINIMIZE", WindowActionKind::Minimize as u32),
                ("WINDOW_ACTION_MAXIMIZE", WindowActionKind::Maximize as u32),
                ("WINDOW_ACTION_RESTORE", WindowActionKind::Restore as u32),
            ],
            "csd.clvr WINDOW_ACTION_*",
        );

        assert_exact_prefix(
            &csd,
            "XDG_RESIZE_EDGE_",
            &[
                ("XDG_RESIZE_EDGE_NONE", op::XDG_TOPLEVEL_RESIZE_EDGE_NONE),
                ("XDG_RESIZE_EDGE_TOP", op::XDG_TOPLEVEL_RESIZE_EDGE_TOP),
                (
                    "XDG_RESIZE_EDGE_BOTTOM",
                    op::XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM,
                ),
                ("XDG_RESIZE_EDGE_LEFT", op::XDG_TOPLEVEL_RESIZE_EDGE_LEFT),
                (
                    "XDG_RESIZE_EDGE_TOP_LEFT",
                    op::XDG_TOPLEVEL_RESIZE_EDGE_TOP_LEFT,
                ),
                (
                    "XDG_RESIZE_EDGE_BOTTOM_LEFT",
                    op::XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM_LEFT,
                ),
                ("XDG_RESIZE_EDGE_RIGHT", op::XDG_TOPLEVEL_RESIZE_EDGE_RIGHT),
                (
                    "XDG_RESIZE_EDGE_TOP_RIGHT",
                    op::XDG_TOPLEVEL_RESIZE_EDGE_TOP_RIGHT,
                ),
                (
                    "XDG_RESIZE_EDGE_BOTTOM_RIGHT",
                    op::XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM_RIGHT,
                ),
            ],
            "csd.clvr XDG_RESIZE_EDGE_*",
        );
    }

    #[test]
    fn popup_clever_constants_match_platform_and_wayland_sys_op() {
        let popup = parse_clever_u32_consts("clever/src/popup.clvr");

        let sides = [
            ("POPUP_SIDE_BELOW", PopupSide::Below),
            ("POPUP_SIDE_ABOVE", PopupSide::Above),
            ("POPUP_SIDE_LEFT", PopupSide::Left),
            ("POPUP_SIDE_RIGHT", PopupSide::Right),
        ];
        let expected_sides: Vec<(&str, u32)> = sides
            .iter()
            .map(|&(name, side)| {
                let code = side.as_u32();
                assert_eq!(PopupSide::from_u32(code), Some(side));
                (name, code)
            })
            .collect();
        assert_exact_prefix(
            &popup,
            "POPUP_SIDE_",
            &expected_sides,
            "popup.clvr POPUP_SIDE_*",
        );

        assert_exact_prefix(
            &popup,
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
            "popup.clvr POPUP_ALIGN_*",
        );

        assert_exact_prefix(
            &popup,
            "POPUP_ADJ_",
            &[
                ("POPUP_ADJ_FLIP", u32::from(PopupAdjustments::FLIP.bits())),
                ("POPUP_ADJ_SLIDE", u32::from(PopupAdjustments::SLIDE.bits())),
                (
                    "POPUP_ADJ_SHRINK",
                    u32::from(PopupAdjustments::SHRINK.bits()),
                ),
            ],
            "popup.clvr POPUP_ADJ_*",
        );

        assert_exact_prefix(
            &popup,
            "XDG_POSITIONER_ANCHOR_",
            &[
                ("XDG_POSITIONER_ANCHOR_NONE", op::XDG_POSITIONER_ANCHOR_NONE),
                ("XDG_POSITIONER_ANCHOR_TOP", op::XDG_POSITIONER_ANCHOR_TOP),
                (
                    "XDG_POSITIONER_ANCHOR_BOTTOM",
                    op::XDG_POSITIONER_ANCHOR_BOTTOM,
                ),
                ("XDG_POSITIONER_ANCHOR_LEFT", op::XDG_POSITIONER_ANCHOR_LEFT),
                (
                    "XDG_POSITIONER_ANCHOR_RIGHT",
                    op::XDG_POSITIONER_ANCHOR_RIGHT,
                ),
                (
                    "XDG_POSITIONER_ANCHOR_TOP_LEFT",
                    op::XDG_POSITIONER_ANCHOR_TOP_LEFT,
                ),
                (
                    "XDG_POSITIONER_ANCHOR_BOTTOM_LEFT",
                    op::XDG_POSITIONER_ANCHOR_BOTTOM_LEFT,
                ),
                (
                    "XDG_POSITIONER_ANCHOR_TOP_RIGHT",
                    op::XDG_POSITIONER_ANCHOR_TOP_RIGHT,
                ),
                (
                    "XDG_POSITIONER_ANCHOR_BOTTOM_RIGHT",
                    op::XDG_POSITIONER_ANCHOR_BOTTOM_RIGHT,
                ),
            ],
            "popup.clvr XDG_POSITIONER_ANCHOR_*",
        );

        assert_exact_prefix(
            &popup,
            "XDG_POSITIONER_GRAVITY_",
            &[
                (
                    "XDG_POSITIONER_GRAVITY_NONE",
                    op::XDG_POSITIONER_GRAVITY_NONE,
                ),
                ("XDG_POSITIONER_GRAVITY_TOP", op::XDG_POSITIONER_GRAVITY_TOP),
                (
                    "XDG_POSITIONER_GRAVITY_BOTTOM",
                    op::XDG_POSITIONER_GRAVITY_BOTTOM,
                ),
                (
                    "XDG_POSITIONER_GRAVITY_LEFT",
                    op::XDG_POSITIONER_GRAVITY_LEFT,
                ),
                (
                    "XDG_POSITIONER_GRAVITY_RIGHT",
                    op::XDG_POSITIONER_GRAVITY_RIGHT,
                ),
                (
                    "XDG_POSITIONER_GRAVITY_TOP_LEFT",
                    op::XDG_POSITIONER_GRAVITY_TOP_LEFT,
                ),
                (
                    "XDG_POSITIONER_GRAVITY_BOTTOM_LEFT",
                    op::XDG_POSITIONER_GRAVITY_BOTTOM_LEFT,
                ),
                (
                    "XDG_POSITIONER_GRAVITY_TOP_RIGHT",
                    op::XDG_POSITIONER_GRAVITY_TOP_RIGHT,
                ),
                (
                    "XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT",
                    op::XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT,
                ),
            ],
            "popup.clvr XDG_POSITIONER_GRAVITY_*",
        );

        assert_exact_prefix(
            &popup,
            "XDG_POSITIONER_CA_",
            &[
                ("XDG_POSITIONER_CA_NONE", op::XDG_POSITIONER_CA_NONE),
                ("XDG_POSITIONER_CA_SLIDE_X", op::XDG_POSITIONER_CA_SLIDE_X),
                ("XDG_POSITIONER_CA_SLIDE_Y", op::XDG_POSITIONER_CA_SLIDE_Y),
                ("XDG_POSITIONER_CA_FLIP_X", op::XDG_POSITIONER_CA_FLIP_X),
                ("XDG_POSITIONER_CA_FLIP_Y", op::XDG_POSITIONER_CA_FLIP_Y),
                ("XDG_POSITIONER_CA_RESIZE_X", op::XDG_POSITIONER_CA_RESIZE_X),
                ("XDG_POSITIONER_CA_RESIZE_Y", op::XDG_POSITIONER_CA_RESIZE_Y),
            ],
            "popup.clvr XDG_POSITIONER_CA_*",
        );
    }
}
