//! Every fallible Vulkan call of every object-creating path fails once; nothing may leak, be
//! destroyed twice or out of order, or stay referenced after its destruction.

use std::io::{self, Write};
use std::{env, ptr};

use cuju_platform::{
    LayerComposite, PathFill, PathVertex, PlatformError, PolySprite, Quad, Renderer, SceneData,
    SurfaceSize, TextureFormat, TextureId,
};

use super::fault::{FaultSession, has_headless_surface};
use super::support::{identity_clip, render_offscreen};
use crate::*;

pub(super) const SIZE: SurfaceSize = SurfaceSize {
    width: 96,
    height: 64,
};

pub(super) fn new_headless() -> Result<VulkanRenderer, PlatformError> {
    VulkanRenderer::new_headless()
}

/// Whether [`new_windowed`] can work here.
///
/// Without `VK_EXT_headless_surface` the test is skipped with a notice, or fails when
/// `CUJU_REQUIRE_HEADLESS_SURFACE` is set to anything but `0`. The notice bypasses `eprintln!`, whose
/// output libtest hides for passing tests.
pub(super) fn can_open_window(test: &str) -> bool {
    if has_headless_surface() {
        return true;
    }
    let required = env::var_os("CUJU_REQUIRE_HEADLESS_SURFACE")
        .is_some_and(|value| !value.is_empty() && value != "0");
    assert!(!required, "{test} needs VK_EXT_headless_surface, which no Vulkan driver here offers");
    let _ = writeln!(
        io::stderr(),
        "SKIPPED {test}: no VK_EXT_headless_surface (CUJU_REQUIRE_HEADLESS_SURFACE=1 makes this a failure)"
    );
    false
}

/// Presents to the headless surface that `FaultSession` substitutes for a Wayland one.
pub(super) fn new_windowed() -> Result<VulkanRenderer, PlatformError> {
    let fake = ptr::dangling_mut();
    unsafe { VulkanRenderer::new_wayland(fake, fake, SIZE) }
}

/// Fails call 1, 2, ... of `initialize` until it succeeds without reaching the failing call.
fn check_init_failures(initialize: Init, min_points: u32) {
    let session = FaultSession::start();
    let mut call_index = 0;
    loop {
        call_index += 1;
        session.fail_call(call_index);
        let result = initialize();
        let Some(call) = session.disarm() else {
            drop(result.expect("init without injected failure"));
            session.assert_all_released("successful init");
            break;
        };
        let context = format!("init, call {call_index} ({call})");
        assert!(result.is_err(), "{context}: failure was swallowed");
        session.assert_all_released(&context);
    }
    assert!(call_index > min_points, "only {call_index} failure points were reached");
}

#[test]
fn failed_headless_init_releases_every_object() {
    check_init_failures(new_headless, 100);
}

#[test]
fn failed_windowed_init_releases_every_object() {
    if !can_open_window("failed_windowed_init_releases_every_object") {
        return;
    }
    check_init_failures(new_windowed, 120);
}

#[test]
fn failed_texture_creation_releases_every_object() {
    let session = FaultSession::start();
    let mut renderer = new_headless().expect("headless vulkan init");
    let before = session.live_objects();
    for (format, mipmapped, min_points) in [
        (TextureFormat::Alpha8, false, 10),
        (TextureFormat::Alpha8, true, 20),
        (TextureFormat::Rgba8, true, 20),
    ] {
        let size = SurfaceSize {
            width: 16,
            height: 8,
        };
        let mut call_index = 0;
        loop {
            call_index += 1;
            session.fail_call(call_index);
            let result = renderer.create_texture(size, format, mipmapped);
            let Some(call) = session.disarm() else {
                let id = result.expect("create_texture without injected failure");
                renderer.destroy_texture(id).expect("destroy_texture");
                break;
            };
            let context = format!("{format:?} mipmapped={mipmapped}, call {call_index} ({call})");
            assert!(result.is_err(), "{context}: failure was swallowed");
            assert_eq!(session.live_objects(), before, "{context}: leaked objects");
            session.assert_no_violations(&context);
        }
        assert!(call_index > min_points, "only {call_index} failure points were reached");
        assert_eq!(session.live_objects(), before);
    }
    drop(renderer);
    session.assert_all_released("renderer drop");
}

