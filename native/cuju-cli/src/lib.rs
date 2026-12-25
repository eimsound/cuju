//! Unified pure-Clever `cuju` CLI (`new` / `dev` / `test` / `build` / `doctor`), `cuju.toml`
//! manifest parser, automatic ABI shim & typed `AssetId` codegen, and zero-global-install
//! `clever-i18n` dependency auto-discovery (`ADR-005`, `ADR-008`, `ADR-012`, `ADR-013`, `ADR-014`).
//!
//! Zero external crates beyond `std` and lean workspace crates (`cuju-platform`, `cuju-abi`,
//! `cuju-testing`). Zero `winit`, zero `wgpu`, zero X11/XCB, zero runtime `naga`, zero `tokio`.

pub(crate) mod clever_ffi;

pub mod cli;
pub mod codegen;
pub mod commands;
pub mod error;
pub mod i18n_tool;
pub mod locale;
pub mod manifest;
pub mod web_build;

#[cfg(test)]
mod tests;

pub use cli::{
    BuildArgs, BuildTarget, CliCommand, DEFAULT_WEB_DEV_PORT, DevArgs, DoctorArgs, HotReloadMode,
    NewArgs, TestArgs, help_text, parse_args, subcommand_help, version_text,
};
pub use codegen::{
    ASSET_BUNDLE_MAGIC, ASSET_BUNDLE_VERSION, CLEVER_TOOLCHAIN_VERSION, GeneratedAbiShim,
    GeneratedEntryShim, ResolvedNativeEntry, ScannedAsset, asset_const_name, detect_cuju_repo_root,
    generate_abi_shim, generate_app_config_clever_source, generate_assets_bundle_binary,
    generate_assets_clever_source, generate_assets_manifest_json, generate_desktop_entry,
    generate_entry_shim, generate_macos_info_plist, generate_windows_manifest,
    project_has_clever_main, render_abi_shim_clvr, render_abi_shim_clvr_with_config,
    render_abi_shim_state_clvr, render_starter_clever_toml, render_starter_cuju_toml,
    render_starter_main_clvr, render_starter_main_clvr_with_app_id, resolve_native_entry,
    scan_assets,
};
pub use commands::{
    ALL_KNOWN_RUST_TARGETS, BuildSummary, CrossPlatformEnvironmentSnapshot, DevSummary,
    DoctorCheck, DoctorReport, HostOperatingSystem, NewSummary, PackageHostLinkage,
    PlatformPackageSummary, PlatformReadinessReport, TargetReadiness, TestSummary,
    build_cross_platform_checks, cmd_build, cmd_dev, cmd_doctor, cmd_new, cmd_refresh_codegen,
    cmd_test, evaluate_cross_platform_readiness, format_platform_readiness_section,
    parse_rustup_installed_targets, resolve_clever_hot_reload_bin, resolve_cuju_host_bridge_lib,
    resolve_cuju_host_lib, resolve_cuju_host_static_lib,
};
pub use error::CliError;
pub use i18n_tool::{
    I18nToolSource, ResolvedI18nTool, cache_dir_for_source_pkg, ensure_built_in_cache,
    resolve_clever_i18n_generator, resolve_clever_i18n_generator_with_env,
    run_i18n_codegen_if_enabled,
};
pub use locale::is_rtl_locale;
pub use manifest::{
    AppConfig, AppThemePreference, AssetsConfig, CleverManifest, CujuManifest, DEFAULT_APP_HEIGHT,
    DEFAULT_APP_MIN_HEIGHT, DEFAULT_APP_MIN_WIDTH, DEFAULT_APP_WIDTH, I18nConfig,
    PermissionsConfig, ResolvedAppConfig, default_app_id_for_name, sanitize_clever_package_name,
    validate_app_id, validate_clever_package_name, validate_safe_relative_path,
};
pub use web_build::{
    DEFAULT_WASM_STACK_SIZE, WEB_RUNTIME_ENTRY, WasmCDirectives, WebBuildSummary, WebDevSummary,
    build_web_bundle, compile_clever_to_wasm, discover_web_runtime_modules, find_wasm_clang,
    find_wasm_ld, find_web_runtime_dir, is_direct_abi_source, mime_type_for_path,
    probe_web_doctor_checks, run_dev_web, scan_wasm_c_directives, short_hash,
};

