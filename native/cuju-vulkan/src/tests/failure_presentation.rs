//! Results of acquiring and presenting images that resizing or closing a window causes.

use ash::vk::{self, Result as Code};
use cuju_platform::{PlatformError, Renderer};

use super::failure_cleanup::{CLEAR, assert_presents_again, can_open_window, new_windowed};
use super::failure_recovery::{RIGHT, two_squares};
use super::fault::{FaultSession, Handle};

const ACQUIRE: &str = "vkAcquireNextImageKHR";
const PRESENT: &str = "vkQueuePresentKHR";

/// The only swapchain. A replacement is created before the old one is destroyed, so its handle differs.
fn swapchain(session: &FaultSession) -> Handle {
    let live = session.live_objects();
    let mut swapchains = live
        .iter()
        .filter(|(object_type, _)| *object_type == vk::ObjectType::SWAPCHAIN_KHR);
    let swapchain = swapchains.next().expect("live swapchain");
    assert!(swapchains.next().is_none(), "more than one swapchain");
    *swapchain
}

/// The swapchain is replaced at the right time, the frame succeeds, and a new one is drawn in full.
#[test]
fn swapchain_that_no_longer_fits_the_surface_is_replaced() {
    if !can_open_window("swapchain_that_no_longer_fits_the_surface_is_replaced") {
        return;
    }
    let scene = two_squares(0.0, 1.0, &[RIGHT]);
    // Function, its results, and whether this and the next frame replace the swapchain.
    let cases: [(_, &[Code], _, _); 5] = [
        (ACQUIRE, &[Code::ERROR_OUT_OF_DATE_KHR], true, false),
        (ACQUIRE, &[Code::ERROR_OUT_OF_DATE_KHR; 2], true, true),
        (ACQUIRE, &[Code::SUBOPTIMAL_KHR], false, true),
        (PRESENT, &[Code::SUBOPTIMAL_KHR], false, true),
        (PRESENT, &[Code::ERROR_OUT_OF_DATE_KHR], false, true),
    ];
    for (function, codes, in_this_frame, in_next_frame) in cases {
        let context = format!("{function} returning {codes:?}");
        let session = FaultSession::start();
        let mut renderer = new_windowed().expect("windowed vulkan init");
        // Every swapchain image holds a frame before damage alone can be redrawn.
        for _ in 0..8 {
            renderer.render(&scene, CLEAR).expect("partial frame");
        }
        assert!(!renderer.planned_damage().is_empty(), "frames are not partial");

        let before = swapchain(&session);
        session.return_codes(function, codes);
        let result = renderer.render(&scene, CLEAR);
        assert_eq!(session.disarm(), Some(function));
        result.unwrap_or_else(|error| panic!("{context}: {error}"));
        session.assert_nothing_pending(&context);
        let after = swapchain(&session);
        assert_eq!(after != before, in_this_frame, "{context}: replaced in the same frame");

        renderer
            .render(&scene, CLEAR)
            .unwrap_or_else(|error| panic!("{context}: next frame: {error}"));
        assert_eq!(swapchain(&session) != after, in_next_frame, "{context}: replaced in the next frame");
        if in_next_frame {
            assert!(renderer.planned_damage().is_empty(), "{context}: new swapchain drawn partially");
        }
        assert_presents_again(&mut renderer, &scene, &context);
        session.assert_no_violations(&context);
        drop(renderer);
        session.assert_all_released(&context);
    }
}

/// The host decides how to recover from a lost surface; until then the renderer stays consistent.
#[test]
fn lost_surface_is_reported_and_keeps_no_image() {
    if !can_open_window("lost_surface_is_reported_and_keeps_no_image") {
        return;
    }
    let scene = two_squares(0.0, 1.0, &[RIGHT]);
    for function in [ACQUIRE, PRESENT] {
        let session = FaultSession::start();
        let mut renderer = new_windowed().expect("windowed vulkan init");
        renderer.render(&scene, CLEAR).expect("first frame");
        // More often than the swapchain has images.
        for _ in 0..6 {
            session.return_codes(function, &[Code::ERROR_SURFACE_LOST_KHR]);
            let result = renderer.render(&scene, CLEAR);
            assert_eq!(session.disarm(), Some(function));
            assert!(
                matches!(result, Err(PlatformError::SurfaceLost(_))),
                "{function}: {result:?}"
            );
            session.assert_nothing_pending(function);
        }
        assert_presents_again(&mut renderer, &scene, function);
        session.assert_no_violations(function);
        drop(renderer);
        session.assert_all_released(function);
    }
}
