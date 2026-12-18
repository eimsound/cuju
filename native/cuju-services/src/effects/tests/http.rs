//! HTTP header validation and transport robustness.

use std::thread;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::effects::HttpTransport;
use crate::effects::http::{StdHttpTransport, DEFAULT_HTTP_MAX_BODY_BYTES};
use crate::effects::http::request::{
    build_http_request, format_host_header, format_host_port, parse_http_url,
    validate_http_headers,
};
use crate::effects::http::response::{decode_http_response, read_http_response_from};

#[test]
fn http_header_validation_ipv6_formatting_and_case_insensitive_schemes() {
    // Valid headers pass
    let parsed_headers =
        validate_http_headers("X-Custom: abc\r\nAccept: text/plain\t\n").expect("valid");
    assert_eq!(
        parsed_headers,
        vec![
            (String::from("X-Custom"), String::from("abc")),
            (String::from("Accept"), String::from("text/plain")),
        ]
    );

    // Forbidden / invalid headers must be rejected with 400
    for invalid_header in [
        ": missing-name",
        "Bad Name: val",
        "X-Bad\tName: val",
        "Host: evil.example",
        "HOST: evil.example",
        "Connection: keep-alive",
        "Transfer-Encoding: chunked",
        "Content-Length: 999",
        "X-Null: a\0b",
        "X-Del: a\x7Fb",
        "X-Ctrl: a\x01b",
        "X-Bare-CR: a\rb",
        "NoColonLine",
    ] {
        let error = validate_http_headers(invalid_header)
            .expect_err(&format!("expected header {invalid_header:?} to be rejected"));
        assert_eq!(
            error.0, 400,
            "expected 400 for {invalid_header:?}, got {error:?}"
        );
    }

    // IPv6 literal parsing, socket addr formatting, and Host header formatting
    let ipv6_with_port = parse_http_url("http://[::1]:8080/api?x=1").expect("parse ipv6:port");
    assert_eq!(ipv6_with_port.host, "::1");
    assert_eq!(ipv6_with_port.port, 8080);
    assert_eq!(ipv6_with_port.path_and_query, "/api?x=1");
    assert_eq!(
        format_host_port(ipv6_with_port.host, ipv6_with_port.port),
        "[::1]:8080"
    );
    assert_eq!(
        format_host_header(ipv6_with_port.host, ipv6_with_port.port),
        "[::1]:8080"
    );

    let request =
        build_http_request("GET", &ipv6_with_port, &[], &[]).expect("build ipv6 GET request");
    let request_text = std::str::from_utf8(&request).expect("utf8 req");
    assert!(
        request_text.contains("Host: [::1]:8080\r\n"),
        "req={request_text:?}"
    );

    let ipv6_default_port =
        parse_http_url("HTTP://[::1]/status").expect("parse uppercase HTTP ipv6");
    assert_eq!(ipv6_default_port.host, "::1");
    assert_eq!(ipv6_default_port.port, 80);
    assert_eq!(
        format_host_port(ipv6_default_port.host, ipv6_default_port.port),
        "[::1]:80"
    );
    assert_eq!(
        format_host_header(ipv6_default_port.host, ipv6_default_port.port),
        "[::1]"
    );

    // Case-insensitive HTTPS returns 501
    let https_error = parse_http_url("HTTPS://example.com/").expect_err("https 501");
    assert_eq!(https_error.0, 501);

    // Unbracketed IPv6 and unclosed bracket rejected with 400
    assert_eq!(parse_http_url("http://::1/").unwrap_err().0, 400);
    assert_eq!(parse_http_url("http://[::1/").unwrap_err().0, 400);
}

