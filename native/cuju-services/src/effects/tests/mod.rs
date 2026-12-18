//! Effect executor tests, grouped by effect family.

mod files;
mod http;
mod mock;
mod native;
#[cfg(target_os = "linux")]
mod notifications;
mod support;
