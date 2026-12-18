//! Generated protocol symbol and positioner mapping tests.

use cuju_platform::{PopupAdjustments, PopupAlignment, PopupRequest, PopupSide};

use crate::popup::{
    anchor_and_gravity, compute_positioner_spec, constraint_adjustment, infer_popup_side,
    provisional_placement,
};
use crate::sys::op;
use crate::*;

#[test]
fn xdg_wm_base_interface_symbol_resolves() {
    assert_eq!(xdg_wm_base_interface_name(), "xdg_wm_base");
    let version = unsafe { xdg_wm_base_interface.version };
    assert!(version >= 1);
}

#[test]
fn all_generated_protocol_interface_symbols_resolve() {
    let cases: &[(&'static WlInterface, &str)] = unsafe {
        &[
            (&xdg_wm_base_interface, "xdg_wm_base"),
            (&wp_viewporter_interface, "wp_viewporter"),
            (
                &wp_fractional_scale_manager_v1_interface,
                "wp_fractional_scale_manager_v1",
            ),
            (
                &wp_cursor_shape_manager_v1_interface,
                "wp_cursor_shape_manager_v1",
            ),
            (
                &zxdg_decoration_manager_v1_interface,
                "zxdg_decoration_manager_v1",
            ),
            (
                &zwp_text_input_manager_v3_interface,
                "zwp_text_input_manager_v3",
            ),
            (&xdg_activation_v1_interface, "xdg_activation_v1"),
            (
                &ext_background_effect_manager_v1_interface,
                "ext_background_effect_manager_v1",
            ),
        ]
    };
    for &(interface, expected_name) in cases {
        assert_eq!(sys::interface_name(interface), expected_name);
        assert!(
            interface.version >= 1,
            "{expected_name} version must be >= 1, got {}",
            interface.version
        );
    }
}

#[test]
fn xdg_positioner_mapping_covers_sides_alignments_adjustments_and_gap() {
    // Below + Leading + gap + all adjustments
    let request = PopupRequest {
        anchor: [100.0, 40.0, 80.0, 24.0],
        size: [180.5, 220.2],
        side: PopupSide::Below,
        alignment: PopupAlignment::Leading,
        gap: 6.0,
        offset: [4.0, -2.0],
        margin: 8.0,
        adjustments: PopupAdjustments::ALL,
        opaque: false,
        light_dismiss: true,
    };
    let specification = compute_positioner_spec(&request, [0.0, 0.0]);
    assert_eq!(specification.content_width, 181);
    assert_eq!(specification.content_height, 221);
    assert_eq!(specification.margin, 8);
    assert_eq!(specification.anchor_x, 100);
    assert_eq!(specification.anchor_y, 34); // 40 - gap(6)
    assert_eq!(specification.anchor_width, 80);
    assert_eq!(specification.anchor_height, 36); // 24 + 2*gap(6)
    assert_eq!(specification.anchor, op::XDG_POSITIONER_ANCHOR_BOTTOM_LEFT);
    assert_eq!(specification.gravity, op::XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT);
    assert_eq!(specification.offset_x, 4);
    assert_eq!(specification.offset_y, -2);
    assert_eq!(
        specification.constraint_adjustment,
        op::XDG_POSITIONER_CA_FLIP_Y
            | op::XDG_POSITIONER_CA_SLIDE_X
            | op::XDG_POSITIONER_CA_SLIDE_Y
            | op::XDG_POSITIONER_CA_RESIZE_X
            | op::XDG_POSITIONER_CA_RESIZE_Y
    );

    // Right + Trailing + Flip only => FLIP_X
    assert_eq!(
        anchor_and_gravity(PopupSide::Right, PopupAlignment::Trailing),
        (
            op::XDG_POSITIONER_ANCHOR_BOTTOM_RIGHT,
            op::XDG_POSITIONER_GRAVITY_TOP_RIGHT
        )
    );
    assert_eq!(
        constraint_adjustment(PopupSide::Right, PopupAdjustments::FLIP),
        op::XDG_POSITIONER_CA_FLIP_X
    );
    assert_eq!(
        anchor_and_gravity(PopupSide::Above, PopupAlignment::Center),
        (op::XDG_POSITIONER_ANCHOR_TOP, op::XDG_POSITIONER_GRAVITY_TOP)
    );
    assert_eq!(
        anchor_and_gravity(PopupSide::Left, PopupAlignment::Leading),
        (
            op::XDG_POSITIONER_ANCHOR_TOP_LEFT,
            op::XDG_POSITIONER_GRAVITY_BOTTOM_LEFT
        )
    );

    // Zero-sized anchor must grow to at least 1x1 so compositors never reject it.
    let zero_request = PopupRequest {
        anchor: [50.0, 50.0, 0.0, 0.0],
        size: [100.0, 40.0],
        side: PopupSide::Below,
        alignment: PopupAlignment::Leading,
        ..PopupRequest::default()
    };
    let zero_specification = compute_positioner_spec(&zero_request, [0.0, 0.0]);
    assert!(zero_specification.anchor_width >= 1);
    assert!(zero_specification.anchor_height >= 1);

    // Provisional placement & flipped side inference
    let provisional = provisional_placement(&request);
    assert_eq!(provisional.side, PopupSide::Below);
    assert!((provisional.bounds[1] - (40.0 + 24.0 + 6.0 - 2.0)).abs() < 1e-3);
    assert_eq!(
        infer_popup_side(&request, [100.0, 0.0, 180.0, 20.0]),
        PopupSide::Above
    );
    assert_eq!(
        infer_popup_side(&request, [100.0, 80.0, 180.0, 20.0]),
        PopupSide::Below
    );
}