#[test]
fn http_transport_handles_keep_alive_and_eintr_without_stalling() {
    // 1. Keep-alive Content-Length server holds socket open until client returns
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind keep-alive");
    let port = listener.local_addr().unwrap().port();
    let release_server = Arc::new((Mutex::new(false), Condvar::new()));
    let release_background = Arc::clone(&release_server);

    let server_thread = thread::spawn(move || {
        if let Ok((mut connection, _)) = listener.accept() {
            let mut buffer = [0u8; 512];
            let _ = connection.read(&mut buffer);
            let response =
                "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: keep-alive\r\n\r\nhello";
            let _ = connection.write_all(response.as_bytes());
            let _ = connection.flush();
            // Keep socket open until the test finishes checking timing!
            let (lock, condvar) = &*release_background;
            let guard = lock.lock().unwrap();
            let _ = condvar.wait_timeout_while(guard, Duration::from_secs(5), |done| !*done);
        }
    });

    let transport = StdHttpTransport {
        timeout: Duration::from_secs(5),
        maximum_body_bytes: DEFAULT_HTTP_MAX_BODY_BYTES,
    };
    let start = Instant::now();
    let (status, body) = transport
        .execute("GET", &format!("http://127.0.0.1:{port}/ka"), "", &[])
        .expect("keep-alive Content-Length");
    assert_eq!(status, 200);
    assert_eq!(body, b"hello");
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "keep-alive Content-Length stalled for {:?}",
        start.elapsed()
    );
    {
        let (lock, condvar) = &*release_server;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    let _ = server_thread.join();

    // 2. Keep-alive chunked response also finishes immediately upon `0\r\n\r\n`
    let second_listener = TcpListener::bind("127.0.0.1:0").expect("bind keep-alive chunked");
    let second_port = second_listener.local_addr().unwrap().port();
    let second_release = Arc::new((Mutex::new(false), Condvar::new()));
    let second_release_background = Arc::clone(&second_release);

    let second_server_thread = thread::spawn(move || {
        if let Ok((mut connection, _)) = second_listener.accept() {
            let mut buffer = [0u8; 512];
            let _ = connection.read(&mut buffer);
            let response = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
            let _ = connection.write_all(response.as_bytes());
            let _ = connection.flush();
            let (lock, condvar) = &*second_release_background;
            let guard = lock.lock().unwrap();
            let _ = condvar.wait_timeout_while(guard, Duration::from_secs(5), |done| !*done);
        }
    });

    let second_start = Instant::now();
    let (second_status, second_body) = transport
        .execute(
            "GET",
            &format!("http://127.0.0.1:{second_port}/chunked"),
            "",
            &[],
        )
        .expect("keep-alive chunked");
    assert_eq!(second_status, 200);
    assert_eq!(second_body, b"hello world");
    assert!(
        second_start.elapsed() < Duration::from_secs(1),
        "keep-alive chunked stalled for {:?}",
        second_start.elapsed()
    );
    {
        let (lock, condvar) = &*second_release;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }
    let _ = second_server_thread.join();

    // 3. `EINTR` (`ErrorKind::Interrupted`) is retried cleanly
    struct InterruptedOnceReader {
        interrupted: bool,
        data: &'static [u8],
        position: usize,
    }
    impl Read for InterruptedOnceReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "simulated EINTR",
                ));
            }
            let remaining = &self.data[self.position..];
            let count = remaining.len().min(buffer.len());
            buffer[..count].copy_from_slice(&remaining[..count]);
            self.position += count;
            Ok(count)
        }
    }
    let mut reader = InterruptedOnceReader {
        interrupted: false,
        data: b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\n\r\nok",
        position: 0,
    };
    let (status_code, response_body) =
        read_http_response_from(&mut reader, 1024).expect("retry EINTR");
    assert_eq!(
        (status_code, response_body.as_slice()),
        (201, b"ok".as_slice())
    );
}

