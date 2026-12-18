//! Content that a failed call should have updated must still reach later frames.

use cuju_platform::{DamageRect, Quad, Renderer, SceneData, SurfaceSize, TextureFormat};

use super::failure_cleanup::{
    CLEAR, MIPMAPPED, SIZE, can_open_window, create_mipmapped_texture, mipmapped_sprite,
    new_headless, new_windowed, scene_creating_all_targets, upload_mipmapped,
};
use super::fault::FaultSession;
use super::support::{identity_clip, pixel_at, render_offscreen};

const LEFT: DamageRect = DamageRect {
    x: 4,
    y: 4,
    width: 16,
    height: 16,
};
pub(super) const RIGHT: DamageRect = DamageRect { x: 60, ..LEFT };

/// One square in each of [`LEFT`] and [`RIGHT`].
pub(super) fn two_squares(left: f32, right: f32, damage: &[DamageRect]) -> SceneData {
    let square = |rectangle: DamageRect, level| Quad {
        bounds: [
            rectangle.x as f32,
            rectangle.y as f32,
            rectangle.width as f32,
            rectangle.height as f32,
        ],
        background: [level, level, level, 1.0],
        ..Quad::default()
    };
    SceneData {
        clips: vec![identity_clip(SIZE.width as f32, SIZE.height as f32)],
        quads: vec![square(LEFT, left), square(RIGHT, right)],
        damage_rectangles: damage.to_vec(),
        ..SceneData::default()
    }
}

/// The damage of a failed frame is redrawn by the next one, which no longer reports it.
#[test]
fn incremental_frame_after_failure_redraws_the_lost_damage() {
    let session = FaultSession::start();
    let expected = {
        let mut renderer = new_headless().expect("headless vulkan init");
        let last = two_squares(1.0, 1.0, &[]);
        render_offscreen(&mut renderer, &last, SIZE.width, SIZE.height, CLEAR)
    };
    let mut renderer = new_headless().expect("headless vulkan init");
    let mut pixels = vec![0u8; expected.len()];
    let mut render = |scene: &SceneData| {
        renderer
            .render_incremental_offscreen(scene, SIZE, CLEAR, &mut pixels)
            .map(|_| pixels.clone())
    };
    let mut call_index = 0;
    loop {
        call_index += 1;
        render(&two_squares(0.0, 0.0, &[])).expect("full frame");
        session.fail_call(call_index);
        let result = render(&two_squares(1.0, 0.0, &[LEFT]));
        let injected = session.disarm();
        let last = render(&two_squares(1.0, 1.0, &[RIGHT])).expect("frame after failure");
        let Some(call) = injected else {
            result.expect("frame without injected failure");
            break;
        };
        assert!(result.is_err(), "call {call_index} ({call}): failure was swallowed");
        assert!(last == expected, "call {call_index} ({call}): lost damage was not redrawn");
    }
    assert!(call_index > 5, "only {call_index} failure points were reached");
    session.assert_no_violations("incremental frames");
}

#[test]
fn presented_frame_after_failure_redraws_the_lost_damage() {
    if !can_open_window("presented_frame_after_failure_redraws_the_lost_damage") {
        return;
    }
    let session = FaultSession::start();
    let mut renderer = new_windowed().expect("windowed vulkan init");
    let mut call_index = 0;
    loop {
        call_index += 1;
        // Every swapchain image holds a frame before damage alone can be redrawn.
        for _ in 0..8 {
            let scene = two_squares(0.0, 0.0, &[RIGHT]);
            renderer.render(&scene, CLEAR).expect("partial frame");
        }
        assert!(!renderer.planned_damage().is_empty(), "frames are not partial");
        session.fail_call(call_index);
        let result = renderer.render(&two_squares(1.0, 0.0, &[LEFT]), CLEAR);
        let Some(call) = session.disarm() else {
            result.expect("frame without injected failure");
            break;
        };
        assert!(result.is_err(), "call {call_index} ({call}): failure was swallowed");
        renderer
            .render(&two_squares(1.0, 1.0, &[RIGHT]), CLEAR)
            .expect("frame after failure");
        let planned = renderer.planned_damage();
        assert!(
            planned.is_empty() || planned.iter().any(|rectangle| rectangle.x <= LEFT.x),
            "call {call_index} ({call}): lost damage was not redrawn: {planned:?}"
        );
    }
    assert!(call_index > 5, "only {call_index} failure points were reached");
    session.assert_no_violations("presented frames");
}

/// An upload reported as failed may still have reached the GPU; then the mips have to follow.
#[test]
fn failed_upload_keeps_mips_consistent_with_level_0() {
    let session = FaultSession::start();
    let mut renderer = new_headless().expect("headless vulkan init");
    create_mipmapped_texture(&mut renderer);
    let scene = SceneData {
        clips: vec![identity_clip(SIZE.width as f32, SIZE.height as f32)],
        polychrome_sprites: vec![mipmapped_sprite(0.0, 64.0), mipmapped_sprite(80.0, 2.0)],
        ..SceneData::default()
    };
    let SurfaceSize { width, height } = SIZE;
    let mut call_index = 0;
    loop {
        call_index += 1;
        upload_mipmapped(&mut renderer, [250, 120, 40, 255]).expect("upload");
        render_offscreen(&mut renderer, &scene, width, height, CLEAR);
        session.fail_call(call_index);
        let result = upload_mipmapped(&mut renderer, [10, 220, 90, 255]);
        let Some(call) = session.disarm() else {
            result.expect("upload without injected failure");
            break;
        };
        assert!(result.is_err(), "call {call_index} ({call}): failure was swallowed");
        let pixels = render_offscreen(&mut renderer, &scene, width, height, CLEAR);
        let level_0 = pixel_at(&pixels, width, 8, 56);
        let mipmap_pixel = pixel_at(&pixels, width, 80, 50);
        assert_eq!(mipmap_pixel, level_0, "call {call_index} ({call}): stale mips");
    }
    assert!(call_index > 4, "only {call_index} failure points were reached");
    session.assert_no_violations("uploads");
}

