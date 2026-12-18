//! Headless rendering and pixel sampling fixtures.

use cuju_platform::{ClipRect, Renderer, SceneData, SurfaceSize};

use crate::*;

pub(super) fn pixel_at(buffer: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        buffer[index],
        buffer[index + 1],
        buffer[index + 2],
        buffer[index + 3],
    ]
}

pub(super) fn identity_clip(width: f32, height: f32) -> ClipRect {
    ClipRect {
        bounds: [0.0, 0.0, width, height],
        corner_radii: [0.0; 4],
        transform: [1.0, 0.0, 0.0],
        clip_flags: 0,
    }
}

pub(super) fn render_offscreen(
    renderer: &mut VulkanRenderer,
    scene: &SceneData,
    width: u32,
    height: u32,
    clear: [f32; 4],
) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    renderer
        .render_to_pixels(scene, SurfaceSize { width, height }, clear, &mut pixels)
        .expect("render_to_pixels failed");
    pixels
}
