//! Scene POD layout and `SceneData` codec tests.

use core::mem::{align_of, offset_of, size_of};

use crate::*;

#[test]
fn pod_layout_smoke() {
    let size = SurfaceSize {
        width: 1280,
        height: 720,
    };
    let bytes = bytemuck::bytes_of(&size);
    assert_eq!(bytes.len(), 8);
    assert_eq!(PLATFORM_ABI_VERSION, 1);
}

#[test]
fn gpu_primitive_and_header_layouts_match_contract() {
    assert_eq!(size_of::<FrameHeader>(), 64);
    assert_eq!(align_of::<FrameHeader>(), 8);
    assert_eq!(offset_of!(FrameHeader, frame_id), 0);
    assert_eq!(offset_of!(FrameHeader, next_frame_delay_ms), 8);
    assert_eq!(offset_of!(FrameHeader, protocol_version), 16);
    assert_eq!(offset_of!(FrameHeader, render_mode), 20);
    assert_eq!(offset_of!(FrameHeader, flags), 24);
    assert_eq!(offset_of!(FrameHeader, clear_color_rgba8), 28);
    assert_eq!(offset_of!(FrameHeader, clip_count), 32);
    assert_eq!(offset_of!(FrameHeader, path_fill_count), 60);

    assert_eq!(size_of::<SceneHeader>(), 64);
    assert_eq!(size_of::<ClipRect>(), 48);
    assert_eq!(size_of::<Quad>(), 96);
    assert_eq!(size_of::<Shadow>(), 112);
    assert_eq!(size_of::<Underline>(), 64);
    assert_eq!(size_of::<MonoSprite>(), 64);
    assert_eq!(size_of::<PolySprite>(), 96);
    assert_eq!(size_of::<LayerComposite>(), 80);
    assert_eq!(size_of::<PathFill>(), 56);
    assert_eq!(size_of::<PathVertex>(), 16);
    assert_eq!(size_of::<DamageRect>(), 16);

    let header = FrameHeader {
        clear_color_rgba8: 0x3366_99FF,
        render_mode: 1,
        flags: FrameFlags::HAS_FRAME_CHANGES.bits() | FrameFlags::HAS_A11Y_DIFF.bits(),
        ..Default::default()
    };
    assert_eq!(header.mode(), Some(RenderMode::PaintSink));
    assert!(header.frame_flags().contains(FrameFlags::HAS_FRAME_CHANGES));
    assert!(header.frame_flags().contains(FrameFlags::HAS_A11Y_DIFF));
    let rgba = header.clear_color_f32();
    assert!((rgba[0] - 0x33 as f32 / 255.0).abs() < 1e-6);
    assert!((rgba[1] - 0x66 as f32 / 255.0).abs() < 1e-6);
    assert!((rgba[2] - 0x99 as f32 / 255.0).abs() < 1e-6);
    assert!((rgba[3] - 1.0).abs() < 1e-6);
}

#[test]
fn scene_data_roundtrip() {
    let scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, 800.0, 600.0],
            corner_radii: [8.0, 8.0, 8.0, 8.0],
            transform: [1.5, 10.0, 20.0],
            clip_flags: 1,
        }],
        quads: vec![Quad {
            order: 1,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [12.0, 24.0, 200.0, 120.0],
            background: [0.1, 0.2, 0.3, 1.0],
            border_color: [0.9, 0.8, 0.7, 1.0],
            corner_radii: [4.0, 6.0, 8.0, 10.0],
            border_widths: [1.0, 2.0, 3.0, 4.0],
        }],
        shadows: vec![Shadow {
            order: 2,
            clip: 0,
            layer: 0,
            inset: 1,
            bounds: [12.0, 24.0, 200.0, 120.0],
            corner_radii: [4.0; 4],
            shape_bounds: [14.0, 28.0, 196.0, 112.0],
            shape_radii: [4.0; 4],
            color: [0.0, 0.0, 0.0, 0.45],
            sigma: 6.5,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        underlines: vec![Underline {
            order: 3,
            clip: 0,
            wavy: 1,
            layer: 0,
            bounds: [20.0, 80.0, 100.0, 6.0],
            color: [1.0, 0.0, 0.0, 1.0],
            thickness: 1.5,
            amplitude: 2.0,
            wavelength: 8.0,
            reserved0: 0,
        }],
        monochrome_sprites: vec![MonoSprite {
            order: 4,
            clip: 0,
            texture_id: 7,
            layer: 0,
            bounds: [30.0, 40.0, 16.0, 18.0],
            color: [1.0, 1.0, 1.0, 1.0],
            source: [0.0, 0.0, 16.0, 18.0],
        }],
        polychrome_sprites: vec![PolySprite {
            order: 5,
            clip: 0,
            texture_id: 9,
            layer: 1,
            bounds: [50.0, 60.0, 64.0, 64.0],
            source: [0.0, 0.0, 64.0, 64.0],
            corner_radii: [8.0; 4],
            tint: [1.0, 1.0, 1.0, 0.9],
            nearest: 1,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        layers: vec![LayerComposite {
            order: 6,
            clip: 0,
            layer: 0,
            source: 1,
            bounds: [0.0, 0.0, 300.0, 300.0],
            corner_radii: [12.0; 4],
            content_bounds: [0.0, 0.0, 300.0, 300.0],
            opacity: 0.85,
            backdrop_sigma: 12.0,
            flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        }],
        path_fills: vec![PathFill {
            order: 7,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [10.0, 10.0, 40.0, 40.0],
            color: [0.2, 0.6, 1.0, 1.0],
            fill_rule: 0,
            vertex_start: 0,
        }],
        path_vertices: vec![
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 40.0,
                y: 0.0,
                u: 1.0,
                v: 0.0,
            },
            PathVertex {
                x: 20.0,
                y: 40.0,
                u: 0.5,
                v: 1.0,
            },
        ],
        damage_rectangles: vec![DamageRect {
            x: -4,
            y: 8,
            width: 256,
            height: 128,
        }],
    };

    let encoded = encode_scene(&scene);
    assert_eq!(encoded.len() % 8, 0);
    let decoded = decode_scene(&encoded).expect("scene decode must succeed");
    assert_eq!(decoded, scene);
}

#[test]
fn scene_decoder_rejects_malformed_inputs() {
    assert!(matches!(
        decode_scene(&[0u8; 12]),
        Err(CodecError::UnexpectedEof {
            needed: 64,
            remaining: 12
        })
    ));

    let mut bad_magic = encode_scene(&SceneData::default());
    bad_magic[0..4].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
    assert!(matches!(
        decode_scene(&bad_magic),
        Err(CodecError::InvalidMagic { .. })
    ));

    let mut bad_version = encode_scene(&SceneData::default());
    bad_version[4..8].copy_from_slice(&99u32.to_le_bytes());
    assert!(matches!(
        decode_scene(&bad_version),
        Err(CodecError::UnsupportedVersion {
            expected: 1,
            actual: 99
        })
    ));

    // Forged huge count must error cleanly without trying to allocate gigantic buffers.
    let mut forged = encode_scene(&SceneData::default());
    forged[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode_scene(&forged),
        Err(CodecError::UnexpectedEof { .. } | CodecError::LengthOverflow { .. })
    ));

    let mut trailing = encode_scene(&SceneData::default());
    trailing.extend_from_slice(&[1, 2, 3]);
    assert_eq!(
        decode_scene(&trailing),
        Err(CodecError::TrailingBytes { count: 3 })
    );
}
