//! Shared fixtures: event recorder, temp dirs, clips, and software/Vulkan parity assertion.

use std::fs;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use cuju_platform::{
    ClipRect, FrameHit, Renderer, SceneData, SurfaceSize, WindowEvent, WindowEvents,
};
use cuju_vulkan::VulkanRenderer;

use crate::{compare_images, SoftwareRenderer};

pub(super) struct RecordingWindowEvents {
    log: Rc<RefCell<Vec<(u64, WindowEvent)>>>,
    hit_result: FrameHit,
}

impl RecordingWindowEvents {
    pub(super) fn new(log: Rc<RefCell<Vec<(u64, WindowEvent)>>>) -> Self {
        Self {
            log,
            hit_result: FrameHit::Client,
        }
    }

    pub(super) fn with_hit(log: Rc<RefCell<Vec<(u64, WindowEvent)>>>, hit_result: FrameHit) -> Self {
        Self { log, hit_result }
    }
}

impl WindowEvents for RecordingWindowEvents {
    fn on_event(&mut self, window_id: u64, event: WindowEvent) {
        self.log.borrow_mut().push((window_id, event));
    }

    fn hit_test_frame(&self, _window_id: u64, _x: f32, _y: f32) -> FrameHit {
        self.hit_result
    }
}

pub(super) struct TempDirGuard(pub(super) PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn make_temp_dir(tag: &str) -> TempDirGuard {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "cuju_testing_{tag}_{}_{nanoseconds}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).expect("create temp test dir");
    TempDirGuard(directory)
}

pub(super) fn identity_clip(width: f32, height: f32) -> ClipRect {
    ClipRect {
        bounds: [0.0, 0.0, width, height],
        corner_radii: [0.0; 4],
        transform: [1.0, 0.0, 0.0],
        clip_flags: 0,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn assert_backend_parity(
    label: &str,
    software: &mut SoftwareRenderer,
    vulkan: &mut VulkanRenderer,
    scene: &SceneData,
    width: u32,
    height: u32,
    clear: [f32; 4],
    tolerance: u8,
) {
    let size = SurfaceSize { width, height };
    let byte_length = (width as usize) * (height as usize) * 4;
    let mut software_pixels = vec![0u8; byte_length];
    let mut vulkan_pixels = vec![0u8; byte_length];

    software
        .render_to_pixels(scene, size, clear, &mut software_pixels)
        .expect("SoftwareRenderer::render_to_pixels failed");
    vulkan
        .render_to_pixels(scene, size, clear, &mut vulkan_pixels)
        .expect("VulkanRenderer::render_to_pixels failed");

    let clear_pixel = [
        ((clear[0] * clear[3]).clamp(0.0, 1.0) * 255.0).round_ties_even() as u8,
        ((clear[1] * clear[3]).clamp(0.0, 1.0) * 255.0).round_ties_even() as u8,
        ((clear[2] * clear[3]).clamp(0.0, 1.0) * 255.0).round_ties_even() as u8,
        (clear[3].clamp(0.0, 1.0) * 255.0).round_ties_even() as u8,
    ];
    assert!(
        vulkan_pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| *pixel != clear_pixel),
        "[{label}] VulkanRenderer drew only clear background pixels (possible silent skip)"
    );
    assert!(
        software_pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| *pixel != clear_pixel),
        "[{label}] SoftwareRenderer drew only clear background pixels (possible silent skip)"
    );

    let report = compare_images(&vulkan_pixels, &software_pixels, width, height, tolerance);
    assert!(
        report.is_match(),
        "[{label}] SoftwareRenderer vs VulkanRenderer (llvmpipe) parity failed: {report}"
    );
}
