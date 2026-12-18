//! Cross-module service tests, grouped by service.

mod accessibility;
mod imaging;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod portal_startup;
mod support;
#[cfg(target_os = "linux")]
mod text;