/// Mipmapped texture sampled by [`scene_creating_all_targets`]: the first one of a renderer.
pub(super) const MIPMAPPED: TextureId = TextureId(1);

/// Fills [`MIPMAPPED`], whose mips the next frame has to generate.
pub(super) fn create_mipmapped_texture(renderer: &mut VulkanRenderer) {
    let size = SurfaceSize {
        width: 16,
        height: 16,
    };
    let id = renderer
        .create_texture(size, TextureFormat::Rgba8, true)
        .expect("create_texture");
    assert_eq!(id, MIPMAPPED);
    upload_mipmapped(renderer, [250, 120, 40, 255]).expect("update_texture");
}

pub(super) fn upload_mipmapped(renderer: &mut VulkanRenderer, color: [u8; 4]) -> Result<(), PlatformError> {
    renderer.update_texture(MIPMAPPED, 0, 0, 16, 16, &color.repeat(16 * 16))
}

/// [`MIPMAPPED`] drawn with sides of `size` pixels.
pub(super) fn mipmapped_sprite(x: f32, size: f32) -> PolySprite {
    PolySprite {
        order: 30_000,
        texture_id: MIPMAPPED.0,
        bounds: [x, 50.0, size, size],
        source: [0.0, 0.0, 16.0, 16.0],
        tint: [1.0; 4],
        ..PolySprite::default()
    }
}

/// Nested layers with backdrop blur, a path, a minified texture, and enough quads to outgrow the initial buffers, so
/// one frame creates every kind of render target and reallocates scene buffers.
pub(super) fn scene_creating_all_targets() -> SceneData {
    let quad = |layer, order, x: f32, color| Quad {
        order,
        layer,
        bounds: [x, 4.0, 30.0, 40.0],
        background: color,
        ..Quad::default()
    };
    let composite = |source, layer, bounds| LayerComposite {
        order: 10_000,
        layer,
        source,
        bounds,
        content_bounds: bounds,
        opacity: 0.75,
        backdrop_sigma: 4.0,
        flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
        ..LayerComposite::default()
    };
    let mut quads: Vec<Quad> = (0..1500)
        .map(|i| quad(0, i, (i % 60) as f32, [0.2, 0.4, 0.6, 0.5]))
        .collect();
    quads.push(quad(1, 1, 10.0, [1.0, 0.0, 0.0, 1.0]));
    quads.push(quad(2, 1, 20.0, [0.0, 1.0, 0.0, 1.0]));
    SceneData {
        clips: vec![identity_clip(96.0, 64.0); 600],
        quads,
        layers: vec![
            composite(2, 1, [16.0, 8.0, 40.0, 40.0]),
            composite(1, 0, [8.0, 4.0, 70.0, 50.0]),
        ],
        polychrome_sprites: vec![mipmapped_sprite(80.0, 2.0)],
        path_fills: vec![PathFill {
            order: 20_000,
            vertex_count: 3,
            bounds: [4.0, 4.0, 32.0, 32.0],
            color: [1.0, 1.0, 0.0, 1.0],
            ..PathFill::default()
        }],
        path_vertices: [[0.0, 0.0], [32.0, 0.0], [0.0, 32.0]]
            .map(|[x, y]| PathVertex {
                x,
                y,
                ..PathVertex::default()
            })
            .to_vec(),
        ..SceneData::default()
    }
}

pub(super) const CLEAR: [f32; 4] = [0.1, 0.2, 0.3, 1.0];

type Init = fn() -> Result<VulkanRenderer, PlatformError>;
type RenderFrame = fn(&mut VulkanRenderer, &SceneData) -> Result<(), PlatformError>;

/// Fails call `call_index` of the first frame of a new renderer; `false` when the frame has fewer calls.
fn check_frame_failure(
    session: &FaultSession,
    initialize: Init,
    render: RenderFrame,
    call_index: u32,
    after_failure: impl FnOnce(&mut VulkanRenderer, &SceneData, &str),
) -> bool {
    let scene = scene_creating_all_targets();
    let mut renderer = initialize().expect("vulkan init");
    create_mipmapped_texture(&mut renderer);
    session.fail_call(call_index);
    let result = render(&mut renderer, &scene);
    let Some(call) = session.disarm() else {
        result.expect("frame without injected failure");
        drop(renderer);
        session.assert_all_released("successful frame");
        return false;
    };
    let context = format!("frame, call {call_index} ({call})");
    assert!(result.is_err(), "{context}: failure was swallowed");
    session.assert_bindings_live(&context);
    after_failure(&mut renderer, &scene, &context);
    session.assert_no_violations(&context);
    drop(renderer);
    session.assert_all_released(&context);
    true
}

