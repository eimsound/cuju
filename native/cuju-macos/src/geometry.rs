//! AppKit bottom-left ↔ Cuju top-left coordinate geometry, Retina scale snapping, popup placement,
//! and Custom Title Bar Traffic Light (`TrafficLightLayout`) placement & hit testing.

use cuju_platform::{
    FrameHit, PopupAdjustments, PopupAlignment, PopupPlacement, PopupRequest, PopupSide,
    SurfaceSize, TextInputRect,
};

use crate::abi::{CGFloat, CGPoint, CGRect, CGSize};

/// Clamps an AppKit `backingScaleFactor` to a finite positive scale factor.
pub fn clamp_scale_factor(scale: f64) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        (scale as f32).clamp(0.5, 8.0)
    } else {
        1.0
    }
}

/// Converts logical point dimensions and a Retina scale factor into physical device pixels.
pub fn logical_to_physical_size(
    logical_width: f64,
    logical_height: f64,
    scale: f32,
) -> SurfaceSize {
    let scale_f64 = f64::from(if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    });
    let width = (logical_width.max(0.0) * scale_f64)
        .round()
        .clamp(0.0, u32::MAX as f64) as u32;
    let height = (logical_height.max(0.0) * scale_f64)
        .round()
        .clamp(0.0, u32::MAX as f64) as u32;
    SurfaceSize { width, height }
}

/// Snaps a logical coordinate to the nearest physical device pixel boundary for `scale`.
pub fn snap_to_device_pixel(coordinate: f64, scale: f32) -> f64 {
    let scale_f64 = f64::from(if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    });
    (coordinate * scale_f64).round() / scale_f64
}

/// Flips a point's Y coordinate between AppKit's bottom-left origin and Cuju's top-left origin.
pub fn flip_point_y(x: f64, y: f64, container_height: f64) -> CGPoint {
    CGPoint::new(x, container_height - y)
}

/// Converts an AppKit bottom-left `CGRect` inside a container of `container_height` to a Cuju
/// top-left `[x, y, width, height]` rectangle.
pub fn appkit_rect_to_top_left(rectangle: CGRect, container_height: f64) -> [f32; 4] {
    [
        rectangle.origin.x as f32,
        (container_height - (rectangle.origin.y + rectangle.size.height)) as f32,
        rectangle.size.width as f32,
        rectangle.size.height as f32,
    ]
}

/// Converts a Cuju top-left `[x, y, width, height]` rectangle inside a container of
/// `container_height` into an AppKit bottom-left `CGRect`.
pub fn top_left_rect_to_appkit(rectangle: [f32; 4], container_height: f64) -> CGRect {
    let x = f64::from(rectangle[0]);
    let y = f64::from(rectangle[1]);
    let width = f64::from(rectangle[2]);
    let height = f64::from(rectangle[3]);
    CGRect::new(x, container_height - y - height, width, height)
}

/// Converts an AppKit global screen `CGRect` (origin at bottom-left of primary screen) into
/// top-down global screen coordinates (origin at top-left of primary screen).
pub fn screen_rect_to_top_left(screen_rectangle: CGRect, primary_screen_height: f64) -> [f32; 4] {
    appkit_rect_to_top_left(screen_rectangle, primary_screen_height)
}

/// Converts a top-down global screen rectangle into an AppKit global screen `CGRect`.
pub fn top_left_rect_to_screen(rectangle: [f32; 4], primary_screen_height: f64) -> CGRect {
    top_left_rect_to_appkit(rectangle, primary_screen_height)
}

/// Converts a Cuju logical IME caret rectangle (`TextInputRect`) into an AppKit view `CGRect`
/// (bottom-left origin) suitable for `firstRectForCharacterRange:actualRange:`.
pub fn caret_rect_to_appkit(caret: TextInputRect, view_height: f64) -> CGRect {
    top_left_rect_to_appkit(
        [
            caret.x,
            caret.y,
            caret.width.max(1.0),
            caret.height.max(1.0),
        ],
        view_height,
    )
}

