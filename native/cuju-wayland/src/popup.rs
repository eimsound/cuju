//! Pure `xdg_positioner` constraint mapping and `xdg_popup` helper logic.

use cuju_platform::{PopupAdjustments, PopupAlignment, PopupPlacement, PopupRequest, PopupSide};

use crate::clever_ffi;
use crate::sys::{self, WlArgument, WlProxy, op, wl_proxy_get_version, xdg_positioner_interface};

/// Computed `xdg_positioner` geometry and constraint parameters derived from a [`PopupRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionerSpec {
    pub content_width: i32,
    pub content_height: i32,
    pub margin: i32,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_width: i32,
    pub anchor_height: i32,
    pub anchor: u32,
    pub gravity: u32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub constraint_adjustment: u32,
}

/// Maps `(PopupSide, PopupAlignment)` to `(xdg_positioner::anchor, xdg_positioner::gravity)`.
pub fn anchor_and_gravity(side: PopupSide, alignment: PopupAlignment) -> (u32, u32) {
    clever_ffi::anchor_and_gravity(side, alignment)
}

/// Maps `(PopupSide, PopupAdjustments)` to the `xdg_positioner::constraint_adjustment` bitmask.
pub fn constraint_adjustment(side: PopupSide, adjustments: PopupAdjustments) -> u32 {
    clever_ffi::constraint_adjustment(side, adjustments)
}

/// Computes the exact `xdg_positioner` specification for `request` given `owner_geometry_origin`.
///
/// The anchor rectangle is expanded by `request.gap` along the primary side axis so that a
/// compositor flip preserves the gap, and clamped to at least 1x1 because older compositors
/// reject zero-sized anchor rectangles.
pub fn compute_positioner_spec(
    request: &PopupRequest,
    owner_geometry_origin: [f32; 2],
) -> PositionerSpec {
    clever_ffi::compute_positioner_spec(request, owner_geometry_origin)
}

/// Computes an unadjusted provisional [`PopupPlacement`] used before the compositor's first
/// `xdg_popup.configure`.
pub fn provisional_placement(request: &PopupRequest) -> PopupPlacement {
    clever_ffi::provisional_placement(request)
}

/// Infers which side of `request.anchor` the compositor placed the popup on.
pub fn infer_popup_side(request: &PopupRequest, bounds: [f32; 4]) -> PopupSide {
    clever_ffi::infer_popup_side(request, bounds)
}

/// Allocates and configures an `xdg_positioner` proxy from `specification`.
///
/// The caller must destroy the returned proxy with `xdg_positioner.destroy` once attached to
/// `xdg_surface.get_popup` or `xdg_popup.reposition`.
///
/// # Safety
/// `wm_base` must be a live `xdg_wm_base` proxy on the active display.
pub unsafe fn create_positioner(
    wm_base: *mut WlProxy,
    specification: &PositionerSpec,
) -> *mut WlProxy {
    let mut create_arguments = [WlArgument::new_id()];
    let positioner = unsafe {
        sys::marshal_new(
            wm_base,
            op::XDG_WM_BASE_CREATE_POSITIONER,
            &xdg_positioner_interface,
            &mut create_arguments,
        )
    };
    if positioner.is_null() {
        return positioner;
    }

    unsafe {
        let mut size_arguments = [
            WlArgument::int(specification.content_width),
            WlArgument::int(specification.content_height),
        ];
        sys::marshal(
            positioner,
            op::XDG_POSITIONER_SET_SIZE,
            &mut size_arguments,
        );

        let mut rectangle_arguments = [
            WlArgument::int(specification.anchor_x),
            WlArgument::int(specification.anchor_y),
            WlArgument::int(specification.anchor_width),
            WlArgument::int(specification.anchor_height),
        ];
        sys::marshal(
            positioner,
            op::XDG_POSITIONER_SET_ANCHOR_RECT,
            &mut rectangle_arguments,
        );

        let mut anchor_arguments = [WlArgument::uint(specification.anchor)];
        sys::marshal(
            positioner,
            op::XDG_POSITIONER_SET_ANCHOR,
            &mut anchor_arguments,
        );

        let mut gravity_arguments = [WlArgument::uint(specification.gravity)];
        sys::marshal(
            positioner,
            op::XDG_POSITIONER_SET_GRAVITY,
            &mut gravity_arguments,
        );

        if specification.offset_x != 0 || specification.offset_y != 0 {
            let mut offset_arguments = [
                WlArgument::int(specification.offset_x),
                WlArgument::int(specification.offset_y),
            ];
            sys::marshal(
                positioner,
                op::XDG_POSITIONER_SET_OFFSET,
                &mut offset_arguments,
            );
        }

        let mut constraint_arguments = [WlArgument::uint(specification.constraint_adjustment)];
        sys::marshal(
            positioner,
            op::XDG_POSITIONER_SET_CONSTRAINT_ADJUSTMENT,
            &mut constraint_arguments,
        );

        if wl_proxy_get_version(positioner) >= 3 {
            sys::marshal(positioner, op::XDG_POSITIONER_SET_REACTIVE, &mut []);
        }
    }

    positioner
}