/// The frame after a failed one must match `undisturbed_pixels`.
fn assert_recovers(renderer: &mut VulkanRenderer, scene: &SceneData, expected: &[u8], context: &str) {
    let mut pixels = vec![0u8; expected.len()];
    renderer
        .render_to_pixels(scene, SIZE, CLEAR, &mut pixels)
        .unwrap_or_else(|error| panic!("{context}: frame after failure: {error}"));
    assert!(pixels == expected, "{context}: frame after failure differs");
}

fn undisturbed_pixels() -> Vec<u8> {
    let mut renderer = new_headless().expect("headless vulkan init");
    create_mipmapped_texture(&mut renderer);
    let scene = scene_creating_all_targets();
    render_offscreen(&mut renderer, &scene, SIZE.width, SIZE.height, CLEAR)
}

#[test]
fn failed_offscreen_frame_releases_every_object() {
    let session = FaultSession::start();
    let expected = undisturbed_pixels();
    let render: RenderFrame = |renderer, scene| {
        let mut pixels = vec![0u8; (SIZE.width * SIZE.height * 4) as usize];
        renderer.render_to_pixels(scene, SIZE, CLEAR, &mut pixels)
    };
    let mut call_index = 1;
    while check_frame_failure(&session, new_headless, render, call_index, |renderer, scene, context| {
        assert_recovers(renderer, scene, &expected, context);
    }) {
        call_index += 1;
    }
    assert!(call_index > 80, "only {call_index} failure points were reached");
}

/// Covers the calls up to the creation of the kept target; the rest is the offscreen frame above.
#[test]
fn failed_incremental_target_releases_every_object() {
    let session = FaultSession::start();
    let expected = undisturbed_pixels();
    let render: RenderFrame = |renderer, scene| {
        let mut pixels = vec![0u8; (SIZE.width * SIZE.height * 4) as usize];
        renderer
            .render_incremental_offscreen(scene, SIZE, CLEAR, &mut pixels)
            .map(|_| ())
    };
    for call_index in 1..=10 {
        let reached = check_frame_failure(
            &session,
            new_headless,
            render,
            call_index,
            |renderer, scene, context| {
                assert_recovers(renderer, scene, &expected, context);
            },
        );
        assert!(reached, "incremental frame has only {call_index} fallible calls");
    }
}

/// Enough frames to run out of swapchain images if the failed one kept its image.
pub(super) fn assert_presents_again(renderer: &mut VulkanRenderer, scene: &SceneData, context: &str) {
    for frame in 1..=5 {
        renderer
            .render(scene, CLEAR)
            .unwrap_or_else(|error| panic!("{context}: presented frame {frame} after failure: {error}"));
    }
}

#[test]
fn failed_presented_frame_releases_every_object() {
    if !can_open_window("failed_presented_frame_releases_every_object") {
        return;
    }
    let session = FaultSession::start();
    let expected = undisturbed_pixels();
    let render: RenderFrame = |renderer, scene| renderer.render(scene, CLEAR);
    let mut call_index = 1;
    while check_frame_failure(&session, new_windowed, render, call_index, |renderer, scene, context| {
        assert_presents_again(renderer, scene, context);
        assert_recovers(renderer, scene, &expected, context);
    }) {
        call_index += 1;
    }
    assert!(call_index > 80, "only {call_index} failure points were reached");
}

