//! Android safe-area, display cutout, system bars, IME soft-keyboard, multi-window / foldable
//! posture geometry, and IME-aware popup placement engine.

use cuju_platform::{PopupAdjustments, PopupAlignment, PopupPlacement, PopupRequest, PopupSide};

/// Minimum logical-pixel breathing room between a popup and the screen edge when safe-area
/// insets are zero (matches Android system menu edge padding).
pub const ANDROID_POPUP_SCREEN_EDGE_GAP: f32 = 8.0;

/// Edge insets in logical pixels (density-independent `dp`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DisplayInsets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl DisplayInsets {
    pub const ZERO: Self = Self {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Converts physical-pixel insets into logical `dp` insets using `scale`.
    pub fn from_physical(left: i32, top: i32, right: i32, bottom: i32, scale: f32) -> Self {
        let effective_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        Self {
            left: (left.max(0) as f32) / effective_scale,
            top: (top.max(0) as f32) / effective_scale,
            right: (right.max(0) as f32) / effective_scale,
            bottom: (bottom.max(0) as f32) / effective_scale,
        }
    }

    /// Component-wise maximum of two inset rectangles, clamping non-finite or negative values to 0.
    pub fn max(self, other: Self) -> Self {
        Self {
            left: sanitize_inset(self.left).max(sanitize_inset(other.left)),
            top: sanitize_inset(self.top).max(sanitize_inset(other.top)),
            right: sanitize_inset(self.right).max(sanitize_inset(other.right)),
            bottom: sanitize_inset(self.bottom).max(sanitize_inset(other.bottom)),
        }
    }

    /// Returns `true` when all four edges are zero.
    pub fn is_zero(self) -> bool {
        self.left <= 0.0 && self.top <= 0.0 && self.right <= 0.0 && self.bottom <= 0.0
    }
}

/// Multi-window presentation mode reported by `Activity.isInMultiWindowMode()` / `isInPictureInPictureMode()`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MultiWindowMode {
    #[default]
    Fullscreen,
    SplitScreen,
    Freeform,
    PictureInPicture,
}

/// Foldable device hinge / posture geometry in logical window coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FoldPosture {
    #[default]
    Flat,
    /// Half-opened horizontal hinge (tabletop mode): hinge band `[x, y, width, height]`.
    Tabletop { hinge_bounds: [f32; 4] },
    /// Half-opened vertical hinge (book mode): hinge band `[x, y, width, height]`.
    Book { hinge_bounds: [f32; 4] },
}

/// Aggregated Android `WindowInsets` + multi-window + foldable posture state for a window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowInsetsState {
    /// Status bar + navigation bar insets (logical px).
    pub system_bars: DisplayInsets,
    /// Display cutout / notch / punch-hole insets (logical px).
    pub display_cutout: DisplayInsets,
    /// Active soft-keyboard (IME) insets (logical px).
    pub ime: DisplayInsets,
    /// System back/edge gesture insets (logical px).
    pub system_gestures: DisplayInsets,
    /// Whether the soft keyboard is currently visible.
    pub ime_visible: bool,
    /// Active multi-window mode.
    pub window_mode: MultiWindowMode,
    /// Active foldable posture.
    pub fold_posture: FoldPosture,
}

impl WindowInsetsState {
    /// Combined safe-area insets (union of system bars and display cutout).
    pub fn safe_area(&self) -> DisplayInsets {
        self.system_bars.max(self.display_cutout)
    }

    /// Active IME inset (zeroed if `!ime_visible`).
    pub fn active_ime(&self) -> DisplayInsets {
        if self.ime_visible {
            self.ime
        } else {
            DisplayInsets::ZERO
        }
    }

    /// Combined insets excluding both safe area and active IME soft keyboard.
    pub fn usable_insets(&self) -> DisplayInsets {
        self.safe_area().max(self.active_ime())
    }
}

/// Usable logical viewport rectangle inside a window after applying insets and fold bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UsableViewport {
    /// Logical `[x, y, width, height]` inside safe area & above IME.
    pub bounds: [f32; 4],
    /// Optional primary sub-pane when in `Tabletop` or `Book` posture (e.g., upper/left pane).
    pub primary_fold_pane: Option<[f32; 4]>,
    /// Optional secondary sub-pane when in `Tabletop` or `Book` posture (e.g., lower/right pane).
    pub secondary_fold_pane: Option<[f32; 4]>,
}

