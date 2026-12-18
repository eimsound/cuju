//! Crate-level unit tests.

mod dynamic_app;
#[cfg(feature = "static-app")]
mod ffi;
#[cfg(feature = "static-app")]
mod static_app;
mod support;
#[cfg(unix)]
mod toolchain_pin;
