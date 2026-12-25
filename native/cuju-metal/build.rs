// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: this build script translates the Fuju-derived WGSL shaders
// (`shaders/wgsl/cuju.wgsl` and `storage.wgsl`, derived from `src/Fuju/Shaders/cuju.wgsl` of
// Fuju, https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks")
// into Metal Shading Language (and, on macOS hosts with the Metal toolchain, precompiled
// `.metallib` bytecode). Those shader artifacts remain under the Apache License, Version 2.0
// (`LICENSES/Apache-2.0.txt`). Cuju's own build script code is offered under the MIT License.
// See `NOTICE` and section 1.1 of `THIRD-PARTY-NOTICES.md`.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Metal buffer index reserved for Naga's runtime-sized storage buffer lengths table.
const METAL_SIZES_BUFFER_SLOT: u8 = 30;

/// Expected WGSL entry point count matching `cuju_metal::shaders::ENTRY_POINTS`.
const EXPECTED_ENTRY_POINT_COUNT: usize = 26;

fn verify_struct_layout(
    module: &naga::Module,
    name: &str,
    expected_span: u32,
    expected_members: &[(&str, u32)],
) {
    let found = module.types.iter().find_map(|(_, type_entry)| {
        if type_entry.name.as_deref() == Some(name)
            && let naga::TypeInner::Struct { members, span } = &type_entry.inner
        {
            return Some((members, *span));
        }
        None
    });

    let (members, span) =
        found.unwrap_or_else(|| panic!("WGSL struct `{name}` not found in compiled module"));

    assert_eq!(
        span, expected_span,
        "WGSL struct `{name}` size mismatch: got {span} bytes, expected {expected_span} bytes"
    );
    assert_eq!(
        members.len(),
        expected_members.len(),
        "WGSL struct `{name}` member count mismatch: got {}, expected {}",
        members.len(),
        expected_members.len()
    );

    for (index, (member, &(expected_name, expected_offset))) in
        members.iter().zip(expected_members.iter()).enumerate()
    {
        let actual_name = member.name.as_deref().unwrap_or("<unnamed>");
        assert_eq!(
            actual_name, expected_name,
            "WGSL struct `{name}` member #{index} name mismatch: got `{actual_name}`, expected `{expected_name}`"
        );
        assert_eq!(
            member.offset, expected_offset,
            "WGSL struct `{name}.{expected_name}` offset mismatch: got {}, expected {expected_offset}",
            member.offset
        );
    }
}

fn verify_all_layouts(module: &naga::Module) {
    verify_struct_layout(
        module,
        "ClipRect",
        48,
        &[
            ("bounds", 0),
            ("corner_radii", 16),
            ("transform", 32),
            ("clip_flags", 44),
        ],
    );

    verify_struct_layout(
        module,
        "Quad",
        96,
        &[
            ("order", 0),
            ("clip", 4),
            ("layer", 8),
            ("reserved1", 12),
            ("bounds", 16),
            ("background", 32),
            ("border_color", 48),
            ("corner_radii", 64),
            ("border_widths", 80),
        ],
    );

    verify_struct_layout(
        module,
        "Shadow",
        112,
        &[
            ("order", 0),
            ("clip", 4),
            ("layer", 8),
            ("inset", 12),
            ("bounds", 16),
            ("corner_radii", 32),
            ("shape_bounds", 48),
            ("shape_radii", 64),
            ("color", 80),
            ("sigma", 96),
            ("reserved0", 100),
            ("reserved1", 104),
            ("reserved2", 108),
        ],
    );

    verify_struct_layout(
        module,
        "Underline",
        64,
        &[
            ("order", 0),
            ("clip", 4),
            ("wavy", 8),
            ("layer", 12),
            ("bounds", 16),
            ("color", 32),
            ("thickness", 48),
            ("amplitude", 52),
            ("wavelength", 56),
            ("reserved0", 60),
        ],
    );

    verify_struct_layout(
        module,
        "MonoSprite",
        64,
        &[
            ("order", 0),
            ("clip", 4),
            ("texture_id", 8),
            ("layer", 12),
            ("bounds", 16),
            ("color", 32),
            ("source", 48),
        ],
    );

    verify_struct_layout(
        module,
        "PolySprite",
        96,
        &[
            ("order", 0),
            ("clip", 4),
            ("texture_id", 8),
            ("layer", 12),
            ("bounds", 16),
            ("source", 32),
            ("corner_radii", 48),
            ("tint", 64),
            ("nearest", 80),
            ("reserved0", 84),
            ("reserved1", 88),
            ("reserved2", 92),
        ],
    );

    verify_struct_layout(
        module,
        "LayerComposite",
        80,
        &[
            ("order", 0),
            ("clip", 4),
            ("layer", 8),
            ("source", 12),
            ("bounds", 16),
            ("corner_radii", 32),
            ("content_bounds", 48),
            ("opacity", 64),
            ("backdrop_sigma", 68),
            ("flags", 72),
            ("reserved0", 76),
        ],
    );

    verify_struct_layout(
        module,
        "PathFill",
        64,
        &[
            ("order", 0),
            ("clip", 4),
            ("piece_count", 8),
            ("layer", 12),
            ("bounds", 16),
            ("color", 32),
            ("is_color", 48),
            ("coverage_layer", 52),
            ("coverage_offset", 56),
        ],
    );

    verify_struct_layout(
        module,
        "Uniforms",
        32,
        &[
            ("viewport", 0),
            ("clip_count", 8),
            ("reserved", 12),
            ("origin", 16),
            ("reserved1", 24),
        ],
    );

    verify_struct_layout(
        module,
        "CompositeUniforms",
        48,
        &[
            ("content_rect", 0),
            ("backdrop_rect", 16),
            ("backdrop_size", 32),
            ("reserved", 40),
        ],
    );

    verify_struct_layout(
        module,
        "BlurUniforms",
        560,
        &[
            ("source_offset", 0),
            ("source_scale", 8),
            ("inverse_source_size", 16),
            ("direction", 24),
            ("tap_count", 32),
            ("reserved0", 36),
            ("reserved1", 40),
            ("reserved2", 44),
            ("taps", 48),
        ],
    );
}

