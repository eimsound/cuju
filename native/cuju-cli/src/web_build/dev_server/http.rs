//! Zero-dependency HTTP/1.1 connection loop, bounded header reading, and responses.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{fs, thread};

use super::static_files::{HttpPathError, mime_type_for_path, resolve_static_request_path};

/// Maximum HTTP request header block size accepted by the dev server (16 KiB).
pub(crate) const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;

/// Maximum HTTP request line length accepted by the dev server (4 KiB).
pub(crate) const MAX_HTTP_REQUEST_LINE_BYTES: usize = 4096;

/// Maximum number of concurrent HTTP worker connections served by `cuju dev --target web`.
pub(crate) const MAX_CONCURRENT_HTTP_CONNS: usize = 64;

struct ActiveConnGuard(Arc<AtomicUsize>);

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_conn_slot(counter: &Arc<AtomicUsize>, limit: usize) -> Option<ActiveConnGuard> {
    let mut current = counter.load(Ordering::Acquire);
    while current < limit {
        match counter.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Some(ActiveConnGuard(Arc::clone(counter))),
            Err(observed) => current = observed,
        }
    }
    None
}

pub(crate) fn serve_http_loop(listener: TcpListener, canonical_root: &Path, stop: &AtomicBool) {
    let root = Arc::new(canonical_root.to_path_buf());
    let active_connections = Arc::new(AtomicUsize::new(0));
    for incoming in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut stream) = incoming else {
            continue;
        };
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Some(guard) = try_acquire_conn_slot(&active_connections, MAX_CONCURRENT_HTTP_CONNS)
        else {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            write_plain_status(&mut stream, 503, "Service Unavailable", false);
            continue;
        };
        let root_clone = Arc::clone(&root);
        let _ = thread::Builder::new()
            .name(String::from("cuju-web-http"))
            .spawn(move || {
                let _guard = guard;
                handle_http_connection(&mut stream, &root_clone);
            });
    }
}

enum HttpHeaderRead {
    Empty,
    Complete(Vec<u8>),
    UriTooLong,
    HeaderTooLarge,
    Malformed,
    Timeout,
}

fn find_http_header_end(buffer: &[u8]) -> Option<usize> {
    crate::clever_ffi::find_http_header_end(buffer)
}

fn request_line_exceeds_limit(buffer: &[u8]) -> bool {
    crate::clever_ffi::request_line_exceeds_limit(buffer, MAX_HTTP_REQUEST_LINE_BYTES)
}

fn read_http_header_block(stream: &mut TcpStream) -> HttpHeaderRead {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];

    loop {
        if let Some(end) = find_http_header_end(&buffer) {
            if request_line_exceeds_limit(&buffer[..end]) {
                return HttpHeaderRead::UriTooLong;
            }
            if end > MAX_HTTP_HEADER_BYTES {
                return HttpHeaderRead::HeaderTooLarge;
            }
            buffer.truncate(end);
            return HttpHeaderRead::Complete(buffer);
        }
        if request_line_exceeds_limit(&buffer) {
            return HttpHeaderRead::UriTooLong;
        }
        if buffer.len() > MAX_HTTP_HEADER_BYTES {
            return HttpHeaderRead::HeaderTooLarge;
        }

        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return if buffer.is_empty() {
                HttpHeaderRead::Empty
            } else {
                HttpHeaderRead::Timeout
            };
        };
        if remaining.is_zero() {
            return if buffer.is_empty() {
                HttpHeaderRead::Empty
            } else {
                HttpHeaderRead::Timeout
            };
        }
        let _ = stream.set_read_timeout(Some(remaining));

        let max_to_read = (MAX_HTTP_HEADER_BYTES + 1)
            .saturating_sub(buffer.len())
            .min(chunk.len());
        match stream.read(&mut chunk[..max_to_read]) {
            Ok(0) => {
                return if buffer.is_empty() {
                    HttpHeaderRead::Empty
                } else {
                    HttpHeaderRead::Malformed
                };
            }
            Ok(bytes_read) => buffer.extend_from_slice(&chunk[..bytes_read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return if buffer.is_empty() {
                    HttpHeaderRead::Empty
                } else {
                    HttpHeaderRead::Timeout
                };
            }
            Err(_) => return HttpHeaderRead::Empty,
        }
    }
}

/// Handles a single HTTP/1.1 GET/HEAD static file request with strict sandbox & SPA fallback.
pub(crate) fn handle_http_connection(stream: &mut TcpStream, canonical_root: &Path) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let Some(header_bytes) = accept_header_block(stream) else {
        return;
    };
    let Some((method, raw_target)) = parse_request_line(&header_bytes) else {
        write_plain_status(stream, 400, "Bad Request", false);
        return;
    };

    let head_only = match method {
        "GET" => false,
        "HEAD" => true,
        _ => {
            write_plain_status(stream, 405, "Method Not Allowed", false);
            return;
        }
    };

    serve_static_file(stream, canonical_root, raw_target, head_only);
}

/// The request's header block; `None` after answering (or silently dropping) a bad one.
fn accept_header_block(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let (status, reason) = match read_http_header_block(stream) {
        HttpHeaderRead::Empty => return None,
        HttpHeaderRead::Complete(bytes) => return Some(bytes),
        HttpHeaderRead::UriTooLong => (414, "URI Too Long"),
        HttpHeaderRead::HeaderTooLarge => (431, "Request Header Fields Too Large"),
        HttpHeaderRead::Timeout => (408, "Request Timeout"),
        HttpHeaderRead::Malformed => (400, "Bad Request"),
    };
    write_plain_status(stream, status, reason, false);
    None
}

/// `(method, target)` of a well-formed `METHOD TARGET HTTP/1.x` first line.
fn parse_request_line(header_bytes: &[u8]) -> Option<(&str, &str)> {
    crate::clever_ffi::parse_http_request_line(header_bytes)
}

fn serve_static_file(
    stream: &mut TcpStream,
    canonical_root: &Path,
    raw_target: &str,
    head_only: bool,
) {
    match resolve_static_request_path(canonical_root, raw_target) {
        Ok(file_path) => match fs::read(&file_path) {
            Ok(bytes) => {
                let mime = mime_type_for_path(&file_path);
                let _ = write_http_response(stream, 200, "OK", mime, &bytes, head_only);
            }
            Err(_) => write_plain_status(stream, 404, "Not Found", head_only),
        },
        Err(HttpPathError::Forbidden) => write_plain_status(stream, 403, "Forbidden", head_only),
        Err(HttpPathError::BadRequest) => {
            write_plain_status(stream, 400, "Bad Request", head_only);
        }
        Err(HttpPathError::NotFound) => write_plain_status(stream, 404, "Not Found", head_only),
    }
}

/// A `text/plain` response whose body is the reason phrase; write errors are ignored.
fn write_plain_status(stream: &mut TcpStream, status: u16, reason: &str, head_only: bool) {
    let _ = write_http_response(
        stream,
        status,
        reason,
        "text/plain; charset=utf-8",
        reason.as_bytes(),
        head_only,
    );
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let header =
        crate::clever_ffi::format_http_response_header(status, reason, content_type, body.len());
    stream.write_all(&header)?;
    if !head_only {
        stream.write_all(body)?;
    }
    stream.flush()
}