/// Resolved macOS popup screen geometry and owner-relative [`PopupPlacement`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedPopupGeometry {
    /// Global AppKit screen frame (bottom-left origin, including `request.margin` on all sides).
    pub screen_frame: CGRect,
    /// Owner-relative logical content bounds and final resolved side.
    pub placement: PopupPlacement,
}

/// Computes popup placement in top-down screen coordinates with flip, slide, and shrink
/// adjustments against `work_area` (`NSScreen.visibleFrame` in top-down points), and returns
/// both the owner-relative [`PopupPlacement`] and the AppKit bottom-left screen `CGRect`.
pub fn resolve_popup_placement(
    request: &PopupRequest,
    owner_content_top_left: [f32; 4],
    work_area_top_left: [f32; 4],
    primary_screen_height: f64,
) -> ResolvedPopupGeometry {
    let origin_x = owner_content_top_left[0];
    let origin_y = owner_content_top_left[1];
    let anchor = [
        origin_x + request.anchor[0],
        origin_y + request.anchor[1],
        request.anchor[2].max(0.0),
        request.anchor[3].max(0.0),
    ];

    let work_left = work_area_top_left[0];
    let work_top = work_area_top_left[1];
    let work_width = work_area_top_left[2].max(1.0);
    let work_height = work_area_top_left[3].max(1.0);
    let work_right = work_left + work_width;
    let work_bottom = work_top + work_height;

    let mut width = request.size[0].max(1.0).ceil();
    let mut height = request.size[1].max(1.0).ceil();
    let gap = request.gap;
    let offset_x = request.offset[0];
    let offset_y = request.offset[1];
    let can_flip = request.adjustments.contains(PopupAdjustments::FLIP);
    let can_slide = request.adjustments.contains(PopupAdjustments::SLIDE);
    let can_shrink = request.adjustments.contains(PopupAdjustments::SHRINK);

    let place_on_side = |side: PopupSide, popup_width: f32, popup_height: f32| -> (f32, f32) {
        let align_axis = |anchor_start: f32, anchor_length: f32, popup_length: f32| -> f32 {
            match request.alignment {
                PopupAlignment::Leading => anchor_start,
                PopupAlignment::Center => anchor_start + (anchor_length - popup_length) * 0.5,
                PopupAlignment::Trailing => anchor_start + anchor_length - popup_length,
            }
        };
        match side {
            PopupSide::Below => (
                align_axis(anchor[0], anchor[2], popup_width) + offset_x,
                anchor[1] + anchor[3] + gap + offset_y,
            ),
            PopupSide::Above => (
                align_axis(anchor[0], anchor[2], popup_width) + offset_x,
                anchor[1] - gap - popup_height + offset_y,
            ),
            PopupSide::Right => (
                anchor[0] + anchor[2] + gap + offset_x,
                align_axis(anchor[1], anchor[3], popup_height) + offset_y,
            ),
            PopupSide::Left => (
                anchor[0] - gap - popup_width + offset_x,
                align_axis(anchor[1], anchor[3], popup_height) + offset_y,
            ),
        }
    };

    let opposite = |side: PopupSide| -> PopupSide {
        match side {
            PopupSide::Below => PopupSide::Above,
            PopupSide::Above => PopupSide::Below,
            PopupSide::Left => PopupSide::Right,
            PopupSide::Right => PopupSide::Left,
        }
    };

    let primary_overflow =
        |side: PopupSide, x: f32, y: f32, popup_width: f32, popup_height: f32| -> f32 {
            match side {
                PopupSide::Below => (y + popup_height - work_bottom).max(0.0),
                PopupSide::Above => (work_top - y).max(0.0),
                PopupSide::Right => (x + popup_width - work_right).max(0.0),
                PopupSide::Left => (work_left - x).max(0.0),
            }
        };

    let mut side = request.side;
    let (mut x, mut y) = place_on_side(side, width, height);

    if can_flip {
        let original_overflow = primary_overflow(side, x, y, width, height);
        if original_overflow > 0.0 {
            let alternate_side = opposite(side);
            let (alternate_x, alternate_y) = place_on_side(alternate_side, width, height);
            let alternate_overflow =
                primary_overflow(alternate_side, alternate_x, alternate_y, width, height);
            if alternate_overflow < original_overflow {
                side = alternate_side;
                x = alternate_x;
                y = alternate_y;
            }
        }
    }

    if can_slide {
        if x + width > work_right {
            x = work_right - width;
        }
        if x < work_left {
            x = work_left;
        }
        if y + height > work_bottom {
            y = work_bottom - height;
        }
        if y < work_top {
            y = work_top;
        }
    }

    if can_shrink {
        if x < work_left {
            let cut = work_left - x;
            x = work_left;
            width = (width - cut).max(1.0);
        }
        if x + width > work_right {
            width = (work_right - x).max(1.0);
        }
        if y < work_top {
            let cut = work_top - y;
            y = work_top;
            height = (height - cut).max(1.0);
        }
        if y + height > work_bottom {
            height = (work_bottom - y).max(1.0);
        }
    }

    // AppKit keeps window frames in whole points.
    x = x.round();
    y = y.round();
    width = width.ceil().max(1.0);
    height = height.ceil().max(1.0);

    let margin = request.margin.max(0.0).round();
    let frame_top_left = [
        x - margin,
        y - margin,
        width + 2.0 * margin,
        height + 2.0 * margin,
    ];
    let screen_frame = top_left_rect_to_screen(frame_top_left, primary_screen_height);
    let placement = PopupPlacement {
        bounds: [x - origin_x, y - origin_y, width, height],
        side,
    };

    ResolvedPopupGeometry {
        screen_frame,
        placement,
    }
}

