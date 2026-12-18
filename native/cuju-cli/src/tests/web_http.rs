//! Web dev server: static path resolution and HTTP/1.1 hardening.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::web_build::{
    HttpPathError, MAX_HTTP_HEADER_BYTES, MAX_HTTP_REQUEST_LINE_BYTES, handle_http_connection,
    mime_type_for_path, resolve_static_request_path, serve_http_loop,
};

use super::support::{TempDirGuard, make_temp_dir};

#[test]
fn web_dev_server_path_resolution_blocks_traversal_and_supports_spa_fallback() {
    let temporary_directory = make_temp_dir("web_http_paths");
    let root = temporary_directory.0.join("dist");
    fs::create_dir_all(root.join("runtime")).unwrap();
    fs::write(root.join("index.html"), "<html>ok</html>").unwrap();
    fs::write(root.join("runtime/index.js"), "export {};").unwrap();
    let canonical_root = fs::canonicalize(&root).unwrap();

    // Root -> index.html
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/").unwrap(),
        canonical_root.join("index.html")
    );
    // Exact asset with query string -> resolves cleanly
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/runtime/index.js?v=1234abcd").unwrap(),
        canonical_root.join("runtime/index.js")
    );
    // Extensionless route -> SPA fallback to index.html
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/settings/profile?tab=1").unwrap(),
        canonical_root.join("index.html")
    );
    // Missing asset WITH extension -> 404 (not index.html)
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/missing.js"),
        Err(HttpPathError::NotFound)
    );
    // Traversal & bad inputs -> 403 / 400
    for bad in [
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/runtime/%2e%2e/%2e%2e/etc/passwd",
        "/foo\\bar",
        "/foo%00bar",
    ] {
        assert_eq!(
            resolve_static_request_path(&canonical_root, bad),
            Err(HttpPathError::Forbidden),
            "expected Forbidden for {bad:?}"
        );
    }
    assert_eq!(
        resolve_static_request_path(&canonical_root, "relative-no-slash"),
        Err(HttpPathError::BadRequest)
    );
}

/// `<tmp>/out/index.html`, a `<tmp>/secret.txt` outside the root, and (on Unix) an
/// `out/escape.txt` symlink to it. Returns the guard, `out/`, and its canonical path.
fn hardening_root() -> (TempDirGuard, PathBuf, PathBuf) {
    let temporary_directory = make_temp_dir("web_http_server_hardening");
    let root = temporary_directory.0.join("out");
    let outside = temporary_directory.0.join("secret.txt");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("index.html"), "<!doctype html><h1>ok</h1>").unwrap();
    fs::write(&outside, "TOP_SECRET").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("escape.txt")).unwrap();
    }

    let canonical_root = fs::canonicalize(&root).unwrap();
    (temporary_directory, root, canonical_root)
}

/// Sends raw bytes to a one-shot `handle_http_connection` server and returns
/// `(status, raw_response)`.
fn send_raw(canonical_root: &Path, chunks: &[&[u8]], pause_milliseconds: u64) -> (u16, Vec<u8>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let background_root = canonical_root.to_path_buf();
    let server_thread = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        handle_http_connection(&mut stream, &background_root);
    });
    let mut client = TcpStream::connect(address).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    for (index, chunk) in chunks.iter().enumerate() {
        if client.write_all(chunk).is_err() {
            break;
        }
        let _ = client.flush();
        if pause_milliseconds > 0 && index + 1 < chunks.len() {
            thread::sleep(Duration::from_millis(pause_milliseconds));
        }
    }
    let mut response = Vec::new();
    let _ = client.read_to_end(&mut response);
    server_thread.join().unwrap();
    let status = String::from_utf8_lossy(&response)
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    (status, response)
}

