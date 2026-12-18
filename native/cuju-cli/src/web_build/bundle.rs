//! Static Web bundle assembly (`cuju build --target web`), content hashing, and stale cleanup.

use std::fs;
use std::path::{Path, PathBuf};

use super::assets::{
    emit_hashed_web_assets, render_fonts_css, render_web_assets_manifest_json, resolve_web_favicon,
};
use super::compile::compile_clever_to_wasm;
use super::entry_detect::is_direct_abi_source;
use super::module_graph::discover_web_runtime_modules;
use super::page::{render_bootstrap_js_from_config, render_index_html_from_config};
use super::toolchain::find_web_runtime_dir;
use crate::codegen::{generate_abi_shim, scan_assets};
use crate::error::CliError;
use crate::i18n_tool::run_i18n_codegen_if_enabled;
use crate::manifest::{CleverManifest, CujuManifest};

/// Summary of a completed `cuju build --target web` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBuildSummary {
    pub project_directory: PathBuf,
    pub output_directory: PathBuf,
    pub entry_file: PathBuf,
    pub direct_abi: bool,
    pub wasm_file: PathBuf,
    pub bootstrap_file: PathBuf,
    pub index_html: PathBuf,
    pub assets_manifest: PathBuf,
    pub fonts_css: Option<PathBuf>,
    pub runtime_directory: PathBuf,
    pub asset_count: usize,
    pub wasm_bytes: usize,
    pub release: bool,
}

/// Builds a deterministic, content-hashed static Web bundle into `output_directory` (default: `<project>/dist/web`).
pub fn build_web_bundle(
    project_directory: &Path,
    release: bool,
    output_directory_override: Option<&Path>,
) -> Result<WebBuildSummary, CliError> {
    let manifest = CujuManifest::load_from_project(project_directory)?;
    let clever_manifest = CleverManifest::load_from_project(project_directory)?;

    let _ = run_i18n_codegen_if_enabled(project_directory, &manifest)?;

    // Validate [app].entry inside project root and detect Direct-ABI vs Pure-Clever `App`
    let project_canonical =
        fs::canonicalize(project_directory).unwrap_or_else(|_| project_directory.to_path_buf());
    let entry_canonical = resolve_app_entry(project_directory, &project_canonical, &manifest)?;
    let entry_source = fs::read_to_string(&entry_canonical).map_err(|error| {
        CliError::io(
            format!("failed to read {}", entry_canonical.display()),
            error,
        )
    })?;

    let direct_abi = is_direct_abi_source(&entry_source);
    let (compile_entry, scanned_assets) = if direct_abi {
        let assets = scan_assets(project_directory, &manifest.assets.directory)?;
        (entry_canonical, assets)
    } else {
        let shim = generate_abi_shim(project_directory, &manifest, &clever_manifest)?;
        (shim.entry_file, shim.scanned_assets)
    };

    let runtime_source_directory =
        find_web_runtime_dir(Some(project_directory), Some(&clever_manifest)).ok_or_else(|| {
            CliError::validation(
                "could not locate Cuju `web/src/` runtime directory (check `[deps].cuju` in clever.toml or set CUJU_WEB_RUNTIME_DIR)",
            )
        })?;

    let output_directory = prepare_out_dir(project_directory, output_directory_override)?;

    // 1. Compile Clever -> Wasm32 & emit `app.<hash>.wasm`
    let (wasm_filename, wasm_file, wasm_length) =
        emit_wasm(&compile_entry, release, &output_directory)?;

    // 2. Copy Web Native DOM runtime ES modules into `output_directory/runtime/` and compute deterministic hash
    let (runtime_directory, runtime_hash) =
        copy_runtime_modules(&runtime_source_directory, &output_directory)?;

    // 3. Emit content-hashed assets, `assets-manifest.json`, and optional `fonts.<hash>.css`
    let web_assets = emit_hashed_web_assets(&output_directory, &scanned_assets)?;
    let assets_manifest_json = render_web_assets_manifest_json(&web_assets);
    let assets_manifest = output_directory.join("assets-manifest.json");
    fs::write(&assets_manifest, &assets_manifest_json)
        .map_err(|error| CliError::io("failed to write assets-manifest.json", error))?;
    let (fonts_css_filename, fonts_css) =
        emit_fonts_css(&output_directory, render_fonts_css(&web_assets))?;

    // Optional favicon resolved from `[app].icon`
    let icon_href = resolve_web_favicon(
        project_directory,
        &project_canonical,
        &manifest,
        &output_directory,
        &web_assets,
    )?;

    let page = PageInputs {
        manifest: &manifest,
        wasm_filename: &wasm_filename,
        runtime_hash: &runtime_hash,
        fonts_css_filename: fonts_css_filename.as_deref(),
        icon_href: icon_href.as_ref(),
        release,
    };
    let (bootstrap_file, index_html) = emit_page(&output_directory, &page)?;

    Ok(WebBuildSummary {
        project_directory: project_canonical,
        output_directory,
        entry_file: compile_entry,
        direct_abi,
        wasm_file,
        bootstrap_file,
        index_html,
        assets_manifest,
        fonts_css,
        runtime_directory,
        asset_count: web_assets.len(),
        wasm_bytes: wasm_length,
        release,
    })
}