/// Computes the usable logical viewport for a window of size `(window_width, window_height)` given `insets`.
///
/// Accounts for system bars, display cutout, active IME soft keyboard, multi-window mode (clamping
/// cleanly even on narrow split-screen/PiP windows), and foldable hinge splits.
pub fn compute_usable_viewport(
    window_width: f32,
    window_height: f32,
    insets: &WindowInsetsState,
) -> UsableViewport {
    let width = sanitize_inset(window_width);
    let height = sanitize_inset(window_height);
    let effective_insets = insets.usable_insets();

    let origin_x = effective_insets.left.min(width);
    let origin_y = effective_insets.top.min(height);
    let usable_width = (width - effective_insets.left - effective_insets.right).max(0.0);
    let usable_height = (height - effective_insets.top - effective_insets.bottom).max(0.0);
    let bounds = [origin_x, origin_y, usable_width, usable_height];

    let (primary_fold_pane, secondary_fold_pane) = match insets.fold_posture {
        FoldPosture::Flat => (None, None),
        FoldPosture::Tabletop { hinge_bounds } => {
            let hinge_top =
                sanitize_inset(hinge_bounds[1]).clamp(origin_y, origin_y + usable_height);
            let hinge_bottom = (sanitize_inset(hinge_bounds[1]) + sanitize_inset(hinge_bounds[3]))
                .clamp(hinge_top, origin_y + usable_height);
            let top_height = (hinge_top - origin_y).max(0.0);
            let bottom_height = ((origin_y + usable_height) - hinge_bottom).max(0.0);
            let primary =
                (top_height > 0.0).then_some([origin_x, origin_y, usable_width, top_height]);
            let secondary = (bottom_height > 0.0).then_some([
                origin_x,
                hinge_bottom,
                usable_width,
                bottom_height,
            ]);
            (primary, secondary)
        }
        FoldPosture::Book { hinge_bounds } => {
            let hinge_left =
                sanitize_inset(hinge_bounds[0]).clamp(origin_x, origin_x + usable_width);
            let hinge_right = (sanitize_inset(hinge_bounds[0]) + sanitize_inset(hinge_bounds[2]))
                .clamp(hinge_left, origin_x + usable_width);
            let left_width = (hinge_left - origin_x).max(0.0);
            let right_width = ((origin_x + usable_width) - hinge_right).max(0.0);
            let primary =
                (left_width > 0.0).then_some([origin_x, origin_y, left_width, usable_height]);
            let secondary =
                (right_width > 0.0).then_some([hinge_right, origin_y, right_width, usable_height]);
            (primary, secondary)
        }
    };

    UsableViewport {
        bounds,
        primary_fold_pane,
        secondary_fold_pane,
    }
}

/// Resolved Android popup surface frame in physical pixels plus content placement in owner logical coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AndroidPopupGeometry {
    /// Physical surface frame `[x_pixels, y_pixels, width_pixels, height_pixels]` in root window pixels (includes margin).
    pub surface_frame_pixels: [i32; 4],
    /// Content placement `[x, y, width, height]` + final side relative to owner logical coordinates.
    pub placement: PopupPlacement,
    /// Work-area bounds `[x, y, width, height]` in root logical coordinates used to constrain the popup.
    pub work_area: [f32; 4],
}