/// Parses CLI arguments (excluding `argv[0]`) and executes the selected command.
pub fn run_cli<I, S>(arguments: I) -> Result<(), CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    match parse_args(arguments)? {
        CliCommand::Help(text) => {
            print!("{text}");
            Ok(())
        }
        CliCommand::Version(text) => {
            println!("{text}");
            Ok(())
        }
        CliCommand::New(new_arguments) => {
            let summary = cmd_new(&new_arguments)?;
            println!(
                "Created Cuju app `{}` in {} (app_id={}, package={})",
                new_arguments.name,
                summary.project_directory.display(),
                summary.app_id,
                summary.package_name
            );
            println!("Run it with `cuju dev {:?}`", summary.project_directory);
            Ok(())
        }
        CliCommand::Dev(dev_arguments) => {
            let summary = cmd_dev(&dev_arguments)?;
            if let Some(web) = &summary.web {
                if summary.headless {
                    println!(
                        "cuju dev web headless ok: addr={}, out={}, wasm={} ({} bytes)",
                        web.address,
                        web.build.output_directory.display(),
                        web.build.wasm_file.display(),
                        web.build.wasm_bytes
                    );
                }
            } else if summary.headless {
                println!(
                    "cuju dev headless ok: frames={}, title={:?}",
                    summary.frames_rendered, summary.last_title
                );
            }
            Ok(())
        }
        CliCommand::Test(test_arguments) => {
            let summary = cmd_test(&test_arguments)?;
            println!(
                "cuju test ok: files={}, frames={}, parity={}, proved={}, title={:?}",
                summary.clever_files_checked,
                summary.frames_stepped,
                summary.parity_verified,
                summary.proved,
                summary.window_title
            );
            Ok(())
        }
        CliCommand::Build(build_arguments) => {
            let summary = cmd_build(&build_arguments)?;
            let profile = if summary.release { "release" } else { "debug" };
            if let Some(web) = &summary.web {
                println!(
                    "cuju build ok (web, {profile}): out={}, wasm={} ({} bytes), index={}, assets={}",
                    web.output_directory.display(),
                    web.wasm_file.display(),
                    web.wasm_bytes,
                    web.index_html.display(),
                    web.asset_count
                );
            } else if let Some(package) = &summary.platform_package {
                let mode = if package.staged_only {
                    "staged"
                } else {
                    "native"
                };
                println!(
                    "cuju build ok ({}, {profile}, {mode}): out={}, target_triple={}, host={}, helper={}, files={}, assets={}",
                    summary.target,
                    summary.output_directory.display(),
                    package.target_triple,
                    package.host_linkage,
                    package.helper_script.display(),
                    package.generated_files.len(),
                    summary.asset_count
                );
            } else {
                let host = match &summary.host_library {
                    Some(host_library) => format!("host_lib={}", host_library.display()),
                    None => String::from("host=single-binary"),
                };
                println!(
                    "cuju build ok ({}, {profile}): out={}, exe={}, {host}, desktop={}, assets={}",
                    summary.target,
                    summary.output_directory.display(),
                    summary.executable.display(),
                    summary.desktop_file.display(),
                    summary.asset_count
                );
            }
            Ok(())
        }
        CliCommand::Doctor(doctor_arguments) => {
            let report = cmd_doctor(&doctor_arguments);
            print!("{report}");
            Ok(())
        }
        CliCommand::RefreshCodegen { project_directory } => {
            let _ = cmd_refresh_codegen(&project_directory)?;
            Ok(())
        }
    }
}