#[test]
fn http_large_chunked_content_length_and_post_bodies_avoid_clever_heap_oom() {
    // 1. Chunked response at DEFAULT_HTTP_MAX_BODY_BYTES - 1 (16 MiB - 1) across 16 chunks
    let target_length = DEFAULT_HTTP_MAX_BODY_BYTES - 1;
    let chunk_size = 1024 * 1024;
    let mut chunked_wire = Vec::with_capacity(target_length + 1024);
    chunked_wire.extend_from_slice(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n",
    );
    let mut remaining = target_length;
    let mut chunk_index = 0u8;
    while remaining > 0 {
        let chunk_length = remaining.min(chunk_size);
        chunked_wire.extend_from_slice(format!("{chunk_length:x}\r\n").as_bytes());
        let start = chunked_wire.len();
        chunked_wire.resize(
            start + chunk_length,
            chunk_index.wrapping_mul(17).wrapping_add(1),
        );
        chunked_wire.extend_from_slice(b"\r\n");
        remaining -= chunk_length;
        chunk_index = chunk_index.wrapping_add(1);
    }
    chunked_wire.extend_from_slice(b"0\r\n\r\n");

    let mut chunked_cursor = Cursor::new(chunked_wire);
    let (status, body) = read_http_response_from(&mut chunked_cursor, DEFAULT_HTTP_MAX_BODY_BYTES)
        .expect("decode 16 MiB - 1 chunked response");
    assert_eq!(status, 200);
    assert_eq!(body.len(), target_length);
    assert_eq!(body[0], 1);
    assert_eq!(body[chunk_size], 18);
    assert_eq!(
        body[target_length - 1],
        15u8.wrapping_mul(17).wrapping_add(1)
    );

    // 2. Content-Length response > 33 MiB with raised max_body_bytes
    const LARGE_RESP_LEN: usize = 33 * 1024 * 1024 + 123;
    const LARGE_MAX_BODY: usize = 40 * 1024 * 1024;
    let mut content_length_wire = Vec::with_capacity(LARGE_RESP_LEN + 128);
    content_length_wire.extend_from_slice(
        format!("HTTP/1.1 200 OK\r\nContent-Length: {LARGE_RESP_LEN}\r\n\r\n").as_bytes(),
    );
    let content_length_body_start = content_length_wire.len();
    content_length_wire.resize(content_length_body_start + LARGE_RESP_LEN, 0x3Cu8);
    content_length_wire[content_length_body_start] = 0xAA;
    content_length_wire[content_length_body_start + LARGE_RESP_LEN / 2] = 0xBB;
    content_length_wire[content_length_body_start + LARGE_RESP_LEN - 1] = 0xCC;

    let mut content_length_cursor = Cursor::new(content_length_wire);
    let (content_length_status, content_length_body) =
        read_http_response_from(&mut content_length_cursor, LARGE_MAX_BODY)
            .expect("decode >33 MiB CL");
    assert_eq!(content_length_status, 200);
    assert_eq!(content_length_body.len(), LARGE_RESP_LEN);
    assert_eq!(content_length_body[0], 0xAA);
    assert_eq!(content_length_body[LARGE_RESP_LEN / 2], 0xBB);
    assert_eq!(content_length_body[LARGE_RESP_LEN - 1], 0xCC);

    // 3. Close-delimited HTTP/1.0 response > 33 MiB (no Content-Length)
    const LARGE_CLOSE_LEN: usize = 33 * 1024 * 1024 + 7;
    let mut close_wire = Vec::with_capacity(LARGE_CLOSE_LEN + 64);
    close_wire.extend_from_slice(b"HTTP/1.0 200 OK\r\n\r\n");
    let close_start = close_wire.len();
    close_wire.resize(close_start + LARGE_CLOSE_LEN, 0x24u8);
    close_wire[close_start] = 0x51;
    close_wire[close_start + LARGE_CLOSE_LEN - 1] = 0x52;

    let mut close_cursor = Cursor::new(close_wire);
    let (close_status, close_body) =
        read_http_response_from(&mut close_cursor, LARGE_MAX_BODY).expect("decode >33 MiB close");
    assert_eq!(close_status, 200);
    assert_eq!(close_body.len(), LARGE_CLOSE_LEN);
    assert_eq!(close_body[0], 0x51);
    assert_eq!(close_body[LARGE_CLOSE_LEN - 1], 0x52);

    // 4. Large POST request (> 33 MiB) builds exact Content-Length head and appends full payload
    const LARGE_POST_LEN: usize = 33 * 1024 * 1024 + 17;
    let mut post_body = vec![0x77u8; LARGE_POST_LEN];
    post_body[0] = 0x11;
    post_body[LARGE_POST_LEN / 2] = 0x22;
    post_body[LARGE_POST_LEN - 1] = 0x33;

    let parsed = parse_http_url("http://example.com:8080/upload").expect("parse url");
    let headers = vec![(
        String::from("Content-Type"),
        String::from("application/octet-stream"),
    )];
    let request = build_http_request("POST", &parsed, &headers, &post_body)
        .expect("build >33 MiB POST request");
    let expected_head = format!(
        "POST /upload HTTP/1.1\r\nHost: example.com:8080\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Length: {LARGE_POST_LEN}\r\n\r\n"
    );
    assert_eq!(request.len(), expected_head.len() + LARGE_POST_LEN);
    assert_eq!(&request[..expected_head.len()], expected_head.as_bytes());
    let request_body = &request[expected_head.len()..];
    assert_eq!(request_body[0], 0x11);
    assert_eq!(request_body[LARGE_POST_LEN / 2], 0x22);
    assert_eq!(request_body[LARGE_POST_LEN - 1], 0x33);
}

#[test]
fn http_chunked_response_with_1_2m_single_byte_chunks_decodes_in_bounded_clever_heap() {
    const CHUNK_COUNT: usize = 1_200_000;
    let header = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let mut raw = Vec::with_capacity(header.len() + CHUNK_COUNT * 6 + 5);
    raw.extend_from_slice(header);
    for i in 0..CHUNK_COUNT {
        raw.extend_from_slice(&[b'1', b'\r', b'\n', (i & 0xFF) as u8, b'\r', b'\n']);
    }
    raw.extend_from_slice(b"0\r\n\r\n");

    let (status, body) =
        decode_http_response(&raw, DEFAULT_HTTP_MAX_BODY_BYTES).expect("decode 1.2M chunks");
    assert_eq!(status, 200);
    assert_eq!(body.len(), CHUNK_COUNT);
    assert_eq!(body[0], 0);
    assert_eq!(body[16_383], (16_383 & 0xFF) as u8);
    assert_eq!(body[16_384], (16_384 & 0xFF) as u8);
    assert_eq!(body[CHUNK_COUNT / 2], ((CHUNK_COUNT / 2) & 0xFF) as u8);
    assert_eq!(body[CHUNK_COUNT - 1], ((CHUNK_COUNT - 1) & 0xFF) as u8);
}
