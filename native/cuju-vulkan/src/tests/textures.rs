//! Sprite sampling, texture upload, and slot reuse tests.

use cuju_platform::{MonoSprite, PolySprite, Renderer, SceneData, SurfaceSize, TextureFormat};

use super::support::{identity_clip, pixel_at, render_offscreen};
use crate::*;

#[test]
fn mono_sprite_alpha8_glyph_mask_and_filtering() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    let texture = renderer
        .create_texture(
            SurfaceSize {
                width: 8,
                height: 8,
            },
            TextureFormat::Alpha8,
            false,
        )
        .expect("create Alpha8 texture");

    // 4x4 mask uploaded at (2, 2): left half 255, right half 128
    let mut mask = vec![0u8; 16];
    for row in 0..4 {
        mask[row * 4] = 255;
        mask[row * 4 + 1] = 255;
        mask[row * 4 + 2] = 128;
        mask[row * 4 + 3] = 128;
    }
    renderer
        .update_texture(texture, 2, 2, 4, 4, &mask)
        .expect("update Alpha8 sub-rect");

    let scene = SceneData {
        clips: vec![identity_clip(32.0, 32.0)],
        monochrome_sprites: vec![
            // 1:1 pixel-aligned green glyph at (4, 4)
            MonoSprite {
                order: 1,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [4.0, 4.0, 4.0, 4.0],
                color: [0.0, 1.0, 0.0, 1.0],
                source: [2.0, 2.0, 4.0, 4.0],
            },
            // 2x scaled glyph at (16, 4) -> bilinear subpixel filtered
            MonoSprite {
                order: 2,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [16.0, 4.0, 8.0, 8.0],
                color: [1.0, 1.0, 1.0, 1.0],
                source: [2.0, 2.0, 4.0, 4.0],
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 32, 32, [0.0, 0.0, 0.0, 1.0]);

    // 1:1 glyph: left side green=255, right side green≈128
    assert_eq!(pixel_at(&pixels, 32, 4, 5), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&pixels, 32, 5, 5), [0, 255, 0, 255]);
    let right = pixel_at(&pixels, 32, 6, 5);
    assert!(
        (right[1] as i32 - 128).abs() <= 1,
        "expected ~128 green on half-coverage texel, got {right:?}"
    );
    // Scaled glyph middle boundary (x=19/20) should be smoothly interpolated between 128 and 255
    let middle_left = pixel_at(&pixels, 32, 19, 7);
    let middle_right = pixel_at(&pixels, 32, 20, 7);
    assert!(
        middle_left[0] > middle_right[0] && middle_left[0] < 255 && middle_right[0] > 128,
        "expected bilinear interpolation across scaled mono mask boundary, got middle_left={middle_left:?} middle_right={middle_right:?}"
    );

    renderer.destroy_texture(texture).expect("destroy texture");
}