/// Frames keep failing in the same place, in particular after the acquisition, and in the recreation
/// that the first failure makes necessary.
#[test]
fn repeated_presented_frame_failures_leave_the_window_usable() {
    if !can_open_window("repeated_presented_frame_failures_leave_the_window_usable") {
        return;
    }
    let session = FaultSession::start();
    let scene = scene_creating_all_targets();
    let mut renderer = new_windowed().expect("windowed vulkan init");
    renderer.render(&scene, CLEAR).expect("warm-up frame");
    let mut call_index = 0;
    loop {
        call_index += 1;
        let mut call = None;
        for _ in 0..4 {
            session.fail_call(call_index);
            let result = renderer.render(&scene, CLEAR);
            let Some(injected) = session.disarm() else {
                result.expect("frame without injected failure");
                break;
            };
            result.expect_err(injected);
            call = Some(injected);
        }
        // Failures enlarge the next frame by a recreation, so stop only when a warm frame is too short.
        let Some(call) = call else { break };
        let context = format!("repeated failure of call {call_index} ({call})");
        assert_presents_again(&mut renderer, &scene, &context);
        session.assert_no_violations(&context);
    }
    assert!(call_index > 5, "only {call_index} failure points were reached");
    drop(renderer);
    session.assert_all_released("renderer drop");
}

#[test]
fn failed_swapchain_resize_releases_every_object() {
    if !can_open_window("failed_swapchain_resize_releases_every_object") {
        return;
    }
    let session = FaultSession::start();
    let larger = SurfaceSize {
        width: 160,
        height: 120,
    };
    let mut call_index = 0;
    loop {
        call_index += 1;
        let mut renderer = new_windowed().expect("windowed vulkan init");
        session.fail_call(call_index);
        let result = renderer.resize(larger);
        let Some(call) = session.disarm() else {
            result.expect("resize without injected failure");
            drop(renderer);
            session.assert_all_released("successful resize");
            break;
        };
        let context = format!("resize, call {call_index} ({call})");
        assert!(result.is_err(), "{context}: failure was swallowed");
        assert_presents_again(&mut renderer, &scene_creating_all_targets(), &context);
        drop(renderer);
        session.assert_all_released(&context);
    }
    assert!(call_index > 5, "only {call_index} failure points were reached");
}

/// A frame that keeps failing after some layer targets were acquired must reuse them.
#[test]
fn repeated_frame_failures_do_not_accumulate_targets() {
    let session = FaultSession::start();
    let scene = scene_creating_all_targets();
    let mut renderer = new_headless().expect("headless vulkan init");
    let mut pixels = vec![0u8; (SIZE.width * SIZE.height * 4) as usize];
    let mut render = |renderer: &mut VulkanRenderer| {
        renderer.render_to_pixels(&scene, SIZE, [0.0; 4], &mut pixels)
    };
    render(&mut renderer).expect("warm-up frame");
    let warm = session.live_objects().len();

    // The last fallible calls of a warm frame come after its layer targets were acquired.
    for _ in 0..3 {
        let mut call_index = 0;
        loop {
            call_index += 1;
            session.fail_call(call_index);
            let result = render(&mut renderer);
            if session.disarm().is_none() {
                result.expect("frame without injected failure");
                break;
            }
            result.expect_err("injected failure");
        }
    }
    assert_eq!(session.live_objects().len(), warm);
    drop(renderer);
    session.assert_all_released("renderer drop");
}

/// Growing the path targets destroys the old ones first; the path descriptor set must not keep
/// referring to them when creating the replacement fails.
#[test]
fn failed_path_target_growth_leaves_no_dangling_descriptor() {
    let session = FaultSession::start();
    let size = SurfaceSize {
        width: 96,
        height: 200,
    };
    let short = scene_creating_all_targets();
    let mut tall = scene_creating_all_targets();
    tall.clips.fill(identity_clip(96.0, 200.0));
    tall.path_fills[0].bounds[3] = 180.0;
    tall.path_vertices[2].y = 180.0;
    let mut pixels = vec![0u8; (size.width * size.height * 4) as usize];

    let mut renderer = new_headless().expect("headless vulkan init");
    let mut call_index = 0;
    loop {
        call_index += 1;
        renderer
            .render_to_pixels(&short, size, CLEAR, &mut pixels)
            .expect("frame with a short path");
        session.fail_call(call_index);
        let result = renderer.render_to_pixels(&tall, size, CLEAR, &mut pixels);
        let Some(call) = session.disarm() else {
            result.expect("frame without injected failure");
            break;
        };
        let context = format!("tall path, call {call_index} ({call})");
        assert!(result.is_err(), "{context}: failure was swallowed");
        session.assert_bindings_live(&context);
        session.assert_no_violations(&context);
    }
    assert!(call_index > 20, "only {call_index} failure points were reached");
    drop(renderer);
    session.assert_all_released("renderer drop");
}
