use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cuju_clever_build::CleverBuildConfig;

struct ProtocolSpec {
    name: &'static str,
    xml_path: PathBuf,
}

fn run_wayland_scanner(mode: &str, xml: &Path, output: &Path) {
    let status = Command::new("wayland-scanner")
        .arg(mode)
        .arg(xml)
        .arg(output)
        .status()
        .unwrap_or_else(|error| {
            panic!(
                "failed to invoke `wayland-scanner {mode}` for {}: {error}",
                xml.display()
            )
        });
    assert!(
        status.success(),
        "`wayland-scanner {mode}` for {} exited with {status}",
        xml.display()
    );
}

fn protocol_specs(protocols_root: &Path, manifest_directory: &Path) -> Vec<ProtocolSpec> {
    // cursor-shape-v1 references `zwp_tablet_tool_v2_interface`; resolve tablet-v2 from system protocols.
    let tablet_stable = protocols_root.join("stable/tablet/tablet-v2.xml");
    let tablet_xml = if tablet_stable.exists() {
        tablet_stable
    } else {
        protocols_root.join("unstable/tablet/tablet-unstable-v2.xml")
    };

    vec![
        ProtocolSpec {
            name: "xdg-shell",
            xml_path: protocols_root.join("stable/xdg-shell/xdg-shell.xml"),
        },
        ProtocolSpec {
            name: "viewporter",
            xml_path: protocols_root.join("stable/viewporter/viewporter.xml"),
        },
        ProtocolSpec {
            name: "fractional-scale-v1",
            xml_path: protocols_root.join("staging/fractional-scale/fractional-scale-v1.xml"),
        },
        ProtocolSpec {
            name: "tablet-v2",
            xml_path: tablet_xml,
        },
        ProtocolSpec {
            name: "cursor-shape-v1",
            xml_path: protocols_root.join("staging/cursor-shape/cursor-shape-v1.xml"),
        },
        ProtocolSpec {
            name: "xdg-decoration-unstable-v1",
            xml_path: protocols_root
                .join("unstable/xdg-decoration/xdg-decoration-unstable-v1.xml"),
        },
        ProtocolSpec {
            name: "text-input-unstable-v3",
            xml_path: protocols_root.join("unstable/text-input/text-input-unstable-v3.xml"),
        },
        ProtocolSpec {
            name: "xdg-activation-v1",
            xml_path: protocols_root.join("staging/xdg-activation/xdg-activation-v1.xml"),
        },
        ProtocolSpec {
            name: "ext-background-effect-v1",
            xml_path: manifest_directory.join("protocols/ext-background-effect-v1.xml"),
        },
    ]
}

/// Runs `wayland-scanner` for every protocol and returns the C files to compile, ending with a
/// translation unit that includes every generated header.
fn generate_protocol_sources(
    protocols: &[ProtocolSpec],
    output_directory: &Path,
) -> Vec<PathBuf> {
    let mut generated_sources = Vec::with_capacity(protocols.len());
    let mut header_check_source = String::from("#include <wayland-client.h>\n");

    for specification in protocols {
        assert!(
            specification.xml_path.exists(),
            "Wayland protocol XML not found: {}",
            specification.xml_path.display()
        );
        println!("cargo:rerun-if-changed={}", specification.xml_path.display());

        let header_name = format!("{}-client-protocol.h", specification.name);
        let source_name = format!("{}-protocol.c", specification.name);
        let header_output = output_directory.join(&header_name);
        let source_output = output_directory.join(&source_name);

        run_wayland_scanner("client-header", &specification.xml_path, &header_output);
        run_wayland_scanner("private-code", &specification.xml_path, &source_output);

        header_check_source.push_str(&format!("#include \"{header_name}\"\n"));
        generated_sources.push(source_output);
    }

    let header_check_file = output_directory.join("cuju-wayland-headers-check.c");
    fs::write(&header_check_file, header_check_source)
        .expect("failed to write cuju-wayland-headers-check.c");
    generated_sources.push(header_check_file);
    generated_sources
}

fn compile_protocols(output_directory: &Path, generated_sources: &[PathBuf]) {
    // Probe include paths without emitting link flags yet so our static archive precedes `-lwayland-client`.
    let wayland_client_library = pkg_config::Config::new()
        .cargo_metadata(false)
        .probe("wayland-client")
        .expect("pkg-config could not locate `wayland-client`");

    let mut build = cc::Build::new();
    build.include(output_directory);
    for include_path in &wayland_client_library.include_paths {
        build.include(include_path);
    }
    for source in generated_sources {
        build.file(source);
    }
    build.compile("cuju_wayland_protocols");

    pkg_config::Config::new()
        .probe("wayland-client")
        .expect("pkg-config could not emit link flags for `wayland-client`");
    pkg_config::Config::new()
        .probe("wayland-cursor")
        .expect("pkg-config could not emit link flags for `wayland-cursor`");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_directory =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));
    let protocols_directory = pkg_config::get_variable("wayland-protocols", "pkgdatadir")
        .ok()
        .map(|directory| directory.trim().to_string())
        .filter(|directory| !directory.is_empty())
        .unwrap_or_else(|| "/usr/share/wayland-protocols".to_string());
    let protocols_root = PathBuf::from(&protocols_directory);

    let protocols = protocol_specs(&protocols_root, &manifest_directory);

    let output_directory = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));

    let generated_sources = generate_protocol_sources(&protocols, &output_directory);
    compile_protocols(&output_directory, &generated_sources);

    cuju_clever_build::build(&CleverBuildConfig {
        entry: manifest_directory.join("clever/src/lib.clvr"),
        library_name: "cuju_wayland_clever".to_string(),
        rust_file_name: "cuju_wayland_clever.rs".to_string(),
        symbol_prefix: Some("cuju_wayland_clv".to_string()),
        extra_watch_directories: Vec::new(),
    });
}