#[test]
fn poly_sprite_premul_rounded_tint_nearest_vs_linear_and_mipmaps() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // 4x4 checkerboard texture (mipmapped): left 2 columns white, right 2 columns red
    let texture = renderer
        .create_texture(
            SurfaceSize {
                width: 4,
                height: 4,
            },
            TextureFormat::Rgba8Premultiplied,
            true,
        )
        .expect("create mipmapped RGBA8 texture");
    let mut data = vec![0u8; 4 * 4 * 4];
    for y in 0..4 {
        for x in 0..4 {
            let offset = (y * 4 + x) * 4;
            if x < 2 {
                data[offset..offset + 4].copy_from_slice(&[255, 255, 255, 255]);
            } else {
                data[offset..offset + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
    }
    renderer
        .update_texture(texture, 0, 0, 4, 4, &data)
        .expect("upload RGBA8 texture");

    let scene = SceneData {
        clips: vec![identity_clip(64.0, 32.0)],
        polychrome_sprites: vec![
            // Nearest mode, scaled 4x to 16x16 at (4, 4) with rounded corners & blue-channel tint 0.5
            PolySprite {
                order: 1,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [4.0, 4.0, 16.0, 16.0],
                source: [0.0, 0.0, 4.0, 4.0],
                corner_radii: [6.0; 4],
                tint: [1.0, 1.0, 0.5, 1.0],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Linear mode, scaled 4x to 16x16 at (28, 4), no rounding, full white tint
            PolySprite {
                order: 2,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [28.0, 4.0, 16.0, 16.0],
                source: [0.0, 0.0, 4.0, 4.0],
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, 1.0],
                nearest: 0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Downscaled 1x1 at (52, 4) exercising generated mipmaps!
            PolySprite {
                order: 3,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [52.0, 4.0, 1.0, 1.0],
                source: [0.0, 0.0, 4.0, 4.0],
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, 1.0],
                nearest: 0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 64, 32, [0.0, 0.0, 0.0, 1.0]);

    // Nearest rounded corner clipped outside arc at (4, 4)
    assert_eq!(pixel_at(&pixels, 64, 4, 4), [0, 0, 0, 255]);
    // Nearest left half (x=11) is crisp tinted white -> (255, 255, ~128)
    let nearest_left = pixel_at(&pixels, 64, 11, 12);
    let nearest_right = pixel_at(&pixels, 64, 12, 12);
    assert_eq!(nearest_left[0], 255);
    assert_eq!(nearest_left[1], 255);
    assert!((nearest_left[2] as i32 - 128).abs() <= 1, "tint failed: {nearest_left:?}");
    assert_eq!(nearest_right, [255, 0, 0, 255]);

    // Linear mode boundary between white (255,255,255) and red (255,0,0) at x=35/36 is interpolated!
    let linear_left = pixel_at(&pixels, 64, 35, 12);
    let linear_right = pixel_at(&pixels, 64, 36, 12);
    assert!(
        linear_left[1] < 255 && linear_left[1] > linear_right[1] && linear_right[1] > 0,
        "expected linear interpolation across seam, got linear_left={linear_left:?} linear_right={linear_right:?}"
    );

    // Downscaled mipmapped pixel should average white + red -> (255, ~128, ~128, 255)
    let mipmap_pixel = pixel_at(&pixels, 64, 52, 4);
    assert_eq!(mipmap_pixel[0], 255);
    assert!(
        mipmap_pixel[1] > 80 && mipmap_pixel[1] < 180,
        "expected mipmapped average pixel, got {mipmap_pixel:?}"
    );

    renderer.destroy_texture(texture).expect("destroy texture");
}

#[test]
fn error_handling_and_texture_slot_reuse() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // Headless render() must report Unsupported
    assert!(matches!(
        renderer.render(&SceneData::default(), [0.0; 4]),
        Err(cuju_platform::PlatformError::Unsupported(_))
    ));

    // Zero-size or under-sized pixel buffer must report InvalidArgument
    let mut small = [0u8; 4];
    assert!(matches!(
        renderer.render_to_pixels(
            &SceneData::default(),
            SurfaceSize { width: 4, height: 4 },
            [0.0; 4],
            &mut small
        ),
        Err(cuju_platform::PlatformError::InvalidArgument(_))
    ));

    // Texture create -> destroy -> recreate reuses slot ID cleanly
    let first_texture = renderer
        .create_texture(SurfaceSize { width: 4, height: 4 }, TextureFormat::Alpha8, false)
        .expect("create first_texture");
    renderer.destroy_texture(first_texture).expect("destroy first_texture");
    assert!(renderer.destroy_texture(first_texture).is_err());
    let second_texture = renderer
        .create_texture(SurfaceSize { width: 4, height: 4 }, TextureFormat::Alpha8, false)
        .expect("create second_texture");
    assert_eq!(first_texture, second_texture);
    renderer.destroy_texture(second_texture).expect("destroy second_texture");
}

#[test]
fn rgba8_straight_alpha_is_premultiplied_on_upload() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // 2x1 straight-alpha texture:
    // texel (0,0): [255, 255, 255, 0]   -> transparent white; must NOT brighten background!
    // texel (1,0): [200, 100,  50, 128] -> premultiplied [100, 50, 25, 128]
    let texture = renderer
        .create_texture(
            SurfaceSize {
                width: 2,
                height: 1,
            },
            TextureFormat::Rgba8,
            false,
        )
        .expect("create rgba8 texture");
    let source_pixels: [u8; 8] = [255, 255, 255, 0, 200, 100, 50, 128];
    renderer
        .update_texture(texture, 0, 0, 2, 1, &source_pixels)
        .expect("update rgba8 texture");

    let background = [0.2, 0.4, 0.6, 1.0]; // [51, 102, 153, 255]
    let scene = SceneData {
        clips: vec![identity_clip(32.0, 16.0)],
        polychrome_sprites: vec![
            // Left square: samples texel (0,0) = transparent white
            PolySprite {
                order: 1,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [0.0, 0.0, 16.0, 16.0],
                source: [0.0, 0.0, 1.0, 1.0],
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, 1.0],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Right square: samples texel (1,0) = straight [200, 100, 50, 128]
            PolySprite {
                order: 1,
                clip: 0,
                texture_id: texture.0,
                layer: 0,
                bounds: [16.0, 0.0, 16.0, 16.0],
                source: [1.0, 0.0, 1.0, 1.0],
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, 1.0],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 32, 16, background);

    // Transparent white over [51, 102, 153, 255] must stay exact background [51, 102, 153, 255].
    let left = pixel_at(&pixels, 32, 8, 8);
    assert!(
        (left[0] as i32 - 51).abs() <= 1
            && (left[1] as i32 - 102).abs() <= 1
            && (left[2] as i32 - 153).abs() <= 1
            && left[3] == 255,
        "transparent white straight-alpha texel brightened background: {left:?}"
    );

    // Semi-transparent [200, 100, 50, 128] -> premul [100, 50, 25, 128]
    // Blended over [51, 102, 153, 255] with ONE, ONE_MINUS_SRC_ALPHA (1 - 128/255 = 0.498):
    // R ≈ 100 + 51 * 0.498 = 125.4 -> 125
    // G ≈  50 + 102 * 0.498 = 100.8 -> 101
    // B ≈  25 + 153 * 0.498 = 101.2 -> 101
    let right = pixel_at(&pixels, 32, 24, 8);
    assert!(
        (right[0] as i32 - 125).abs() <= 2
            && (right[1] as i32 - 101).abs() <= 2
            && (right[2] as i32 - 101).abs() <= 2
            && right[3] == 255,
        "straight-alpha Rgba8 blend mismatch (expected ~[125, 101, 101, 255]): {right:?}"
    );

    // Also verify against opaque black background: premul [100, 50, 25, 128] over [0, 0, 0, 255]
    let black_background_pixels =
        render_offscreen(&mut renderer, &scene, 32, 16, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(pixel_at(&black_background_pixels, 32, 8, 8), [0, 0, 0, 255]);
    let right_black = pixel_at(&black_background_pixels, 32, 24, 8);
    assert!(
        (right_black[0] as i32 - 100).abs() <= 1
            && (right_black[1] as i32 - 50).abs() <= 1
            && (right_black[2] as i32 - 25).abs() <= 1
            && right_black[3] == 255,
        "straight-alpha Rgba8 over black mismatch (expected ~[100, 50, 25, 255]): {right_black:?}"
    );

    renderer.destroy_texture(texture).expect("destroy rgba8 texture");
}
