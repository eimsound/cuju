//! Popup placement decoding and CSD frame hit testing.

use cuju_abi::CleverApp;
use cuju_platform::{
    FrameHit, Platform, PopupAdjustments, PopupAlignment, PopupSide, SurfaceSize, TitleBarStyle,
    WindowConfig, WindowEvent, WindowState,
};
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions, classify_csd_frame_hit, decode_popup_request};
use crate::services_bridge::ServicesBridge;

#[test]
fn popup_placement_bitfield_decoding() {
    let request = decode_popup_request([10.0, 20.0, 80.0, 24.0], 180.0, 120.0, 0);
    assert_eq!(request.side, PopupSide::Below);
    assert_eq!(request.alignment, PopupAlignment::Leading);
    assert_eq!(request.adjustments, PopupAdjustments::ALL);
    assert!(!request.light_dismiss);
    assert!(!request.opaque);

    // Above (1) | Trailing (2 << 2) | light_dismiss (1 << 4) | opaque (1 << 5) | FLIP (1 << 8)
    let packed = 1u32 | (2u32 << 2) | (1u32 << 4) | (1u32 << 5) | (1u32 << 8);
    let packed_request = decode_popup_request([5.0, 6.0, 40.0, 20.0], 0.0, 0.0, packed);
    assert_eq!(packed_request.side, PopupSide::Above);
    assert_eq!(packed_request.alignment, PopupAlignment::Trailing);
    assert!(packed_request.light_dismiss);
    assert!(packed_request.opaque);
    assert_eq!(packed_request.adjustments, PopupAdjustments::FLIP);
    assert_eq!(packed_request.size, [1.0, 1.0]);

    // Non-finite anchor coordinates and sizes (NaN, +inf, -inf) must be sanitized cleanly.
    let nonfinite_request = decode_popup_request(
        [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0],
        f32::INFINITY,
        f32::NAN,
        0,
    );
    assert_eq!(nonfinite_request.anchor, [0.0, 0.0, 0.0, 0.0]);
    assert_eq!(nonfinite_request.size, [1.0, 1.0]);
}

