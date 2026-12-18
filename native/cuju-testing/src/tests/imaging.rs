//! PPM/PNG export and image comparison reports.

use std::fs;

use cuju_platform::PlatformError;

use crate::{
    build_diff_rgba, compare_images, decode_png, decode_ppm, encode_png, encode_ppm, read_png,
    write_png, write_ppm,
};
use crate::tests::support::make_temp_dir;

#[test]
fn ppm_png_export_and_compare_images_report() {
    let temporary_directory = make_temp_dir("imaging");
    let width = 4u32;
    let height = 3u32;
    let mut expected = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let byte_offset = ((y * width + x) * 4) as usize;
            expected[byte_offset] = (x * 60) as u8;
            expected[byte_offset + 1] = (y * 80) as u8;
            expected[byte_offset + 2] = 128;
            expected[byte_offset + 3] = 255;
        }
    }

    // PPM encode & disk write
    let ppm = encode_ppm(width, height, &expected).expect("encode_ppm");
    let header = b"P6\n4 3\n255\n";
    assert!(ppm.starts_with(header));
    assert_eq!(ppm.len(), header.len() + (width * height * 3) as usize);
    assert_eq!(&ppm[header.len()..header.len() + 3], &[0, 0, 128]);
    let ppm_path = temporary_directory.0.join("sub/frame.ppm");
    write_ppm(&ppm_path, width, height, &expected).expect("write_ppm");
    assert_eq!(fs::read(&ppm_path).unwrap(), ppm);

    // PNG encode / decode / disk roundtrip
    let png_bytes = encode_png(width, height, &expected).expect("encode_png");
    let (decoded_width, decoded_height, decoded) = decode_png(&png_bytes).expect("decode_png");
    assert_eq!((decoded_width, decoded_height), (width, height));
    assert_eq!(decoded, expected);
    let png_path = temporary_directory.0.join("sub/frame.png");
    write_png(&png_path, width, height, &expected).expect("write_png");
    let (read_width, read_height, read_back) = read_png(&png_path).expect("read_png");
    assert_eq!((read_width, read_height), (width, height));
    assert_eq!(read_back, expected);

    // compare_images: within tolerance 1
    let mut near = expected.clone();
    near[0] = near[0].saturating_add(1);
    let ok_report = compare_images(&expected, &near, width, height, 1);
    assert!(ok_report.is_match());
    assert_eq!(ok_report.max_channel_difference, 1);
    assert_eq!(ok_report.mismatched_pixels, 0);
    assert!(ok_report.first_mismatch.is_none());
    assert!(ok_report.difference_rgba.is_none());

    // compare_images: mismatch at (2, 1) with delta 15
    let mut bad = expected.clone();
    let index = ((width + 2) * 4) as usize;
    bad[index + 2] = bad[index + 2].saturating_add(15);
    let bad_report = compare_images(&expected, &bad, width, height, 1);
    assert!(!bad_report.is_match());
    assert_eq!(bad_report.max_channel_difference, 15);
    assert_eq!(bad_report.mismatched_pixels, 1);
    let first = bad_report.first_mismatch.expect("first mismatch present");
    assert_eq!((first.x, first.y, first.channel_difference), (2, 1, 15));
    let difference = bad_report
        .difference_rgba
        .as_ref()
        .expect("visual diff buffer populated");
    // Mismatched pixel highlighted red (R = 128 + 15 = 143, G = 0, B = 0, A = 255)
    assert_eq!(&difference[index..index + 4], &[143, 0, 0, 255]);

    // PPM decode roundtrip
    let (ppm_width, ppm_height, ppm_decoded) = decode_ppm(&ppm).expect("decode_ppm");
    assert_eq!((ppm_width, ppm_height), (width, height));
    assert_eq!(ppm_decoded, expected);
}

#[test]
fn ppm_decode_comments_validation_and_large_zero_copy_no_oom() {
    // PPM header with comments and arbitrary whitespace
    let commented = b"P6\n# header comment\n2 1\n# maxval\n255\n\x01\x02\x03\xAA\xBB\xCC";
    let (width, height, rgba) = decode_ppm(commented).expect("decode commented PPM");
    assert_eq!((width, height), (2, 1));
    assert_eq!(rgba, vec![1, 2, 3, 255, 0xAA, 0xBB, 0xCC, 255]);

    // Error cases
    assert!(matches!(
        decode_ppm(b"P5\n1 1\n255\n\x00"),
        Err(PlatformError::DecodeFailed(_))
    ));
    assert!(matches!(
        decode_ppm(b"P6\n0 1\n255\n"),
        Err(PlatformError::DecodeFailed(_))
    ));
    assert!(matches!(
        decode_ppm(b"P6\n1 1\n65535\n\x00\x00\x00"),
        Err(PlatformError::DecodeFailed(_))
    ));
    assert!(matches!(
        decode_ppm(b"P6\n2 2\n255\n\x00\x01\x02"),
        Err(PlatformError::DecodeFailed(_))
    ));
    assert!(matches!(
        encode_ppm(0, 4, &[]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        encode_ppm(2, 2, &[0u8; 8]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(build_diff_rgba(&[0u8; 4], &[0u8; 4], 0, 0, 0).is_empty());

    // Large image (> 64 MiB RGBA8: 4160 x 4096 = 68,157,440 bytes > Clever's 64 MiB C heap cap!)
    // Proves encode_ppm, decode_ppm, and compare_images operate zero-copy without touching Clever's heap.
    let large_width = 4160u32;
    let large_height = 4096u32;
    let large_length = (large_width as usize) * (large_height as usize) * 4;
    assert!(large_length > 64 * 1024 * 1024);
    let mut large_rgba = vec![0x80u8; large_length];
    // Tag first and last pixels with distinct RGB values and alpha=255
    large_rgba[0] = 0x11;
    large_rgba[1] = 0x22;
    large_rgba[2] = 0x33;
    large_rgba[3] = 0xFF;
    let last = large_length - 4;
    large_rgba[last] = 0xDD;
    large_rgba[last + 1] = 0xEE;
    large_rgba[last + 2] = 0xFE;
    large_rgba[last + 3] = 0xFF;

    let large_ppm =
        encode_ppm(large_width, large_height, &large_rgba).expect("encode >64 MiB PPM");
    let header = b"P6\n4160 4096\n255\n";
    assert!(large_ppm.starts_with(header));
    assert_eq!(
        large_ppm.len(),
        header.len() + (large_width as usize) * (large_height as usize) * 3
    );

    let (decoded_width, decoded_height, decoded) =
        decode_ppm(&large_ppm).expect("decode >64 MiB PPM");
    assert_eq!((decoded_width, decoded_height), (large_width, large_height));
    assert_eq!(&decoded[0..4], &[0x11, 0x22, 0x33, 0xFF]);
    assert_eq!(&decoded[last..last + 4], &[0xDD, 0xEE, 0xFE, 0xFF]);

    let report = compare_images(&decoded, &decoded, large_width, large_height, 0);
    assert!(report.is_match());
    assert_eq!(report.max_channel_difference, 0);
}
