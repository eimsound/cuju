//! `cuju dev --target web`: build, serve, and the headless self check.

mod http;
mod static_files;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{fs, thread};

use super::bundle::{WebBuildSummary, build_web_bundle};
use crate::cli::DEFAULT_WEB_DEV_PORT;
use crate::error::CliError;

pub(crate) use http::serve_http_loop;
#[cfg(test)]
pub(crate) use http::{MAX_HTTP_HEADER_BYTES, MAX_HTTP_REQUEST_LINE_BYTES, handle_http_connection};
pub(crate) use static_files::HttpPathError;
pub use static_files::mime_type_for_path;
#[cfg(test)]
pub(crate) use static_files::resolve_static_request_path;

/// Summary of a `cuju dev --target web` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebDevSummary {
    pub build: WebBuildSummary,
    pub address: String,
    pub headless: bool,
}

/// Runs `cuju dev --target web [--port <u16>] [--headless]`.
pub fn run_dev_web(
    project_directory: &Path,
    port: u16,
    headless: bool,
) -> Result<WebDevSummary, CliError> {
    let web_dev_directory = project_directory.join(".cuju").join("web-dev");
    let build = build_web_bundle(project_directory, false, Some(&web_dev_directory))?;

    let bind_port = if headless && port == DEFAULT_WEB_DEV_PORT {
        0
    } else {
        port
    };
    let listener = TcpListener::bind(("127.0.0.1", bind_port)).map_err(|error| {
        CliError::io(
            format!("failed to bind web dev server on 127.0.0.1:{bind_port}"),
            error,
        )
    })?;
    let local_address = listener
        .local_addr()
        .map_err(|error| CliError::io("failed to query bound local address", error))?;
    let canonical_root = fs::canonicalize(&build.output_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to resolve web out dir {}",
                build.output_directory.display()
            ),
            error,
        )
    })?;

    if headless {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_background = Arc::clone(&stop);
        let root_background = canonical_root.clone();
        let handle = thread::Builder::new()
            .name(String::from("cuju-web-dev-headless"))
            .spawn(move || {
                serve_http_loop(listener, &root_background, &stop_background);
            })
            .map_err(|error| CliError::io("failed to spawn web dev server thread", error))?;

        let check_result = run_headless_web_server_self_check(local_address, &build);
        stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(local_address);
        let _ = handle.join();
        check_result?;

        Ok(WebDevSummary {
            build,
            address: format!("http://{local_address}"),
            headless: true,
        })
    } else {
        let url = format!("http://{local_address}/");
        println!(
            "cuju dev (web): serving {url} (bundle: {}, wasm: {} bytes)",
            build.output_directory.display(),
            build.wasm_bytes
        );
        let _ = std::io::stdout().flush();
        let stop = Arc::new(AtomicBool::new(false));
        serve_http_loop(listener, &canonical_root, &stop);
        Ok(WebDevSummary {
            build,
            address: url,
            headless: false,
        })
    }
}

fn run_headless_web_server_self_check(
    address: SocketAddr,
    build: &WebBuildSummary,
) -> Result<(), CliError> {
    // 1. GET / -> 200 HTML
    let (status, headers, body) = http_get_local(address, "/")?;
    if status != 200 || !headers.to_ascii_lowercase().contains("text/html") {
        return Err(CliError::validation(format!(
            "web dev self-check GET / failed: status={status}"
        )));
    }
    if !String::from_utf8_lossy(&body).contains("cuju-root") {
        return Err(CliError::validation(
            "web dev self-check GET / missing #cuju-root",
        ));
    }

    // 2. GET /<wasm> -> 200 application/wasm
    let wasm_name = build
        .wasm_file
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .unwrap_or("app.wasm");
    let (wasm_status, wasm_headers, wasm_body) = http_get_local(address, &format!("/{wasm_name}"))?;
    if wasm_status != 200
        || !wasm_headers
            .to_ascii_lowercase()
            .contains("application/wasm")
        || wasm_body.len() < 4
        || &wasm_body[0..4] != b"\0asm"
    {
        return Err(CliError::validation(format!(
            "web dev self-check GET /{wasm_name} failed: status={wasm_status}"
        )));
    }

    // 3. Extensionless SPA route -> 200 index.html fallback
    let (route_status, route_headers, _) = http_get_local(address, "/settings/profile")?;
    if route_status != 200 || !route_headers.to_ascii_lowercase().contains("text/html") {
        return Err(CliError::validation(format!(
            "web dev self-check SPA fallback failed: status={route_status}"
        )));
    }

    // 4. Path traversal attempt -> 400 or 403
    let (traversal_status, _, _) = http_get_local(address, "/../cuju.toml")?;
    if traversal_status != 400 && traversal_status != 403 {
        return Err(CliError::validation(format!(
            "web dev self-check traversal must be rejected, got status={traversal_status}"
        )));
    }

    Ok(())
}

fn http_get_local(address: SocketAddr, path: &str) -> Result<(u16, String, Vec<u8>), CliError> {
    let mut stream = TcpStream::connect(address)
        .map_err(|error| CliError::io(format!("failed to connect to {address}"), error))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|error| CliError::io("failed to write HTTP self-check request", error))?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|error| CliError::io("failed to read HTTP self-check response", error))?;
    let Some(split_position) = response.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(CliError::validation("malformed HTTP self-check response"));
    };
    let head = String::from_utf8_lossy(&response[..split_position]).into_owned();
    let body = response[split_position + 4..].to_vec();
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    Ok((status, head, body))
}