/// Canonical `[app].entry`, rejected when missing or escaping the project root.
fn resolve_app_entry(
    project_directory: &Path,
    project_canonical: &Path,
    manifest: &CujuManifest,
) -> Result<PathBuf, CliError> {
    let raw_entry = project_directory.join(&manifest.app.entry);
    if !raw_entry.is_file() {
        return Err(CliError::validation(format!(
            "[app].entry `{}` does not exist at `{}`",
            manifest.app.entry,
            raw_entry.display()
        )));
    }
    let entry_canonical = fs::canonicalize(&raw_entry).map_err(|error| {
        CliError::io(
            format!("failed to resolve [app].entry {}", raw_entry.display()),
            error,
        )
    })?;
    if !entry_canonical.starts_with(project_canonical) {
        return Err(CliError::validation(format!(
            "[app].entry `{}` escapes project root `{}`",
            manifest.app.entry,
            project_canonical.display()
        )));
    }
    Ok(entry_canonical)
}

/// Creates the output directory and removes hashed files left by earlier builds.
fn prepare_out_dir(
    project_directory: &Path,
    output_directory_override: Option<&Path>,
) -> Result<PathBuf, CliError> {
    let output_directory = match output_directory_override {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => project_directory.join(path),
        None => project_directory.join("dist").join("web"),
    };
    fs::create_dir_all(&output_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to create web build output directory {}",
                output_directory.display()
            ),
            error,
        )
    })?;
    clean_stale_hashed_files(&output_directory);
    Ok(output_directory)
}

/// Returns the `app.<hash>.wasm` file name, its path, and its size in bytes.
fn emit_wasm(
    compile_entry: &Path,
    release: bool,
    output_directory: &Path,
) -> Result<(String, PathBuf, usize), CliError> {
    let wasm_bytes = compile_clever_to_wasm(compile_entry, release)?;
    let wasm_hash = short_hash(&wasm_bytes);
    let wasm_filename = format!("app.{wasm_hash}.wasm");
    let wasm_file = output_directory.join(&wasm_filename);
    fs::write(&wasm_file, &wasm_bytes)
        .map_err(|error| CliError::io(format!("failed to write {}", wasm_file.display()), error))?;
    Ok((wasm_filename, wasm_file, wasm_bytes.len()))
}

