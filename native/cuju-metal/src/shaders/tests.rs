use core::mem::size_of;
use std::collections::BTreeMap;

use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PathVertex, PolySprite, Quad,
    SceneData, Shadow, SurfaceSize, Underline,
};

use super::*;
use crate::damage::PxRect;

#[test]
fn generated_msl_contains_all_entry_points_structs_and_bindings() {
    assert!(
        GENERATED_MSL.starts_with("// language: metal2.3"),
        "generated MSL must target Metal 2.3+"
    );
    assert!(
        !GENERATED_MSL.contains("fake"),
        "generated MSL must not contain fake missing bindings"
    );

    for entry_point in ENTRY_POINTS {
        assert!(
            GENERATED_MSL.contains(&format!("{entry_point}(")),
            "generated MSL is missing entry point `{entry_point}`"
        );
    }

    for &(struct_name, _) in GPU_STRUCT_SIZES {
        let declaration = format!("struct {struct_name} {{");
        assert!(
            GENERATED_MSL.contains(&declaration),
            "generated MSL is missing struct `{struct_name}`"
        );
    }

    for slot in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, BUFFER_INDEX_SIZES] {
        assert!(
            GENERATED_MSL.contains(&format!("[[buffer({slot})]]")),
            "generated MSL missing [[buffer({slot})]]"
        );
    }
    for texture_slot in [
        TEXTURE_INDEX_BOUND,
        TEXTURE_INDEX_PATH_COVERAGE,
        TEXTURE_INDEX_PATH_PICTURES,
        TEXTURE_INDEX_BACKDROP,
    ] {
        assert!(
            GENERATED_MSL.contains(&format!("[[texture({texture_slot})]]")),
            "generated MSL missing [[texture({texture_slot})]]"
        );
    }
    assert!(GENERATED_MSL.contains(&format!("[[sampler({SAMPLER_INDEX_LINEAR})]]")));
}

#[test]
fn metal_buffer_alignment_ring_sizing_and_blur_taps() {
    assert_eq!(align_up_256(0), 0);
    assert_eq!(align_up_256(1), 256);
    assert_eq!(align_up_256(256), 256);
    assert_eq!(align_up_256(257), 512);
    assert_eq!(align_target_dim(1, 4096), 64);
    assert_eq!(align_target_dim(65, 4096), 128);
    assert_eq!(align_target_dim(5000, 4096), 4096);

    let layout = FrameBufferLayout::compute(10, 5, 4, 2, 1, 3, 2, 1);
    assert_eq!(layout.quads_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.mono_sprites_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.clips_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.shadows_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.underlines_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.poly_sprites_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.composites_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.paths_offset % METAL_BUFFER_ALIGNMENT, 0);
    assert_eq!(layout.sizes.quads_bytes, 10 * 96);
    assert_eq!(layout.sizes.clips_bytes, 4 * 48);
    assert!(layout.total_bytes >= MIN_FRAME_BUFFER_BYTES);
    assert_eq!(FRAMES_IN_FLIGHT, 3);

    assert_eq!(FrameBufferLayout::ring_slot_capacity(65536, 32768), 65536);
    assert_eq!(FrameBufferLayout::ring_slot_capacity(65536, 70000), 131072);

    let mut blur = BlurUniforms::default();
    let taps = compute_blur_taps(4.0, &mut blur);
    assert!(taps >= 2 && (taps as usize) <= MAX_BLUR_TAPS);
    let mut weight_sum = blur.taps[0][1];
    for tap_index in 1..(taps as usize) {
        weight_sum += 2.0 * blur.taps[tap_index][1];
    }
    assert!(
        (weight_sum - 1.0).abs() < 1e-4,
        "Gaussian weights must sum to 1, got {weight_sum}"
    );
}

#[test]
fn all_eleven_gpu_struct_sizes_and_prepared_scene_batching() {
    assert_eq!(size_of::<ClipRect>(), 48);
    assert_eq!(size_of::<Quad>(), 96);
    assert_eq!(size_of::<Shadow>(), 112);
    assert_eq!(size_of::<Underline>(), 64);
    assert_eq!(size_of::<MonoSprite>(), 64);
    assert_eq!(size_of::<PolySprite>(), 96);
    assert_eq!(size_of::<LayerComposite>(), 80);
    assert_eq!(size_of::<PathFill>(), 56);
    assert_eq!(size_of::<GpuPathFill>(), 64);
    assert_eq!(size_of::<Uniforms>(), 32);
    assert_eq!(size_of::<CompositeUniforms>(), 48);
    assert_eq!(size_of::<BlurUniforms>(), 560);
    assert_eq!(GPU_STRUCT_SIZES.len(), 11);
    assert_eq!(ENTRY_POINTS.len(), 26);

    let scene = SceneData {
        quads: vec![
            Quad {
                order: 2,
                layer: 0,
                bounds: [0.0, 0.0, 100.0, 100.0],
                ..Quad::default()
            },
            Quad {
                order: 1,
                layer: 0,
                bounds: [10.0, 10.0, 50.0, 50.0],
                ..Quad::default()
            },
        ],
        shadows: vec![Shadow {
            order: 1,
            layer: 0,
            bounds: [10.0, 10.0, 50.0, 50.0],
            ..Shadow::default()
        }],
        ..SceneData::default()
    };
    let mut prepared = PreparedScene::default();
    let layout = prepared.prepare(
        &scene,
        SurfaceSize {
            width: 800,
            height: 600,
        },
        16_384,
    );
    assert_eq!(prepared.clips.len(), 1);
    assert_eq!(prepared.quads[0].order, 1);
    assert_eq!(prepared.quads[1].order, 2);
    assert_eq!(prepared.batches.len(), 2);
    assert_eq!(prepared.batches[0].kind, PrimitiveKind::Shadow);
    assert_eq!(prepared.batches[1].kind, PrimitiveKind::Quad);
    assert_eq!(prepared.batches[1].count, 2);
    assert_eq!(layout.sizes.quads_bytes, 2 * 96);
    assert_eq!(layout.sizes.shadows_bytes, 112);
}