/// Custom title bar traffic light (Close / Miniaturize / Zoom) layout calculator.
///
/// Mirrors AppKit's titlebar container mechanics:
/// - Default button distances from the window's leading edge (left in LTR, right in RTL
///   `windowTitlebarLayoutDirection`) and top edge are measured once before the first move.
/// - Moving the traffic lights by `offset = [dx, dy]` preserves AppKit's inter-button spacing
///   and extends the titlebar container height by `max(0, dy)` so moved buttons remain inside
///   the container's hit-testable bounds.
/// - Exposes the `SystemTitleBarControls` exclusion rectangle and titlebar hit-test guard so
///   traffic-light clicks are never swallowed by `FrameHit::Caption` drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficLightLayout {
    /// Distance of each button (0 = Close, 1 = Miniaturize, 2 = Zoom) from its leading edge.
    pub from_edge: [CGFloat; 3],
    /// Distance of each button's top edge from the window's top edge.
    pub from_top: [CGFloat; 3],
    /// AppKit's default titlebar container height before any vertical offset.
    pub default_container_height: CGFloat,
    /// `true` when `windowTitlebarLayoutDirection == NSUserInterfaceLayoutDirectionRightToLeft`.
    pub rtl: bool,
    /// Configured custom titlebar offset `[inward_dx, downward_dy]` in logical points.
    pub offset: [CGFloat; 2],
}

impl TrafficLightLayout {
    /// Default macOS traffic light button diameter in logical points.
    pub const DEFAULT_BUTTON_SIZE: CGSize = CGSize::new(12.0, 12.0);
    /// Minimum point delta before re-applying button/container frames during `keep_buttons`.
    pub const RELAYOUT_EPSILON: CGFloat = 0.5;