/// Returns `output_directory/runtime` and a hash over every module's name and contents.
fn copy_runtime_modules(
    runtime_source_directory: &Path,
    output_directory: &Path,
) -> Result<(PathBuf, String), CliError> {
    let runtime_directory = output_directory.join("runtime");
    fs::create_dir_all(&runtime_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to create runtime directory {}",
                runtime_directory.display()
            ),
            error,
        )
    })?;
    let modules = discover_web_runtime_modules(runtime_source_directory)?;
    let mut runtime_digest_buffer = Vec::new();
    for module_name in &modules {
        let source = runtime_source_directory.join(module_name);
        let bytes = fs::read(&source).map_err(|error| {
            CliError::io(
                format!("failed to read web runtime module {}", source.display()),
                error,
            )
        })?;
        runtime_digest_buffer.extend_from_slice(module_name.as_bytes());
        runtime_digest_buffer.push(0);
        runtime_digest_buffer.extend_from_slice(&bytes);
        let destination = runtime_directory.join(module_name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CliError::io(format!("failed to create {}", parent.display()), error)
            })?;
        }
        fs::write(&destination, &bytes).map_err(|error| {
            CliError::io(format!("failed to write {}", destination.display()), error)
        })?;
    }
    let runtime_hash = short_hash(&runtime_digest_buffer);
    Ok((runtime_directory, runtime_hash))
}

/// Writes `fonts.<hash>.css` when there are fonts; returns its name and path.
fn emit_fonts_css(
    output_directory: &Path,
    content: Option<String>,
) -> Result<(Option<String>, Option<PathBuf>), CliError> {
    let Some(css) = content else {
        return Ok((None, None));
    };
    let fonts_hash = short_hash(css.as_bytes());
    let filename = format!("fonts.{fonts_hash}.css");
    let file_path = output_directory.join(&filename);
    fs::write(&file_path, &css)
        .map_err(|error| CliError::io(format!("failed to write {}", file_path.display()), error))?;
    Ok((Some(filename), Some(file_path)))
}

/// What the bootstrap script and `index.html` are rendered from.
struct PageInputs<'a> {
    manifest: &'a CujuManifest,
    wasm_filename: &'a str,
    runtime_hash: &'a str,
    fonts_css_filename: Option<&'a str>,
    icon_href: Option<&'a (String, &'static str)>,
    release: bool,
}

/// Writes `bootstrap.<hash>.js` and `index.html`; returns their paths.
fn emit_page(
    output_directory: &Path,
    page: &PageInputs<'_>,
) -> Result<(PathBuf, PathBuf), CliError> {
    let &PageInputs {
        manifest,
        wasm_filename,
        runtime_hash,
        fonts_css_filename,
        icon_href,
        release,
    } = page;

    // 4. Emit content-hashed `bootstrap.<hash>.js` and `index.html` from unified ResolvedAppConfig
    let app_config = manifest.resolved_app_config();
    let bootstrap_source =
        render_bootstrap_js_from_config(wasm_filename, runtime_hash, &app_config, !release);
    let bootstrap_hash = short_hash(bootstrap_source.as_bytes());
    let bootstrap_filename = format!("bootstrap.{bootstrap_hash}.js");
    let bootstrap_file = output_directory.join(&bootstrap_filename);
    fs::write(&bootstrap_file, &bootstrap_source).map_err(|error| {
        CliError::io(
            format!("failed to write {}", bootstrap_file.display()),
            error,
        )
    })?;

    // 5. Emit `index.html`
    let index_source = render_index_html_from_config(
        &app_config,
        &bootstrap_filename,
        fonts_css_filename,
        icon_href,
    );
    let index_html = output_directory.join("index.html");
    fs::write(&index_html, &index_source).map_err(|error| {
        CliError::io(format!("failed to write {}", index_html.display()), error)
    })?;
    Ok((bootstrap_file, index_html))
}

fn clean_stale_hashed_files(output_directory: &Path) {
    let Ok(entries) = fs::read_dir(output_directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|file_name| file_name.to_str()) else {
            continue;
        };
        let is_managed = (name.starts_with("app.") && name.ends_with(".wasm"))
            || (name.starts_with("bootstrap.") && name.ends_with(".js"))
            || (name.starts_with("fonts.") && name.ends_with(".css"));
        if is_managed {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Computes a deterministic 8-hex-character content hash using FNV-1a 64 (delegated to CleverLang).
pub fn short_hash(bytes: &[u8]) -> String {
    crate::clever_ffi::short_hash(bytes)
}
