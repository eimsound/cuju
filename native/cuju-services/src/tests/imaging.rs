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

fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        output.push(ALPHABET[((triple >> 18) & 0x3F) as usize] as char);
        output.push(ALPHABET[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() >= 2 {
            output.push(ALPHABET[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() == 3 {
            output.push(ALPHABET[(triple & 0x3F) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

#[test]
fn svg_decoder_blocks_local_file_and_file_url_hrefs_while_rendering_inline_data_and_text() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let decoder = LinuxImageDecoder::new();

    // Write a real valid opaque red PNG on disk: an unhardened `usvg` resolver would read this
    // file and paint `[255, 0, 0, 255]` pixels onto the SVG canvas!
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let secret_png_path = std::env::temp_dir().join(format!(
        "cuju_svg_exfil_probe_{}_{nanoseconds}.png",
        std::process::id()
    ));
    let red_png = encode_test_png(4, 4, png::ColorType::Rgba, &[255, 0, 0, 255].repeat(16));
    fs::write(&secret_png_path, &red_png).expect("write probe PNG");

    let raw_path_href = secret_png_path.to_string_lossy().into_owned();
    let file_url_href = format!("file://{raw_path_href}");
    for blocked_href in ["/etc/passwd", raw_path_href.as_str(), file_url_href.as_str()] {
        let malicious_svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
                <image href="{blocked_href}" x="0" y="0" width="16" height="16"/>
            </svg>"#
        );
        let decoded = decoder
            .decode_svg(malicious_svg.as_bytes(), 16, 16)
            .expect("SVG with blocked external href should still parse cleanly");
        assert!(
            decoded.pixels.iter().all(|&byte| byte == 0),
            "blocked `<image href=\"{blocked_href}\"/>` must never read from disk or render pixels"
        );
    }
    let _ = fs::remove_file(&secret_png_path);

    // Inline `data:image/png;base64,...` + inline vector `<rect>` + `<text>` MUST continue to render!
    let mut probe_fontdb = resvg::usvg::fontdb::Database::new();
    probe_fontdb.load_system_fonts();
    let preferred_family = [
        "DejaVu Sans",
        "Noto Sans",
        "Liberation Sans",
        "Ubuntu",
        "Cantarell",
        "Arial",
    ]
    .into_iter()
    .find(|candidate| {
        probe_fontdb.faces().any(|face| {
            face.families
                .iter()
                .any(|(family, _)| family.eq_ignore_ascii_case(candidate))
        })
    })
    .map(str::to_owned)
    .or_else(|| {
        probe_fontdb
            .faces()
            .find_map(|face| face.families.first().map(|(family, _)| family.clone()))
    });
    let font_family_attr = preferred_family
        .as_deref()
        .unwrap_or("sans-serif");

    let green_png = encode_test_png(2, 2, png::ColorType::Rgba, &[0, 255, 0, 255].repeat(4));
    let inline_data_uri = format!("data:image/png;base64,{}", base64_encode(&green_png));
    let valid_inline_svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32">
            <image href="{inline_data_uri}" x="0" y="0" width="16" height="16"/>
            <rect x="20" y="4" width="12" height="12" fill="#0000ff"/>
            <text x="4" y="28" font-family="{font_family_attr}" font-size="14" fill="#ffffff">Cuju</text>
        </svg>"##
    );
    let rendered = decoder
        .decode_svg(valid_inline_svg.as_bytes(), 64, 32)
        .expect("decode valid inline SVG with data URI and <text>");
    // Pixel (8, 8) inside inline `data:` PNG must be opaque green `[0, 255, 0, 255]`.
    let data_img_pixel = (8 * 64 + 8) * 4;
    assert_eq!(
        &rendered.pixels[data_img_pixel..data_img_pixel + 4],
        &[0, 255, 0, 255]
    );
    // Pixel (26, 10) inside `<rect>` must be opaque blue `[0, 0, 255, 255]`.
    let rect_pixel = (10 * 64 + 26) * 4;
    assert_eq!(&rendered.pixels[rect_pixel..rect_pixel + 4], &[0, 0, 255, 255]);

    // If the host has an installed Latin system font in fontdb, `<text>` in rows y=16..32 must
    // also rasterize non-zero alpha glyph pixels.
    if preferred_family.is_some() {
        let bottom_half = &rendered.pixels[16 * 64 * 4..];
        assert!(
            bottom_half.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0),
            "expected `<text>` element to rasterize visible glyph pixels when system fonts exist"
        );
    }
}