#[test]
fn web_http_path_resolution_rejects_encoded_traversal_symlink_escape_and_fifo() {
    let (_temporary_directory, root, canonical_root) = hardening_root();

    // Verify encoded traversal & symlink escape directly at path resolution layer
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/%2e%2e%2fsecret"),
        Err(HttpPathError::Forbidden)
    );
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/%2e%2e%5csecret"),
        Err(HttpPathError::Forbidden)
    );
    #[cfg(unix)]
    {
        assert_eq!(
            resolve_static_request_path(&canonical_root, "/escape.txt"),
            Err(HttpPathError::Forbidden)
        );
        // Non-regular file (FIFO) inside root must be rejected (NIT-3)
        let fifo_path = root.join("pipe.txt");
        if Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .is_ok_and(|status| status.success())
        {
            assert_eq!(
                resolve_static_request_path(&canonical_root, "/pipe.txt"),
                Err(HttpPathError::Forbidden)
            );
        }
    }
    #[cfg(not(unix))]
    let _ = root;
}

#[test]
fn web_http_server_handles_split_reads_oversized_and_malformed_requests() {
    let (_temporary_directory, _root, canonical_root) = hardening_root();

    // 1. Split TCP reads assemble full headers cleanly -> 200 OK
    let (split_status, split_response) = send_raw(
        &canonical_root,
        &[
            b"GET ",
            b"/ind",
            b"ex.html",
            b" HTTP/1.1\r\n",
            b"Host: x\r\n",
            b"\r\n",
        ],
        10,
    );
    assert_eq!(split_status, 200);
    assert!(String::from_utf8_lossy(&split_response).ends_with("<!doctype html><h1>ok</h1>"));

    // 2. Oversized headers (> MAX_HTTP_HEADER_BYTES without termination) -> 431
    let padding_header = format!("X-Pad: {}\r\n", "a".repeat(MAX_HTTP_HEADER_BYTES + 256));
    let (header_too_large_status, _) = send_raw(
        &canonical_root,
        &[b"GET / HTTP/1.1\r\n", padding_header.as_bytes()],
        0,
    );
    assert_eq!(header_too_large_status, 431);

    // 3. Oversized request line (> MAX_HTTP_REQUEST_LINE_BYTES) -> 414
    let long_uri = format!(
        "GET /{} HTTP/1.1\r\n\r\n",
        "a".repeat(MAX_HTTP_REQUEST_LINE_BYTES + 64)
    );
    let (uri_too_long_status, _) = send_raw(&canonical_root, &[long_uri.as_bytes()], 0);
    assert_eq!(uri_too_long_status, 414);

    // 4. Malformed request lines -> 400 Bad Request
    for bad_request in [
        b"GET /foo\r\n\r\n".as_slice(),
        b"GET /foo bar baz\r\n\r\n".as_slice(),
        b"GET / HTTP/2.0\r\n\r\n".as_slice(),
        b"GET  / HTTP/1.1\r\n\r\n".as_slice(),
    ] {
        let (bad_status, _) = send_raw(&canonical_root, &[bad_request], 0);
        assert_eq!(
            bad_status,
            400,
            "expected 400 for {:?}",
            String::from_utf8_lossy(bad_request)
        );
    }
}

#[test]
fn web_http_server_answers_head_and_forbids_escapes_over_http() {
    let (_temporary_directory, _root, canonical_root) = hardening_root();

    // 5. HEAD request -> 200 OK with Content-Length and empty body
    let (head_status, head_response) = send_raw(
        &canonical_root,
        &[b"HEAD /index.html HTTP/1.1\r\nHost: x\r\n\r\n"],
        0,
    );
    assert_eq!(head_status, 200);
    let split = head_response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let head_text = String::from_utf8_lossy(&head_response[..split]);
    assert!(head_text.contains("Content-Length: 26"));
    assert!(
        head_response[split + 4..].is_empty(),
        "HEAD response must have empty body"
    );

    // 6. Encoded traversals & symlink escape over live HTTP -> 403 Forbidden
    for path in ["/%2e%2e%2fsecret", "/%2e%2e%5csecret"] {
        let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n");
        let (status, _) = send_raw(&canonical_root, &[request.as_bytes()], 0);
        assert_eq!(status, 403, "expected 403 for {path}");
    }
    #[cfg(unix)]
    {
        let (symlink_status, _) = send_raw(
            &canonical_root,
            &[b"GET /escape.txt HTTP/1.1\r\nHost: x\r\n\r\n"],
            0,
        );
        assert_eq!(symlink_status, 403);
    }
}

