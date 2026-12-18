//! SVG and raster decoding, including malformed input rejection.

use cuju_platform::{ImageDecoder, TextureFormat};

use crate::{imaging, LinuxImageDecoder, MAX_IMAGE_DIMENSION};
use crate::tests::support::{
    encode_test_gif_2x2, encode_test_png, encode_test_webp_1x1_rgba, MINIMAL_JPEG_1X1,
};

#[test]
fn svg_decoding_renders_red_rect_premultiplied() {
    let decoder = LinuxImageDecoder::new();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32">
            <rect x="4" y="4" width="24" height="24" fill="rgba(255, 0, 0, 1.0)"/>
        </svg>"#;

    let image = decoder.decode_svg(svg, 32, 32).expect("decode svg");
    assert_eq!(image.width, 32);
    assert_eq!(image.height, 32);
    assert_eq!(image.format, TextureFormat::Rgba8Premultiplied);
    assert_eq!(image.pixels.len(), 32 * 32 * 4);

    // Corner (0, 0) outside rect must be transparent.
    assert_eq!(&image.pixels[0..4], &[0, 0, 0, 0]);
    // Center (16, 16) inside rect must be opaque red.
    let center = (16 * 32 + 16) * 4;
    assert_eq!(&image.pixels[center..center + 4], &[255, 0, 0, 255]);
}

#[test]
fn raster_decoding_png_jpeg_webp_gif_premultiplied_rgba8() {
    let decoder = LinuxImageDecoder::new();

    // PNG (RGBA with 50% alpha -> premultiplied!)
    let png_bytes = encode_test_png(
        2,
        1,
        png::ColorType::Rgba,
        &[200, 100, 50, 128, 255, 0, 0, 255],
    );
    let png_image = decoder.decode_raster(&png_bytes).expect("decode png");
    assert_eq!((png_image.width, png_image.height), (2, 1));
    assert_eq!(png_image.format, TextureFormat::Rgba8Premultiplied);
    assert_eq!(png_image.pixels[0], imaging::premultiply_channel(200, 128));
    assert_eq!(png_image.pixels[1], imaging::premultiply_channel(100, 128));
    assert_eq!(png_image.pixels[2], imaging::premultiply_channel(50, 128));
    assert_eq!(png_image.pixels[3], 128);
    assert_eq!(&png_image.pixels[4..8], &[255, 0, 0, 255]);

    // PNG Grayscale + Alpha, RGB8, and L8
    let png_luma_alpha = encode_test_png(1, 1, png::ColorType::GrayscaleAlpha, &[200, 128]);
    let luma_alpha_image = decoder
        .decode_raster(&png_luma_alpha)
        .expect("decode LA8 png");
    let premultiplied = imaging::premultiply_channel(200, 128);
    assert_eq!(
        luma_alpha_image.pixels,
        vec![premultiplied, premultiplied, premultiplied, 128]
    );

    let png_rgb = encode_test_png(1, 1, png::ColorType::Rgb, &[12, 34, 56]);
    let rgb_image = decoder.decode_raster(&png_rgb).expect("decode RGB8 png");
    assert_eq!(rgb_image.pixels, vec![12, 34, 56, 255]);

    let png_grayscale = encode_test_png(1, 1, png::ColorType::Grayscale, &[77]);
    let grayscale_image = decoder
        .decode_raster(&png_grayscale)
        .expect("decode L8 png");
    assert_eq!(grayscale_image.pixels, vec![77, 77, 77, 255]);

    // JPEG (1x1 minimal JFIF)
    let jpeg_image = decoder
        .decode_raster(MINIMAL_JPEG_1X1)
        .expect("decode jpeg");
    assert_eq!((jpeg_image.width, jpeg_image.height), (1, 1));
    assert_eq!(jpeg_image.format, TextureFormat::Rgba8Premultiplied);
    assert_eq!(jpeg_image.pixels.len(), 4);
    assert_eq!(jpeg_image.pixels[3], 255);

    // WebP (1x1 lossless RGBA with partial alpha -> premultiplied!)
    let webp_bytes = encode_test_webp_1x1_rgba(200, 80, 40, 128);
    let webp_image = decoder.decode_raster(&webp_bytes).expect("decode webp");
    assert_eq!((webp_image.width, webp_image.height), (1, 1));
    assert_eq!(webp_image.format, TextureFormat::Rgba8Premultiplied);
    assert_eq!(
        webp_image.pixels,
        vec![
            imaging::premultiply_channel(200, 128),
            imaging::premultiply_channel(80, 128),
            imaging::premultiply_channel(40, 128),
            128
        ]
    );

    // GIF (2x2 GIF89a)
    let gif_bytes = encode_test_gif_2x2();
    let gif_image = decoder.decode_raster(&gif_bytes).expect("decode gif");
    assert_eq!((gif_image.width, gif_image.height), (2, 2));
    assert_eq!(gif_image.format, TextureFormat::Rgba8Premultiplied);
    assert_eq!(&gif_image.pixels[0..4], &[255, 0, 0, 255]);
    assert_eq!(&gif_image.pixels[4..8], &[0, 255, 0, 255]);
    assert_eq!(&gif_image.pixels[8..12], &[0, 255, 0, 255]);
    assert_eq!(&gif_image.pixels[12..16], &[255, 0, 0, 255]);
}

#[test]
fn decoders_reject_malformed_truncated_and_oversized_inputs_without_panicking() {
    let decoder = LinuxImageDecoder::new();

    // Empty & garbage raster inputs
    assert!(decoder.decode_raster(&[]).is_err());
    assert!(decoder.decode_raster(b"not an image at all").is_err());

    // Truncated PNG, JPEG, WebP, GIF headers
    assert!(decoder.decode_raster(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).is_err());
    assert!(decoder.decode_raster(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]).is_err());
    assert!(decoder.decode_raster(b"RIFF\x10\x00\x00\x00WEBP").is_err());
    assert!(decoder.decode_raster(b"GIF89a\x01\x00").is_err());

    // Forged oversized PNG header (width = 1_000_000, height = 1_000_000)
    let mut huge_png = encode_test_png(1, 1, png::ColorType::Rgba, &[0, 0, 0, 255]);
    huge_png[16..20].copy_from_slice(&1_000_000u32.to_be_bytes());
    huge_png[20..24].copy_from_slice(&1_000_000u32.to_be_bytes());
    assert!(decoder.decode_raster(&huge_png).is_err());

    // Invalid SVG inputs & zero/oversized dimensions
    let valid_svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>";
    assert!(decoder.decode_svg(&[], 16, 16).is_err());
    assert!(decoder.decode_svg(b"<not-svg>", 16, 16).is_err());
    assert!(decoder.decode_svg(valid_svg, 0, 16).is_err());
    assert!(decoder.decode_svg(valid_svg, 16, 0).is_err());
    assert!(decoder.decode_svg(valid_svg, MAX_IMAGE_DIMENSION + 1, 16).is_err());
}