    /// Measures a [`TrafficLightLayout`] from AppKit's default button frames (in AppKit
    /// bottom-left window coordinates), default titlebar container height, window size, and
    /// layout direction. Returns `None` if any button has non-positive width (not laid out yet).
    pub fn from_default_frames(
        button_frames: [CGRect; 3],
        default_container_height: CGFloat,
        window_size: CGSize,
        rtl: bool,
    ) -> Option<Self> {
        let mut from_edge = [0.0; 3];
        let mut from_top = [0.0; 3];
        for index in 0..3 {
            let frame = button_frames[index];
            if frame.size.width <= 0.0 || frame.size.height <= 0.0 {
                return None;
            }
            from_edge[index] = if rtl {
                window_size.width - (frame.origin.x + frame.size.width)
            } else {
                frame.origin.x
            };
            from_top[index] = window_size.height - (frame.origin.y + frame.size.height);
        }
        Some(Self {
            from_edge,
            from_top,
            default_container_height: default_container_height.max(0.0),
            rtl,
            offset: [0.0, 0.0],
        })
    }

    /// Updates the desired inward/downward traffic-light offset `[offset_x, offset_y]`.
    pub fn set_offset(&mut self, offset_x: CGFloat, offset_y: CGFloat) {
        self.offset = [offset_x, offset_y];
    }

    /// Returns the extended titlebar container height needed so vertically offset buttons stay
    /// inside the container and continue receiving AppKit mouse events.
    pub fn extended_container_height(&self) -> CGFloat {
        self.default_container_height + self.offset[1].max(0.0)
    }

    /// Computes the resized container frame in its superview, keeping its top edge pinned to the
    /// top of the window whether the superview is flipped or unflipped.
    pub fn container_frame_in_parent(
        &self,
        current_container: CGRect,
        parent_is_flipped: bool,
    ) -> CGRect {
        let height = self.extended_container_height();
        let y = if parent_is_flipped {
            current_container.origin.y
        } else {
            current_container.origin.y + current_container.size.height - height
        };
        CGRect::new(
            current_container.origin.x,
            y,
            current_container.size.width,
            height,
        )
    }

    /// Computes button `index` (`0` = Close, `1` = Miniaturize, `2` = Zoom) frame in AppKit
    /// bottom-left window coordinates.
    pub fn button_frame_in_window(
        &self,
        index: usize,
        button_size: CGSize,
        window_size: CGSize,
    ) -> CGRect {
        let clamped_index = index.min(2);
        let inward = self.from_edge[clamped_index] + self.offset[0];
        let x = if self.rtl {
            window_size.width - inward - button_size.width
        } else {
            inward
        };
        let y = window_size.height
            - (self.from_top[clamped_index] + self.offset[1])
            - button_size.height;
        CGRect::new(x, y, button_size.width, button_size.height)
    }

    /// Computes button `index` frame in Cuju top-left logical window coordinates `[x, y, w, h]`.
    pub fn button_frame_top_left(
        &self,
        index: usize,
        button_size: CGSize,
        window_size: CGSize,
    ) -> [f32; 4] {
        let appkit = self.button_frame_in_window(index, button_size, window_size);
        appkit_rect_to_top_left(appkit, window_size.height)
    }

    /// Returns `true` when AppKit has reset the close button or titlebar container height and
    /// `keep_buttons` should reapply the custom frames.
    pub fn needs_relayout(
        &self,
        current_close_frame: CGRect,
        current_container_height: CGFloat,
        window_size: CGSize,
    ) -> bool {
        let wanted = self.button_frame_in_window(0, current_close_frame.size, window_size);
        (current_close_frame.origin.x - wanted.origin.x).abs() >= Self::RELAYOUT_EPSILON
            || (current_close_frame.origin.y - wanted.origin.y).abs() >= Self::RELAYOUT_EPSILON
            || (current_container_height - self.extended_container_height()).abs()
                >= Self::RELAYOUT_EPSILON
    }

    /// Computes the union bounding box `[x, y, width, height]` in Cuju top-left logical
    /// coordinates reserved for `SystemTitleBarControls` (the 3 traffic lights).
    pub fn system_controls_exclusion_rect(
        &self,
        button_sizes: [CGSize; 3],
        window_size: CGSize,
    ) -> [f32; 4] {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        for (index, size) in button_sizes.iter().enumerate() {
            let rectangle = self.button_frame_top_left(index, *size, window_size);
            min_x = min_x.min(rectangle[0]);
            min_y = min_y.min(rectangle[1]);
            max_x = max_x.max(rectangle[0] + rectangle[2]);
            max_y = max_y.max(rectangle[1] + rectangle[3]);
        }

        if !min_x.is_finite() || max_x <= min_x || max_y <= min_y {
            return [0.0; 4];
        }
        [min_x, min_y, max_x - min_x, max_y - min_y]
    }

