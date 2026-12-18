//! Asynchronous native (`std::thread`-backed, zero `tokio`) and deterministic headless mock
//! [`EffectExecutor`] implementations, plus safe `openUrl` and pluggable HTTP/1.1 transport.
//!
//! [`EffectExecutor`]: cuju_platform::EffectExecutor

mod event_sink;
mod file_sandbox;
mod http;
mod mock;
mod native;
mod notifications;
mod open_url;
mod workers;

#[cfg(test)]
mod tests;

pub use http::{DEFAULT_HTTP_MAX_BODY_BYTES, DEFAULT_HTTP_TIMEOUT, HttpTransport, StdHttpTransport};
pub use mock::MockEffectExecutor;
pub use native::{NativeEffectExecutor, NativeEffectExecutorConfig};
pub use notifications::NotificationSender;
#[cfg(target_os = "linux")]
pub use open_url::XdgOpenUrlLauncher;
pub use open_url::{
    PlatformUrlLauncher, UrlLaunchStrategy, UrlLauncher, plan_url_launch, validate_open_url,
};