fn build_binding_map() -> naga::back::msl::BindingMap {
    use naga::ResourceBinding;
    use naga::back::msl::{BindSamplerTarget, BindTarget};

    let mut resources = BTreeMap::new();

    // Group 0: Uniforms & read-only storage buffers (mapped 1:1 to Metal buffer slots 0..=10).
    // Vertex buffer for `path_coverage_vertex` is bound at buffer(11),
    // and Naga's `sizes_buffer` is bound at buffer(30).
    for slot in 0u8..=10u8 {
        resources.insert(
            ResourceBinding {
                group: 0,
                binding: u32::from(slot),
            },
            BindTarget {
                buffer: Some(slot),
                ..BindTarget::default()
            },
        );
    }

    // Group 1: Sampled textures and linear sampler.
    resources.insert(
        ResourceBinding {
            group: 1,
            binding: 0,
        },
        BindTarget {
            texture: Some(0),
            ..BindTarget::default()
        },
    );
    resources.insert(
        ResourceBinding {
            group: 1,
            binding: 1,
        },
        BindTarget {
            sampler: Some(BindSamplerTarget::Resource(0)),
            ..BindTarget::default()
        },
    );
    resources.insert(
        ResourceBinding {
            group: 1,
            binding: 3,
        },
        BindTarget {
            texture: Some(1),
            ..BindTarget::default()
        },
    );
    resources.insert(
        ResourceBinding {
            group: 1,
            binding: 4,
        },
        BindTarget {
            texture: Some(2),
            ..BindTarget::default()
        },
    );

    // Group 2: Backdrop blur texture.
    resources.insert(
        ResourceBinding {
            group: 2,
            binding: 0,
        },
        BindTarget {
            texture: Some(3),
            ..BindTarget::default()
        },
    );

    resources
}

