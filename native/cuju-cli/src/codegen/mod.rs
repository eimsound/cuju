//! Automatic Cuju ABI shim generation, typed `AssetId` codegen, pure-Clever app scaffolding, and
//! desktop packaging metadata generators (`.desktop`, `Info.plist`, Windows `.manifest`).

mod abi_shim;
mod assets;
mod desktop;
mod entry_shim;
mod main_detect;
mod project;
mod starter;

pub use abi_shim::{
    GeneratedAbiShim, generate_abi_shim, render_abi_shim_clvr, render_abi_shim_clvr_with_config,
    render_abi_shim_state_clvr,
};
pub use assets::{
    ASSET_BUNDLE_MAGIC, ASSET_BUNDLE_VERSION, ScannedAsset, asset_const_name,
    generate_assets_bundle_binary, generate_assets_clever_source, generate_assets_manifest_json,
    scan_assets,
};
pub use desktop::{generate_desktop_entry, generate_macos_info_plist, generate_windows_manifest};
pub use entry_shim::{
    GeneratedEntryShim, ResolvedNativeEntry, generate_app_config_clever_source,
    generate_entry_shim, resolve_native_entry,
};
pub use main_detect::project_has_clever_main;
#[cfg(test)]
pub(crate) use project::derive_app_import_module;
pub(crate) use project::resolve_cuju_dep_path;
pub use project::{CLEVER_TOOLCHAIN_VERSION, detect_cuju_repo_root};
pub use starter::{
    render_starter_clever_toml, render_starter_cuju_toml, render_starter_main_clvr,
    render_starter_main_clvr_with_app_id,
};