#[test]
fn wire_path_fill_converts_to_gpu_path_fill_with_vertex_start_and_fill_rule() {
    let scene = SceneData {
        path_fills: vec![
            PathFill {
                order: 10,
                clip: 0,
                vertex_count: 5,
                layer: 0,
                bounds: [20.0, 30.0, 40.0, 20.0],
                color: [1.0, 0.0, 0.0, 1.0],
                fill_rule: PATH_FILL_RULE_EVEN_ODD,
                vertex_start: 3,
            },
            PathFill {
                order: 5,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [5.0, 5.0, 10.0, 10.0],
                color: [0.0, 1.0, 0.0, 1.0],
                fill_rule: PATH_FILL_RULE_NONZERO,
                vertex_start: 0,
            },
            PathFill {
                order: 20,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [500.0, 500.0, 20.0, 20.0],
                color: [0.0, 0.0, 1.0, 1.0],
                fill_rule: PATH_FILL_RULE_NONZERO,
                vertex_start: 0,
            },
        ],
        path_vertices: vec![
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 10.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 5.0,
                y: 10.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 40.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 20.0,
                y: 20.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 1.0,
                y: 1.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 2.0,
                y: 2.0,
                u: 0.0,
                v: 0.0,
            },
        ],
        ..SceneData::default()
    };

    let mut prepared = PreparedScene::default();
    let layout = prepared.prepare(
        &scene,
        SurfaceSize {
            width: 200,
            height: 200,
        },
        4096,
    );
    assert_eq!(prepared.gpu_path_fills.len(), 3);
    assert_eq!(layout.sizes.paths_bytes, 3 * 64);

    assert_eq!(prepared.gpu_path_fills[0].order, 5);
    assert_eq!(prepared.gpu_path_fills[0].piece_count, 3);
    assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-5.0, -5.0]);

    assert_eq!(prepared.gpu_path_fills[1].order, 10);
    assert_eq!(prepared.gpu_path_fills[1].piece_count, 3);
    assert_eq!(prepared.gpu_path_fills[1].coverage_offset, [-9.0, -30.0]);

    assert_eq!(prepared.gpu_path_fills[2].order, 20);
    assert_eq!(prepared.gpu_path_fills[2].piece_count, 0);
    assert_eq!(prepared.gpu_path_fills[2].color[3], 0.0);

    assert_eq!(prepared.path_draws.len(), 2);
    assert!(!prepared.path_draws[0].even_odd);
    assert_eq!(prepared.path_draws[0].scissor, PxRect::new(0, 0, 10, 10));
    assert!(prepared.path_draws[1].even_odd);
    assert_eq!(prepared.path_draws[1].scissor, PxRect::new(11, 0, 40, 20));
    assert_eq!(prepared.path_texture_width, 256);
    assert_eq!(prepared.path_texture_height, 20);
    assert_eq!(prepared.path_texture_layers, 1);
}

#[test]
fn wire_path_fill_applies_clip_scale_and_origin_offset() {
    let scene = SceneData {
        clips: vec![ClipRect {
            bounds: [30.0, 40.0, 100.0, 80.0],
            corner_radii: [0.0; 4],
            transform: [2.0, 10.0, 15.0],
            clip_flags: 0,
        }],
        path_fills: vec![
            PathFill {
                order: 1,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [12.0, 14.0, 25.0, 20.0],
                color: [1.0, 0.5, 0.25, 1.0],
                fill_rule: PATH_FILL_RULE_NONZERO,
                vertex_start: 0,
            },
            PathFill {
                order: 2,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [5.0, 10.0, 30.0, 25.0],
                color: [0.25, 0.5, 1.0, 1.0],
                fill_rule: PATH_FILL_RULE_EVEN_ODD,
                vertex_start: 3,
            },
        ],
        path_vertices: vec![
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 25.0,
                y: 5.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 10.0,
                y: 20.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 0.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 30.0,
                y: 0.0,
                u: 0.0,
                v: 0.0,
            },
            PathVertex {
                x: 15.0,
                y: 25.0,
                u: 0.0,
                v: 0.0,
            },
        ],
        ..SceneData::default()
    };

    let mut prepared = PreparedScene::default();
    let _layout = prepared.prepare(
        &scene,
        SurfaceSize {
            width: 400,
            height: 300,
        },
        4096,
    );

    assert_eq!(prepared.path_texture_width, 512);
    assert_eq!(prepared.path_texture_height, 45);
    assert_eq!(prepared.path_texture_layers, 1);
    assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-34.0, -43.0]);
    assert_eq!(prepared.gpu_path_fills[1].coverage_offset, [21.0, -40.0]);
    assert_eq!(
        prepared.path_vertices_xy,
        vec![
            [0.0, 0.0],
            [50.0, 10.0],
            [20.0, 40.0],
            [41.0, -5.0],
            [101.0, -5.0],
            [71.0, 45.0],
        ]
    );
}