#[test]
fn csd_frame_hit_test_edges_corners_and_window_states() {
    let width = 800.0;
    let height = 600.0;

    // 4 corners: within 14px along the outer 6px border strip
    assert_eq!(
        classify_csd_frame_hit(0.0, 0.0, width, height),
        FrameHit::ResizeNw
    );
    assert_eq!(
        classify_csd_frame_hit(10.0, 2.0, width, height),
        FrameHit::ResizeNw
    );
    assert_eq!(
        classify_csd_frame_hit(2.0, 10.0, width, height),
        FrameHit::ResizeNw
    );

    assert_eq!(
        classify_csd_frame_hit(799.0, 1.0, width, height),
        FrameHit::ResizeNe
    );
    assert_eq!(
        classify_csd_frame_hit(790.0, 2.0, width, height),
        FrameHit::ResizeNe
    );
    assert_eq!(
        classify_csd_frame_hit(798.0, 10.0, width, height),
        FrameHit::ResizeNe
    );

    assert_eq!(
        classify_csd_frame_hit(1.0, 599.0, width, height),
        FrameHit::ResizeSw
    );
    assert_eq!(
        classify_csd_frame_hit(10.0, 598.0, width, height),
        FrameHit::ResizeSw
    );
    assert_eq!(
        classify_csd_frame_hit(2.0, 590.0, width, height),
        FrameHit::ResizeSw
    );

    assert_eq!(
        classify_csd_frame_hit(799.0, 599.0, width, height),
        FrameHit::ResizeSe
    );
    assert_eq!(
        classify_csd_frame_hit(790.0, 598.0, width, height),
        FrameHit::ResizeSe
    );
    assert_eq!(
        classify_csd_frame_hit(798.0, 590.0, width, height),
        FrameHit::ResizeSe
    );

    // 4 straight edges: outer 6px strip beyond the 14px corner span
    assert_eq!(
        classify_csd_frame_hit(400.0, 2.0, width, height),
        FrameHit::ResizeN
    );
    assert_eq!(
        classify_csd_frame_hit(400.0, 598.0, width, height),
        FrameHit::ResizeS
    );
    assert_eq!(
        classify_csd_frame_hit(2.0, 300.0, width, height),
        FrameHit::ResizeW
    );
    assert_eq!(
        classify_csd_frame_hit(798.0, 300.0, width, height),
        FrameHit::ResizeE
    );

    // Client interior (including (10, 10) inside the 14px corner bbox so titlebar controls aren't swallowed)
    assert_eq!(
        classify_csd_frame_hit(10.0, 10.0, width, height),
        FrameHit::Client
    );
    assert_eq!(
        classify_csd_frame_hit(790.0, 10.0, width, height),
        FrameHit::Client
    );
    assert_eq!(
        classify_csd_frame_hit(400.0, 20.0, width, height),
        FrameHit::Client
    );
    assert_eq!(
        classify_csd_frame_hit(400.0, 300.0, width, height),
        FrameHit::Client
    );

    // Out-of-bounds and non-finite inputs safely classify as Client
    assert_eq!(
        classify_csd_frame_hit(-1.0, 2.0, width, height),
        FrameHit::Client
    );
    assert_eq!(
        classify_csd_frame_hit(801.0, 2.0, width, height),
        FrameHit::Client
    );
    assert_eq!(
        classify_csd_frame_hit(f32::NAN, 2.0, width, height),
        FrameHit::Client
    );
    assert_eq!(
        classify_csd_frame_hit(2.0, 2.0, 0.0, height),
        FrameHit::Client
    );

    // End-to-end AppHost + HostEventBridge::hit_test_frame verification:
    // 1. System titlebar always returns Client
    {
        let platform = HeadlessPlatform::new();
        let services = ServicesBridge::new_headless(Some(platform.waker()));
        let app = CleverApp::new_static(800, 600, 1.0, false).expect("static app");
        let window_config = WindowConfig {
            size: SurfaceSize {
                width: 800,
                height: 600,
            },
            title_bar: TitleBarStyle::System,
            decorated: true,
            ..WindowConfig::default()
        };
        let host = AppHost::new(
            platform,
            &window_config,
            app,
            SoftwareRenderer::default(),
            services,
            AppHostOptions::default(),
        )
        .expect("create system host");
        assert_eq!(host.headless_hit_test_frame(1.0, 1.0), FrameHit::Client);
        assert_eq!(host.headless_hit_test_frame(400.0, 1.0), FrameHit::Client);
    }

    // 2. Custom titlebar at HiDPI scale 1.5 (physical 1200x900 -> logical 800x600)
    {
        let mut platform = HeadlessPlatform::new();
        platform.set_default_scale(1.5);
        let services = ServicesBridge::new_headless(Some(platform.waker()));
        let app = CleverApp::new_static(1200, 900, 1.5, false).expect("static app");
        let window_config = WindowConfig {
            size: SurfaceSize {
                width: 1200,
                height: 900,
            },
            title_bar: TitleBarStyle::Custom,
            decorated: false,
            ..WindowConfig::default()
        };
        let mut host = AppHost::new(
            platform,
            &window_config,
            app,
            SoftwareRenderer::default(),
            services,
            AppHostOptions::default(),
        )
        .expect("create custom host");
        let window_id = host.window_id();

        assert_eq!(host.headless_hit_test_frame(2.0, 2.0), FrameHit::ResizeNw);
        assert_eq!(host.headless_hit_test_frame(400.0, 2.0), FrameHit::ResizeN);
        assert_eq!(
            host.headless_hit_test_frame(798.0, 598.0),
            FrameHit::ResizeSe
        );
        assert_eq!(
            host.headless_hit_test_frame(798.0, 300.0),
            FrameHit::ResizeE
        );
        assert_eq!(host.headless_hit_test_frame(10.0, 10.0), FrameHit::Client);
        assert_eq!(host.headless_hit_test_frame(400.0, 300.0), FrameHit::Client);

        // Maximized disables edge resize
        host.platform_mut()
            .inject_event(window_id, WindowEvent::StateChanged(WindowState::Maximized))
            .expect("inject maximized");
        assert_eq!(host.headless_hit_test_frame(2.0, 2.0), FrameHit::Client);
        assert_eq!(host.headless_hit_test_frame(798.0, 300.0), FrameHit::Client);

        // Fullscreen disables edge resize
        host.platform_mut()
            .inject_event(
                window_id,
                WindowEvent::StateChanged(WindowState::Fullscreen),
            )
            .expect("inject fullscreen");
        assert_eq!(host.headless_hit_test_frame(2.0, 2.0), FrameHit::Client);

        // Restoring to Normal re-enables edge resize
        host.platform_mut()
            .inject_event(window_id, WindowEvent::StateChanged(WindowState::Normal))
            .expect("inject normal");
        assert_eq!(host.headless_hit_test_frame(2.0, 2.0), FrameHit::ResizeNw);
        assert_eq!(
            host.headless_hit_test_frame(798.0, 300.0),
            FrameHit::ResizeE
        );
    }
}
