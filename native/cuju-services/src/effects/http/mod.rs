//! Pluggable HTTP/1.1 transport and the `std::net` implementation.

pub(super) mod request;
pub(super) mod response;

use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::effects::http::request::{
    build_http_request, format_host_port, parse_http_url, validate_http_headers,
};
use crate::effects::http::response::read_http_response;

/// Default maximum HTTP response body size accepted by [`StdHttpTransport`] (16 MiB).
pub const DEFAULT_HTTP_MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Default connect/read/write timeout for [`StdHttpTransport`].
pub const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Pluggable synchronous HTTP transport executed on [`NativeEffectExecutor`] worker threads.
///
/// [`NativeEffectExecutor`]: crate::NativeEffectExecutor
pub trait HttpTransport: Send + Sync {
    /// Executes an HTTP request, returning `Ok((status_code, response_body))` or
    /// `Err((error_code, message))`.
    fn execute(
        &self,
        method: &str,
        url: &str,
        headers: &str,
        body: &[u8],
    ) -> Result<(u32, Vec<u8>), (u32, String)>;
}

/// Lightweight pure-`std` HTTP/1.1 transport over `TcpStream` (zero async runtime / TLS crates).
///
/// Supports `http://host[:port][/path[?query]]` with `Content-Length`, `Transfer-Encoding: chunked`,
/// and connection-close bodies. Returns `501` for `https://` unless a custom TLS-capable
/// [`HttpTransport`] is injected.
#[derive(Clone, Debug)]
pub struct StdHttpTransport {
    pub timeout: Duration,
    pub maximum_body_bytes: usize,
}

impl Default for StdHttpTransport {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_HTTP_TIMEOUT,
            maximum_body_bytes: DEFAULT_HTTP_MAX_BODY_BYTES,
        }
    }
}

impl HttpTransport for StdHttpTransport {
    fn execute(
        &self,
        method: &str,
        url: &str,
        headers: &str,
        body: &[u8],
    ) -> Result<(u32, Vec<u8>), (u32, String)> {
        let method = method.trim().to_ascii_uppercase();
        if method.is_empty()
            || !method
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte == b'-')
        {
            return Err((400, format!("invalid HTTP method: {method:?}")));
        }

        let parsed = parse_http_url(url)?;
        let validated_headers = validate_http_headers(headers)?;
        let address_string = format_host_port(parsed.host, parsed.port);
        let socket_address = address_string
            .to_socket_addrs()
            .map_err(|error| (502, format!("DNS resolution failed for {address_string}: {error}")))?
            .next()
            .ok_or_else(|| (502, format!("no socket address resolved for {address_string}")))?;

        let mut stream = TcpStream::connect_timeout(&socket_address, self.timeout)
            .map_err(|error| (504, format!("TCP connect to {address_string} failed: {error}")))?;
        let _ = stream.set_read_timeout(Some(self.timeout));
        let _ = stream.set_write_timeout(Some(self.timeout));

        let request = build_http_request(&method, &parsed, &validated_headers, body)?;

        stream
            .write_all(&request)
            .map_err(|error| (502, format!("HTTP write failed: {error}")))?;
        stream
            .flush()
            .map_err(|error| (502, format!("HTTP flush failed: {error}")))?;

        read_http_response(&mut stream, self.maximum_body_bytes)
    }
}