/// Places a popup inside the root window's safe area and strictly above the active IME soft keyboard.
///
/// Applies [`PopupAdjustments::FLIP`], [`PopupAdjustments::SLIDE`], and [`PopupAdjustments::SHRINK`]
/// in order so popups never slide beneath system bars, display cutouts, or the on-screen keyboard,
/// and snaps the popup surface frame onto the device pixel grid.
pub fn compute_android_popup_placement(
    request: &PopupRequest,
    owner_origin: [f32; 2],
    root_logical_size: [f32; 2],
    scale: f32,
    insets: &WindowInsetsState,
) -> AndroidPopupGeometry {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let root_width = sanitize_inset(root_logical_size[0]);
    let root_height = sanitize_inset(root_logical_size[1]);

    // Work area: inside safe area, strictly above active IME keyboard, and with a minimum edge gap.
    let usable = insets.usable_insets();
    let edge_gap = match insets.window_mode {
        MultiWindowMode::PictureInPicture => 2.0,
        _ => ANDROID_POPUP_SCREEN_EDGE_GAP,
    };
    let work_left = usable.left.max(edge_gap).min(root_width);
    let work_top = usable.top.max(edge_gap).min(root_height);
    let work_right_inset = usable.right.max(edge_gap);
    let work_bottom_inset = usable.bottom.max(edge_gap);
    let work_width = (root_width - work_left - work_right_inset).max(0.0);
    let work_height = (root_height - work_top - work_bottom_inset).max(0.0);
    let work_right = work_left + work_width;
    let work_bottom = work_top + work_height;

    let anchor_x = owner_origin[0] + request.anchor[0];
    let anchor_y = owner_origin[1] + request.anchor[1];
    let anchor_width = sanitize_inset(request.anchor[2]);
    let anchor_height = sanitize_inset(request.anchor[3]);

    let requested_width = sanitize_inset(request.size[0]).max(1.0);
    let requested_height = sanitize_inset(request.size[1]).max(1.0);
    let gap = sanitize_inset(request.gap);
    let offset_x = if request.offset[0].is_finite() {
        request.offset[0]
    } else {
        0.0
    };
    let offset_y = if request.offset[1].is_finite() {
        request.offset[1]
    } else {
        0.0
    };

    let candidate_position = |side: PopupSide| -> (f32, f32) {
        match side {
            PopupSide::Below => {
                let candidate_x =
                    align_along_axis(anchor_x, anchor_width, requested_width, request.alignment)
                        + offset_x;
                let candidate_y = anchor_y + anchor_height + gap + offset_y;
                (candidate_x, candidate_y)
            }
            PopupSide::Above => {
                let candidate_x =
                    align_along_axis(anchor_x, anchor_width, requested_width, request.alignment)
                        + offset_x;
                let candidate_y = anchor_y - gap - requested_height - offset_y;
                (candidate_x, candidate_y)
            }
            PopupSide::Right => {
                let candidate_x = anchor_x + anchor_width + gap + offset_x;
                let candidate_y =
                    align_along_axis(anchor_y, anchor_height, requested_height, request.alignment)
                        + offset_y;
                (candidate_x, candidate_y)
            }
            PopupSide::Left => {
                let candidate_x = anchor_x - gap - requested_width - offset_x;
                let candidate_y =
                    align_along_axis(anchor_y, anchor_height, requested_height, request.alignment)
                        + offset_y;
                (candidate_x, candidate_y)
            }
        }
    };

    let mut chosen_side = request.side;
    let (mut popup_x, mut popup_y) = candidate_position(chosen_side);
    let mut popup_width = requested_width;
    let mut popup_height = requested_height;

    // 1. FLIP along the primary axis when the requested side overflows the work area (e.g. IME).
    if request.adjustments.contains(PopupAdjustments::FLIP) {
        let flipped_side = opposite_side(chosen_side);
        let (flipped_x, flipped_y) = candidate_position(flipped_side);
        let primary_overflow = |side: PopupSide, candidate_x: f32, candidate_y: f32| -> f32 {
            match side {
                PopupSide::Below => {
                    (candidate_y + popup_height - work_bottom).max(0.0)
                        + (work_top - candidate_y).max(0.0)
                }
                PopupSide::Above => {
                    (work_top - candidate_y).max(0.0)
                        + (candidate_y + popup_height - work_bottom).max(0.0)
                }
                PopupSide::Right => {
                    (candidate_x + popup_width - work_right).max(0.0)
                        + (work_left - candidate_x).max(0.0)
                }
                PopupSide::Left => {
                    (work_left - candidate_x).max(0.0)
                        + (candidate_x + popup_width - work_right).max(0.0)
                }
            }
        };
        let current_overflow = primary_overflow(chosen_side, popup_x, popup_y);
        if current_overflow > 0.0 {
            let flipped_overflow = primary_overflow(flipped_side, flipped_x, flipped_y);
            if flipped_overflow < current_overflow {
                chosen_side = flipped_side;
                popup_x = flipped_x;
                popup_y = flipped_y;
            }
        }
    }

    // 2. SLIDE into the work area (and strictly above the IME keyboard).
    if request.adjustments.contains(PopupAdjustments::SLIDE) {
        if work_width > 0.0 {
            if popup_x + popup_width > work_right {
                popup_x = work_right - popup_width;
            }
            if popup_x < work_left {
                popup_x = work_left;
            }
        }
        if work_height > 0.0 {
            if popup_y + popup_height > work_bottom {
                popup_y = work_bottom - popup_height;
            }
            if popup_y < work_top {
                popup_y = work_top;
            }
        }
    }

    // 3. SHRINK if the popup is still taller or wider than the usable work area.
    if request.adjustments.contains(PopupAdjustments::SHRINK) {
        if work_width > 0.0 {
            if popup_x < work_left {
                let trim = work_left - popup_x;
                popup_x = work_left;
                popup_width = (popup_width - trim).max(1.0);
            }
            if popup_x + popup_width > work_right {
                popup_width = (work_right - popup_x).max(1.0);
            }
        }
        if work_height > 0.0 {
            if popup_y < work_top {
                let trim = work_top - popup_y;
                popup_y = work_top;
                popup_height = (popup_height - trim).max(1.0);
            }
            if popup_y + popup_height > work_bottom {
                popup_height = (work_bottom - popup_y).max(1.0);
            }
        }
    }

    // Snap the surface frame (content + shadow margin) to device pixels.
    let margin = sanitize_inset(request.margin);
    let pixel_left = ((popup_x - margin) * scale).round() as i32;
    let pixel_top = ((popup_y - margin) * scale).round() as i32;
    let pixel_right = ((popup_x + popup_width + margin) * scale).round() as i32;
    let pixel_bottom = ((popup_y + popup_height + margin) * scale).round() as i32;
    let frame_width = (pixel_right - pixel_left).max(1);
    let frame_height = (pixel_bottom - pixel_top).max(1);

    let snapped_x = (pixel_left as f32) / scale + margin;
    let snapped_y = (pixel_top as f32) / scale + margin;

    AndroidPopupGeometry {
        surface_frame_pixels: [pixel_left, pixel_top, frame_width, frame_height],
        placement: PopupPlacement {
            bounds: [
                snapped_x - owner_origin[0],
                snapped_y - owner_origin[1],
                popup_width,
                popup_height,
            ],
            side: chosen_side,
        },
        work_area: [work_left, work_top, work_width, work_height],
    }
}

