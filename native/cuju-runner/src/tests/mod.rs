//! Runner library tests, grouped by subsystem.
//!
//! The modules gated on `static-app` drive the statically linked Gallery (`CleverApp::new_static`
//! or a headless run without `--hot-reload`); the feature is on by default, so a plain
//! `cargo test -p cuju-runner` runs all of them. `--no-default-features` runs the rest plus
//! `static_app_unavailable`.

mod cli;
mod flag_aware_app;
mod gallery_hot_reload;
#[cfg(feature = "static-app")]
mod gallery_pages;
#[cfg(feature = "static-app")]
mod gallery_parity;
#[cfg(feature = "static-app")]
mod gallery_render;
#[cfg(feature = "static-app")]
mod headless_host;
mod hot_reload;
mod overlay;
mod platform_cmds;
#[cfg(feature = "static-app")]
mod recovery;
#[cfg(not(feature = "static-app"))]
mod static_app_unavailable;
mod support;
mod trapped_image;
#[cfg(feature = "static-app")]
mod window_geometry;