    /// Resolves custom titlebar hit testing so traffic-light clicks are NEVER swallowed by
    /// `FrameHit::Caption` drag handling.
    pub fn hit_test_titlebar(
        &self,
        point_top_left: [f32; 2],
        button_sizes: [CGSize; 3],
        window_size: CGSize,
        client_hit: FrameHit,
    ) -> FrameHit {
        const BUTTON_HITS: [FrameHit; 3] =
            [FrameHit::Close, FrameHit::Minimize, FrameHit::Maximize];
        let [point_x, point_y] = point_top_left;
        for (index, &hit) in BUTTON_HITS.iter().enumerate() {
            let rectangle = self.button_frame_top_left(index, button_sizes[index], window_size);
            if point_x >= rectangle[0]
                && point_x < rectangle[0] + rectangle[2]
                && point_y >= rectangle[1]
                && point_y < rectangle[1] + rectangle[3]
            {
                return hit;
            }
        }
        client_hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn y_flip_roundtrip_and_retina_snapping() {
        let container_height = 600.0;
        let top_left = [20.0f32, 30.0, 140.0, 50.0];
        let appkit = top_left_rect_to_appkit(top_left, container_height);
        assert_eq!(appkit, CGRect::new(20.0, 520.0, 140.0, 50.0));
        assert_eq!(appkit_rect_to_top_left(appkit, container_height), top_left);

        let point = flip_point_y(12.5, 40.0, container_height);
        assert_eq!(point, CGPoint::new(12.5, 560.0));

        let caret = TextInputRect {
            enabled: true,
            x: 100.0,
            y: 80.0,
            width: 2.0,
            height: 18.0,
        };
        assert_eq!(
            caret_rect_to_appkit(caret, container_height),
            CGRect::new(100.0, 502.0, 2.0, 18.0)
        );

        assert_eq!(
            logical_to_physical_size(800.0, 600.0, 2.0),
            SurfaceSize {
                width: 1600,
                height: 1200
            }
        );
        assert!((snap_to_device_pixel(10.3, 2.0) - 10.5).abs() < 1e-9);
        assert_eq!(clamp_scale_factor(f64::NAN), 1.0);
        assert_eq!(clamp_scale_factor(2.0), 2.0);
    }

    #[test]
    fn popup_placement_flips_slides_and_converts_to_appkit_screen() {
        let owner = [100.0, 100.0, 800.0, 600.0];
        let work = [0.0, 25.0, 1440.0, 875.0]; // Menu bar 25pt at top, primary screen height 900pt.
        let primary_height = 900.0;

        // Anchor near bottom edge: Below overflows 900 -> flips Above.
        let request = PopupRequest {
            anchor: [700.0, 740.0, 80.0, 24.0],
            size: [180.0, 120.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            gap: 4.0,
            margin: 8.0,
            adjustments: PopupAdjustments::ALL,
            ..PopupRequest::default()
        };
        let resolved = resolve_popup_placement(&request, owner, work, primary_height);
        assert_eq!(resolved.placement.side, PopupSide::Above);
        // Screen Y should be owner.y (100) + anchor.y (740) - gap (4) - height (120) = 716
        assert!((resolved.placement.bounds[1] - 616.0).abs() < 1e-3);
        // AppKit screen_frame includes 8pt margin: top-left y = 716 - 8 = 708, total height = 136 -> appkit y = 900 - 708 - 136 = 56
        assert!((resolved.screen_frame.origin.y - 56.0).abs() < 1e-3);
        assert!((resolved.screen_frame.size.height - 136.0).abs() < 1e-3);

        // Anchor near right edge: Leading alignment slides left to stay inside work_area.
        let slide_request = PopupRequest {
            anchor: [1250.0, 200.0, 40.0, 20.0],
            size: [220.0, 80.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            adjustments: PopupAdjustments::SLIDE,
            ..PopupRequest::default()
        };
        let slid = resolve_popup_placement(&slide_request, owner, work, primary_height);
        let global_right = owner[0] + slid.placement.bounds[0] + slid.placement.bounds[2];
        assert!(global_right <= work[0] + work[2] + 0.5);
    }

    #[test]
    fn traffic_light_layout_ltr_rtl_and_hit_test_guard() {
        let window_size = CGSize::new(800.0, 600.0);
        let button_size = TrafficLightLayout::DEFAULT_BUTTON_SIZE;
        // Standard macOS LTR traffic lights at x = 8, 28, 48, 8pt from top (y = 600 - 8 - 12 = 580)
        let ltr_frames = [
            CGRect::new(8.0, 580.0, 12.0, 12.0),
            CGRect::new(28.0, 580.0, 12.0, 12.0),
            CGRect::new(48.0, 580.0, 12.0, 12.0),
        ];
        let mut layout =
            TrafficLightLayout::from_default_frames(ltr_frames, 28.0, window_size, false).unwrap();
        layout.set_offset(10.0, 12.0);

        assert_eq!(layout.extended_container_height(), 40.0);
        // Close button moves to x = 18, top = 20 -> AppKit y = 600 - 20 - 12 = 568
        let close_in_window = layout.button_frame_in_window(0, button_size, window_size);
        assert_eq!(close_in_window, CGRect::new(18.0, 568.0, 12.0, 12.0));
        assert!(layout.needs_relayout(ltr_frames[0], 28.0, window_size));
        assert!(!layout.needs_relayout(close_in_window, 40.0, window_size));

        let exclusion = layout
            .system_controls_exclusion_rect([button_size, button_size, button_size], window_size);
        assert_eq!(exclusion, [18.0, 20.0, 52.0, 12.0]);

        // Unflipped container keeps top edge pinned at y + h = 600
        let container =
            layout.container_frame_in_parent(CGRect::new(0.0, 572.0, 800.0, 28.0), false);
        assert_eq!(container, CGRect::new(0.0, 560.0, 800.0, 40.0));

        // Hit-testing over traffic light must NEVER be swallowed by FrameHit::Caption!
        assert_eq!(
            layout.hit_test_titlebar(
                [20.0, 24.0],
                [button_size, button_size, button_size],
                window_size,
                FrameHit::Caption,
            ),
            FrameHit::Close
        );
        assert_eq!(
            layout.hit_test_titlebar(
                [40.0, 24.0],
                [button_size, button_size, button_size],
                window_size,
                FrameHit::Caption,
            ),
            FrameHit::Minimize
        );
        assert_eq!(
            layout.hit_test_titlebar(
                [60.0, 24.0],
                [button_size, button_size, button_size],
                window_size,
                FrameHit::Caption,
            ),
            FrameHit::Maximize
        );
        assert_eq!(
            layout.hit_test_titlebar(
                [200.0, 24.0],
                [button_size, button_size, button_size],
                window_size,
                FrameHit::Caption,
            ),
            FrameHit::Caption
        );

        // RTL layout mirrors inward offset from the right edge.
        let rtl_frames = [
            CGRect::new(780.0, 580.0, 12.0, 12.0),
            CGRect::new(760.0, 580.0, 12.0, 12.0),
            CGRect::new(740.0, 580.0, 12.0, 12.0),
        ];
        let mut rtl_layout =
            TrafficLightLayout::from_default_frames(rtl_frames, 28.0, window_size, true).unwrap();
        rtl_layout.set_offset(10.0, 6.0);
        // Close inward = 8 + 10 = 18 from right -> x = 800 - 18 - 12 = 770
        assert_eq!(
            rtl_layout.button_frame_in_window(0, button_size, window_size),
            CGRect::new(770.0, 574.0, 12.0, 12.0)
        );
    }
}