#[test]
fn quad_classification_and_primitive_rank_match_protocol_schema() {
    let clips = [ClipRect {
        bounds: [0.0, 0.0, 800.0, 600.0],
        corner_radii: [0.0; 4],
        transform: [1.0, 0.0, 0.0],
        clip_flags: 0,
    }];
    let opaque_quad = Quad {
        bounds: [10.0, 20.0, 100.0, 50.0],
        background: [0.2, 0.4, 0.6, 1.0],
        ..Quad::default()
    };
    assert_eq!(classify_quad(&opaque_quad, &clips), QuadDrawMode::Opaque);

    let translucent_quad = Quad {
        background: [0.2, 0.4, 0.6, 0.5],
        ..opaque_quad
    };
    assert_eq!(
        classify_quad(&translucent_quad, &clips),
        QuadDrawMode::Simple
    );

    let transparent_quad = Quad {
        background: [0.0, 0.0, 0.0, 0.0],
        ..opaque_quad
    };
    assert_eq!(classify_quad(&transparent_quad, &clips), QuadDrawMode::Skip);

    let large_rounded_quad = Quad {
        bounds: [0.0, 0.0, 200.0, 200.0],
        background: [1.0, 1.0, 1.0, 1.0],
        corner_radii: [8.0; 4],
        ..Quad::default()
    };
    assert_eq!(
        classify_quad(&large_rounded_quad, &clips),
        QuadDrawMode::Split {
            interior_opaque: true,
            skip_interior: false,
        }
    );

    let schema = include_str!("../../../../protocol/schema.toml");
    let section_start = schema
        .find("[enums.prim_rank]")
        .expect("schema.toml must define [enums.prim_rank]");
    let section = &schema[section_start..];
    let section_end = section[1..]
        .find("\n[")
        .map_or(section.len(), |offset| offset + 1);
    let prim_rank_block = &section[..section_end];

    let mut schema_ranks = BTreeMap::new();
    for raw_line in prim_rank_block.lines().skip(1) {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (key, raw_value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("invalid [enums.prim_rank] entry: `{raw_line}`"));
        let parsed_value: u64 = raw_value.trim().parse().unwrap_or_else(|error| {
            panic!("invalid [enums.prim_rank] integer in `{raw_line}`: {error}")
        });
        let previous = schema_ranks.insert(key.trim().to_string(), parsed_value);
        assert!(
            previous.is_none(),
            "duplicate key `{}` in [enums.prim_rank]",
            key.trim()
        );
    }

    let rust_ranks: BTreeMap<String, u64> = [
        ("Shadow", PrimitiveKind::Shadow),
        ("Quad", PrimitiveKind::Quad),
        ("Underline", PrimitiveKind::Underline),
        ("MonoSprite", PrimitiveKind::MonoSprite),
        ("PolySprite", PrimitiveKind::PolySprite),
        ("Layer", PrimitiveKind::Layer),
        ("PathFill", PrimitiveKind::Path),
    ]
    .into_iter()
    .map(|(name, kind)| (String::from(name), u64::from(kind.rank())))
    .collect();
    assert_eq!(rust_ranks.len(), PrimitiveKind::COUNT);
    assert_eq!(
        rust_ranks, schema_ranks,
        "PrimitiveKind::rank() must bidirectionally match protocol/schema.toml [enums.prim_rank]"
    );
}

#[test]
fn premultiply_rgba8_matches_rounded_alpha_convention() {
    let source: [u8; 20] = [
        255, 128, 64, 0,
        255, 128, 64, 255,
        200, 100, 50, 128,
        127, 128, 255, 1,
        255, 255, 255, 127,
    ];
    let mut destination = [0xAAu8; 20];
    premultiply_rgba8_into(&source, &mut destination);

    assert_eq!(&destination[0..4], &[0, 0, 0, 0]);
    assert_eq!(&destination[4..8], &[255, 128, 64, 255]);
    assert_eq!(
        &destination[8..12],
        &[
            ((200u16 * 128 + 127) / 255) as u8,
            ((100u16 * 128 + 127) / 255) as u8,
            ((50u16 * 128 + 127) / 255) as u8,
            128,
        ]
    );
    assert_eq!(&destination[12..16], &[0, 1, 1, 1]);
    assert_eq!(&destination[16..20], &[127, 127, 127, 127]);
}