/// A texture whose last frame cannot be waited for stays alive until that wait succeeds.
#[test]
fn texture_is_not_destroyed_while_the_gpu_may_use_it() {
    if !can_open_window("texture_is_not_destroyed_while_the_gpu_may_use_it") {
        return;
    }
    let session = FaultSession::start();
    let mut renderer = new_windowed().expect("windowed vulkan init");
    create_mipmapped_texture(&mut renderer);
    let scene = SceneData {
        clips: vec![identity_clip(SIZE.width as f32, SIZE.height as f32)],
        polychrome_sprites: vec![mipmapped_sprite(0.0, 64.0)],
        ..SceneData::default()
    };
    renderer.render(&scene, CLEAR).expect("frame");
    session.fail_call(1);
    let result = renderer.destroy_texture(MIPMAPPED);
    assert_eq!(session.disarm(), Some("vkWaitForFences"));
    assert!(result.is_err(), "failure was swallowed");
    session.assert_no_violations("failed destroy_texture");

    renderer.render(&scene, CLEAR).expect("frame with the kept texture");
    renderer.destroy_texture(MIPMAPPED).expect("destroy_texture");
    drop(renderer);
    session.assert_all_released("renderer drop");
}

/// The GPU may still initialize a texture whose creation failed in a wait, so a later successful wait
/// or the end of the renderer releases it.
#[test]
fn texture_that_failed_to_build_is_not_destroyed_while_the_gpu_may_use_it() {
    let session = FaultSession::start();
    let mut renderer = new_headless().expect("headless vulkan init");
    let before = session.live_objects();
    for mipmapped in [false, true] {
        let mut create = || renderer.create_texture(SIZE, TextureFormat::Rgba8, mipmapped);
        session.fail_waits();
        let result = create();
        assert!(session.disarm().is_some(), "nothing was waited for");
        assert!(result.is_err(), "failure was swallowed");
        session.assert_no_violations("failed create_texture");
        assert!(session.live_objects().len() > before.len());

        let id = create().expect("create_texture once the waits succeed");
        renderer.destroy_texture(id).expect("destroy_texture");
        assert_eq!(session.live_objects(), before, "mipmapped={mipmapped}: leaked objects");
    }

    session.fail_waits();
    let result = renderer.create_texture(SIZE, TextureFormat::Rgba8, true);
    session.disarm();
    result.expect_err("failure was swallowed");
    drop(renderer);
    session.assert_all_released("renderer drop");
}

/// Resizes a window whose last frame used every kind of render target while `wait`, the first fallible
/// call, fails. Everything that frame used has to stay alive until the wait succeeds.
fn check_resize_with_failed_wait(test: &str, size: SurfaceSize, wait: &str) {
    if !can_open_window(test) {
        return;
    }
    let session = FaultSession::start();
    let mut renderer = new_windowed().expect("windowed vulkan init");
    create_mipmapped_texture(&mut renderer);
    let scene = scene_creating_all_targets();
    renderer.render(&scene, CLEAR).expect("frame");
    let used = session.live_objects();

    session.fail_call(1);
    let result = renderer.resize(size);
    assert_eq!(session.disarm(), Some(wait));
    assert!(result.is_err(), "failure was swallowed");
    session.assert_no_violations("failed resize");
    assert_eq!(session.live_objects(), used);

    renderer.resize(size).expect("resize once the wait succeeds");
    assert!(session.live_objects().len() < used.len(), "backdrop target of the old size was kept");
    renderer.resize(SIZE).expect("resize back");
    renderer.render(&scene, CLEAR).expect("frame after the resizes");
    drop(renderer);
    session.assert_all_released("renderer drop");
}

#[test]
fn swapchain_is_not_replaced_while_the_gpu_may_use_it() {
    check_resize_with_failed_wait(
        "swapchain_is_not_replaced_while_the_gpu_may_use_it",
        SurfaceSize { width: 160, height: 120 },
        "vkDeviceWaitIdle",
    );
}

#[test]
fn backdrop_target_is_not_destroyed_while_the_gpu_may_use_it() {
    check_resize_with_failed_wait(
        "backdrop_target_is_not_destroyed_while_the_gpu_may_use_it",
        SurfaceSize { width: 0, height: 0 },
        "vkWaitForFences",
    );
}

/// Path coverage layers that a failed frame was going to make sampleable, followed by a frame
/// without paths, are still handled once a path is drawn again.
#[test]
fn path_targets_of_a_failed_frame_become_sampleable_later() {
    let session = FaultSession::start();
    let with_path = scene_creating_all_targets();
    let without_path = two_squares(0.0, 1.0, &[]);
    let mut call_index = 0;
    loop {
        call_index += 1;
        let mut renderer = new_headless().expect("headless vulkan init");
        create_mipmapped_texture(&mut renderer);
        let mut render = |scene| {
            let mut pixels = vec![0u8; (SIZE.width * SIZE.height * 4) as usize];
            renderer.render_to_pixels(scene, SIZE, CLEAR, &mut pixels)
        };
        session.fail_call(call_index);
        let result = render(&with_path);
        let Some(call) = session.disarm() else {
            result.expect("frame without injected failure");
            break;
        };
        render(&without_path).expect("frame without path");
        render(&with_path).expect("frame with path");
        session.assert_no_violations(&format!("call {call_index} ({call})"));
    }
    assert!(call_index > 80, "only {call_index} failure points were reached");
}