/// Checks whether a touch at `(x_pixels, y_pixels)` inside a popup surface falls within the interactive
/// content region (excluding the outer shadow margin, which passes touches through to views below).
pub fn popup_takes_touch(
    x_pixels: f32,
    y_pixels: f32,
    frame_width_pixels: i32,
    frame_height_pixels: i32,
    margin_logical: f32,
    scale: f32,
) -> bool {
    let margin_pixels = sanitize_inset(margin_logical) * if scale > 0.0 { scale } else { 1.0 };
    x_pixels >= margin_pixels
        && y_pixels >= margin_pixels
        && x_pixels < (frame_width_pixels as f32) - margin_pixels
        && y_pixels < (frame_height_pixels as f32) - margin_pixels
}

#[inline]
fn sanitize_inset(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

#[inline]
fn align_along_axis(
    anchor_start: f32,
    anchor_length: f32,
    popup_length: f32,
    alignment: PopupAlignment,
) -> f32 {
    match alignment {
        PopupAlignment::Leading => anchor_start,
        PopupAlignment::Center => anchor_start + (anchor_length - popup_length) * 0.5,
        PopupAlignment::Trailing => anchor_start + anchor_length - popup_length,
    }
}

#[inline]
const fn opposite_side(side: PopupSide) -> PopupSide {
    match side {
        PopupSide::Below => PopupSide::Above,
        PopupSide::Above => PopupSide::Below,
        PopupSide::Left => PopupSide::Right,
        PopupSide::Right => PopupSide::Left,
    }
}