#[test]
fn web_http_server_is_not_blocked_by_an_idle_connection() {
    let (_temporary_directory, _root, canonical_root) = hardening_root();

    // 7. Concurrent connections: an idle held-open preconnect socket must NOT block a second request!
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let background_stop = Arc::clone(&stop);
    let background_root = canonical_root.clone();
    let server_thread = thread::spawn(move || {
        serve_http_loop(listener, &background_root, &background_stop);
    });

    // Open idle socket and hold it open without sending any bytes
    let _idle_socket = TcpStream::connect(address).unwrap();
    thread::sleep(Duration::from_millis(30));

    // Issue real request on second socket — must complete quickly (< 1s, not stalled by 2s idle timeout)
    let started = Instant::now();
    let mut active = TcpStream::connect(address).unwrap();
    active
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    active
        .write_all(b"GET /index.html HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut active_response = Vec::new();
    active.read_to_end(&mut active_response).unwrap();
    let elapsed = started.elapsed();

    assert!(
        String::from_utf8_lossy(&active_response).starts_with("HTTP/1.1 200 OK\r\n"),
        "expected 200 OK while idle socket is held open"
    );
    assert!(
        elapsed < Duration::from_millis(1000),
        "second request took {elapsed:?} — idle socket stalled server!"
    );

    drop(_idle_socket);
    stop.store(true, Ordering::Release);
    let _ = TcpStream::connect(address);
    server_thread.join().unwrap();
}

#[test]
fn web_http_mime_types_and_encoding_edge_cases() {
    let (_temporary_directory, _root, canonical_root) = hardening_root();

    assert_eq!(
        mime_type_for_path(Path::new("index.HTML")),
        "text/html; charset=utf-8"
    );
    assert_eq!(
        mime_type_for_path(Path::new("a.mjs")),
        "text/javascript; charset=utf-8"
    );
    assert_eq!(
        mime_type_for_path(Path::new(".wasm")),
        "application/octet-stream"
    );
    assert_eq!(
        mime_type_for_path(Path::new("dir/file.JSON")),
        "application/json; charset=utf-8"
    );
    assert_eq!(mime_type_for_path(Path::new("pic.jpeg")), "image/jpeg");
    assert_eq!(mime_type_for_path(Path::new("anim.webp")), "image/webp");
    assert_eq!(mime_type_for_path(Path::new("fav.ico")), "image/x-icon");
    assert_eq!(mime_type_for_path(Path::new("f.otf")), "font/otf");
    assert_eq!(
        mime_type_for_path(Path::new("readme.txt")),
        "text/plain; charset=utf-8"
    );

    // Percent-encoded invalid UTF-8 and truncated % -> 400 BadRequest
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/%ff"),
        Err(HttpPathError::BadRequest)
    );
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/abc%2"),
        Err(HttpPathError::BadRequest)
    );
    // Percent-encoded C1 control char (U+0085 = 0xC2 0x85) -> 403 Forbidden
    assert_eq!(
        resolve_static_request_path(&canonical_root, "/foo%c2%85bar"),
        Err(HttpPathError::Forbidden)
    );
    // Request line containing invalid UTF-8 or C1 control char -> 400 Bad Request
    let (utf8_status, _) = send_raw(&canonical_root, &[b"GET /\xff HTTP/1.1\r\n\r\n"], 0);
    assert_eq!(utf8_status, 400);
    let (control_character_status, _) =
        send_raw(&canonical_root, &[b"GET /\xc2\x85 HTTP/1.1\r\n\r\n"], 0);
    assert_eq!(control_character_status, 400);
}