fn try_precompile_metallib(
    msl_path: &Path,
    output_directory: &Path,
    sdk: &str,
    metal_std: &str,
) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let air_path = output_directory.join("cuju.air");
    let library_path = output_directory.join("cuju.metallib");

    let air_succeeded = Command::new("xcrun")
        .args(["-sdk", sdk, "metal", metal_std, "-c"])
        .arg(msl_path)
        .arg("-o")
        .arg(&air_path)
        .status()
        .is_ok_and(|status| status.success());
    if !air_succeeded {
        return false;
    }

    let linked = Command::new("xcrun")
        .args(["-sdk", sdk, "metallib"])
        .arg(&air_path)
        .arg("-o")
        .arg(&library_path)
        .status()
        .is_ok_and(|status| status.success());
    linked && library_path.exists()
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(cuju_has_metallib)");

    let manifest_directory =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));
    let wgsl_directory = manifest_directory.join("../../shaders/wgsl");
    let cuju_wgsl = wgsl_directory.join("cuju.wgsl");
    let storage_wgsl = wgsl_directory.join("storage.wgsl");

    println!("cargo:rerun-if-changed={}", cuju_wgsl.display());
    println!("cargo:rerun-if-changed={}", storage_wgsl.display());

    let core_source = fs::read_to_string(&cuju_wgsl)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", cuju_wgsl.display()));
    let storage_source = fs::read_to_string(&storage_wgsl)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", storage_wgsl.display()));

    let mut combined = String::with_capacity(core_source.len() + storage_source.len() + 2);
    combined.push_str(&core_source);
    combined.push('\n');
    combined.push_str(&storage_source);

    let module = naga::front::wgsl::parse_str(&combined).unwrap_or_else(|error| {
        panic!(
            "WGSL parse failed in {} + {}:\n{}",
            cuju_wgsl.display(),
            storage_wgsl.display(),
            error.emit_to_string(&combined)
        )
    });

    verify_all_layouts(&module);

    assert_eq!(
        module.entry_points.len(),
        EXPECTED_ENTRY_POINT_COUNT,
        "WGSL entry point count mismatch: got {}, expected {EXPECTED_ENTRY_POINT_COUNT}; update `shaders::ENTRY_POINTS` and `EXPECTED_ENTRY_POINT_COUNT` together",
        module.entry_points.len()
    );

    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::back::msl::supported_capabilities(),
    );
    let module_information = validator.validate(&module).unwrap_or_else(|error| {
        panic!(
            "WGSL validation failed in {} + {}:\n{}",
            cuju_wgsl.display(),
            storage_wgsl.display(),
            error.emit_to_string(&combined)
        )
    });

    let binding_map = build_binding_map();
    let mut per_entry_point_map = naga::back::msl::EntryPointResourceMap::new();
    for entry_point in &module.entry_points {
        per_entry_point_map.insert(
            entry_point.name.clone(),
            naga::back::msl::EntryPointResources {
                resources: binding_map.clone(),
                immediates_buffer: None,
                sizes_buffer: Some(METAL_SIZES_BUFFER_SLOT),
            },
        );
    }

    let options = naga::back::msl::Options {
        lang_version: (2, 3),
        per_entry_point_map,
        fake_missing_bindings: false,
        zero_initialize_workgroup_memory: true,
        force_loop_bounding: true,
        ..naga::back::msl::Options::default()
    };
    let pipeline_options = naga::back::msl::PipelineOptions {
        entry_point: None,
        allow_and_force_point_size: false,
        vertex_pulling_transform: false,
        vertex_buffer_mappings: Vec::new(),
        binding_array_length_map: Default::default(),
    };

    let (msl_source, translation_information) =
        naga::back::msl::write_string(&module, &module_information, &options, &pipeline_options)
            .unwrap_or_else(|error| panic!("MSL codegen failed: {error}"));

    assert_eq!(
        translation_information.entry_point_names.len(),
        module.entry_points.len(),
        "MSL entry point translation count mismatch"
    );
    for (entry_point, result) in module
        .entry_points
        .iter()
        .zip(translation_information.entry_point_names.iter())
    {
        if let Err(error) = result {
            panic!(
                "MSL entry point `{}` failed binding resolution: {error}",
                entry_point.name
            );
        }
    }

    let output_directory = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let msl_output = output_directory.join("cuju.metal");
    fs::write(&msl_output, &msl_source)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", msl_output.display()));

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" {
        if try_precompile_metallib(&msl_output, &output_directory, "macosx", "-std=macos-metal2.3")
        {
            println!("cargo:rustc-cfg=cuju_has_metallib");
        }
        for framework in [
            "Metal",
            "QuartzCore",
            "Foundation",
            "CoreGraphics",
            "IOSurface",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=objc");
    } else if target_os == "ios" {
        let target_abi = env::var("CARGO_CFG_TARGET_ABI").unwrap_or_default();
        let sdk = if target_abi == "sim" {
            "iphonesimulator"
        } else {
            "iphoneos"
        };
        if try_precompile_metallib(&msl_output, &output_directory, sdk, "-std=ios-metal2.3") {
            println!("cargo:rustc-cfg=cuju_has_metallib");
        }
        for framework in [
            "Metal",
            "QuartzCore",
            "Foundation",
            "CoreGraphics",
            "IOSurface",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=objc");
    }
}
