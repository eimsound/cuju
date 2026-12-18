use std::env;
use std::fs;
use std::path::PathBuf;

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
    verify_clip_and_shape_layouts(module);
    verify_sprite_layouts(module);
    verify_composite_and_path_layouts(module);
    verify_uniform_layouts(module);
}

fn verify_clip_and_shape_layouts(module: &naga::Module) {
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
}

fn verify_sprite_layouts(module: &naga::Module) {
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
}

fn verify_composite_and_path_layouts(module: &naga::Module) {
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
}

fn verify_uniform_layouts(module: &naga::Module) {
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

fn main() {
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

    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::back::spv::supported_capabilities(),
    );
    let module_information = validator.validate(&module).unwrap_or_else(|error| {
        panic!(
            "WGSL validation failed in {} + {}:\n{}",
            cuju_wgsl.display(),
            storage_wgsl.display(),
            error.emit_to_string(&combined)
        )
    });

    let options = naga::back::spv::Options {
        lang_version: (1, 3),
        flags: naga::back::spv::WriterFlags::ADJUST_COORDINATE_SPACE,
        ..naga::back::spv::Options::default()
    };
    let words = naga::back::spv::write_vec(&module, &module_information, &options, None)
        .unwrap_or_else(|error| panic!("SPIR-V codegen failed: {error}"));

    let mut bytes = Vec::with_capacity(words.len() * std::mem::size_of::<u32>());
    for word in words {
        bytes.extend_from_slice(&word.to_le_bytes());
    }

    let output_directory = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let spirv_output = output_directory.join("cuju.spv");
    fs::write(&spirv_output, &bytes)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", spirv_output.display()));

    let repository_toolchain = manifest_directory.join("../../clever-toolchain");
    if repository_toolchain.is_file() {
        println!("cargo:rerun-if-changed={}", repository_toolchain.display());
    }

    cuju_clever_build::build(&cuju_clever_build::CleverBuildConfig {
        entry: manifest_directory.join("clever/src/lib.clvr"),
        library_name: "cuju_vulkan_clever".to_string(),
        rust_file_name: "cuju_vulkan_clever.rs".to_string(),
        symbol_prefix: Some("cuju_vulkan_clv".to_string()),
        extra_watch_directories: vec![manifest_directory.join("clever/src")],
    });
}
