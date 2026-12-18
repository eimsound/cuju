//! Response side: streaming socket read loop with header parsing and chunked/body decoding
//! delegated to Clever.

use std::io::Read;
use std::net::TcpStream;

use crate::clever_ffi;

struct ParsedResponseHeaders {
    header_end: usize,
    status_code: u32,
    is_chunked: bool,
    content_length: Option<usize>,
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_le_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

fn read_len_prefixed_str(bytes: &[u8], offset: usize) -> String {
    let Some(length) = read_le_u32(bytes, offset).map(|value| value as usize) else {
        return String::from("malformed Clever HTTP response");
    };
    let Some(start) = offset.checked_add(4) else {
        return String::from("malformed Clever HTTP response");
    };
    let end = start.saturating_add(length).min(bytes.len());
    match bytes.get(start..end) {
        Some(slice) => String::from_utf8_lossy(slice).into_owned(),
        None => String::from("malformed Clever HTTP response"),
    }
}

fn decode_response_error(response: &[u8]) -> (u32, String) {
    let code = read_le_u32(response, 1).unwrap_or(502);
    let payload = read_len_prefixed_str(response, 5);
    match response.first().copied() {
        Some(2) => (code, payload),
        Some(3) => (code, format!("invalid HTTP status line: {payload:?}")),
        Some(4) => (code, format!("invalid hex chunk size: {payload:?}")),
        _ => (502, String::from("malformed Clever HTTP response")),
    }
}

fn parse_response_headers_if_ready(
    raw: &[u8],
    maximum_body_bytes: usize,
) -> Result<Option<ParsedResponseHeaders>, (u32, String)> {
    let response = clever_ffi::http_parse_response_headers(raw, maximum_body_bytes as u64)
        .map_err(|code| {
            (
                502,
                format!("Clever HTTP header parser trapped (code {code})"),
            )
        })?;

    match response.first().copied() {
        Some(0) => Ok(None),
        Some(1) => {
            let header_end = read_le_u64(&response, 1)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| (502, String::from("malformed Clever HTTP header response")))?;
            let status_code = read_le_u32(&response, 9)
                .ok_or_else(|| (502, String::from("malformed Clever HTTP header response")))?;
            let is_chunked = response.get(13).copied().unwrap_or(0) != 0;
            let has_content_length = response.get(14).copied().unwrap_or(0) != 0;
            let content_length = if has_content_length {
                let parsed_content_length = read_le_u64(&response, 15)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        (
                            502,
                            String::from("HTTP Content-Length exceeds max_body_bytes"),
                        )
                    })?;
                Some(parsed_content_length)
            } else {
                None
            };
            Ok(Some(ParsedResponseHeaders {
                header_end,
                status_code,
                is_chunked,
                content_length,
            }))
        }
        Some(2 | 3) => Err(decode_response_error(&response)),
        _ => Err((502, String::from("malformed Clever HTTP header response"))),
    }
}

fn chunked_body_is_complete(body_raw: &[u8]) -> Result<bool, (u32, String)> {
    let response = clever_ffi::http_chunked_is_complete(body_raw).map_err(|code| {
        (
            502,
            format!("Clever HTTP chunked validator trapped (code {code})"),
        )
    })?;

    match response.first().copied() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        Some(2 | 4) => Err(decode_response_error(&response)),
        _ => Err((502, String::from("malformed Clever HTTP chunked response"))),
    }
}

const HTTP_CHUNK_PAGE_MAX_SPANS: u64 = 16_384;

fn decode_chunked_body_paged(
    raw: &[u8],
    body_start: usize,
    maximum_body_bytes: usize,
) -> Result<Vec<u8>, (u32, String)> {
    let mut body = Vec::new();
    let mut position = body_start;
    let mut total_so_far = 0usize;

    loop {
        let response = clever_ffi::http_decode_chunked_page(
            raw,
            position as u64,
            total_so_far as u64,
            maximum_body_bytes as u64,
            HTTP_CHUNK_PAGE_MAX_SPANS,
        )
        .map_err(|code| {
            (
                502,
                format!("Clever HTTP chunked page decoder trapped (code {code})"),
            )
        })?;

        match response.first().copied() {
            Some(0) => {
                let done = response
                    .get(1)
                    .copied()
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP chunked page")))?;
                if done != 0 && done != 1 {
                    return Err((502, String::from("malformed Clever HTTP chunked page")));
                }
                let next_position = read_le_u64(&response, 2)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP chunked page")))?;
                let new_total = read_le_u64(&response, 10)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP chunked page")))?;
                let span_count = read_le_u64(&response, 18)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP chunked page")))?;

                let expected_length = span_count
                    .checked_mul(16)
                    .and_then(|bytes| 26usize.checked_add(bytes))
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP chunked page")))?;
                if response.len() != expected_length {
                    return Err((502, String::from("truncated Clever HTTP chunked page")));
                }
                if next_position > raw.len() {
                    return Err((502, String::from("HTTP chunked page cursor out of bounds")));
                }
                if new_total > maximum_body_bytes {
                    return Err((502, String::from("chunked body exceeds max_body_bytes")));
                }
                if new_total < total_so_far {
                    return Err((502, String::from("HTTP chunked page total regressed")));
                }
                if done == 0 && next_position <= position {
                    return Err((502, String::from("HTTP chunked page decoder failed to advance")));
                }

                let mut cursor = 26usize;
                for _ in 0..span_count {
                    let offset = read_le_u64(&response, cursor)
                        .and_then(|value| usize::try_from(value).ok())
                        .ok_or_else(|| (502, String::from("malformed Clever HTTP span offset")))?;
                    let length = read_le_u64(&response, cursor + 8)
                        .and_then(|value| usize::try_from(value).ok())
                        .ok_or_else(|| (502, String::from("malformed Clever HTTP span length")))?;
                    cursor += 16;

                    let end = offset
                        .checked_add(length)
                        .ok_or_else(|| (502, String::from("HTTP response body span overflow")))?;
                    let slice = raw
                        .get(offset..end)
                        .ok_or_else(|| {
                            (502, String::from("HTTP response body span out of bounds"))
                        })?;
                    let next_length = body
                        .len()
                        .checked_add(slice.len())
                        .ok_or_else(|| (502, String::from("HTTP response body size overflow")))?;
                    if next_length > new_total {
                        return Err((502, String::from("HTTP response body span length mismatch")));
                    }
                    body.extend_from_slice(slice);
                }

                if body.len() != new_total {
                    return Err((502, String::from("HTTP response body span length mismatch")));
                }

                if done == 1 {
                    break;
                }
                position = next_position;
                total_so_far = new_total;
            }
            Some(2..=4) => return Err(decode_response_error(&response)),
            _ => return Err((502, String::from("malformed Clever HTTP chunked page"))),
        }
    }

    Ok(body)
}

pub(crate) fn decode_http_response(
    raw: &[u8],
    maximum_body_bytes: usize,
) -> Result<(u32, Vec<u8>), (u32, String)> {
    let response =
        clever_ffi::http_decode_response(raw, maximum_body_bytes as u64).map_err(|code| {
            (
                502,
                format!("Clever HTTP response decoder trapped (code {code})"),
            )
        })?;

    match response.first().copied() {
        Some(0) => {
            let status_code = read_le_u32(&response, 1)
                .ok_or_else(|| (502, String::from("malformed Clever HTTP decode response")))?;
            let total_body_length = read_le_u64(&response, 5)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| (502, String::from("malformed Clever HTTP decode response")))?;
            if total_body_length > maximum_body_bytes {
                return Err((502, String::from("HTTP response body exceeds max_body_bytes")));
            }
            let span_count = read_le_u64(&response, 13)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| (502, String::from("malformed Clever HTTP decode response")))?;
            let expected_length = span_count
                .checked_mul(16)
                .and_then(|bytes| 21usize.checked_add(bytes))
                .ok_or_else(|| (502, String::from("malformed Clever HTTP decode response")))?;
            if response.len() != expected_length {
                return Err((502, String::from("truncated Clever HTTP decode response")));
            }

            let mut body = Vec::with_capacity(total_body_length);
            let mut position = 21usize;
            for _ in 0..span_count {
                let offset = read_le_u64(&response, position)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP span offset")))?;
                let length = read_le_u64(&response, position + 8)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| (502, String::from("malformed Clever HTTP span length")))?;
                position += 16;

                let end = offset
                    .checked_add(length)
                    .ok_or_else(|| (502, String::from("HTTP response body span overflow")))?;
                let slice = raw
                    .get(offset..end)
                    .ok_or_else(|| (502, String::from("HTTP response body span out of bounds")))?;
                let next_total = body
                    .len()
                    .checked_add(slice.len())
                    .ok_or_else(|| (502, String::from("HTTP response body size overflow")))?;
                if next_total > total_body_length {
                    return Err((502, String::from("HTTP response body span length mismatch")));
                }
                body.extend_from_slice(slice);
            }
            if body.len() != total_body_length {
                return Err((502, String::from("HTTP response body span length mismatch")));
            }
            Ok((status_code, body))
        }
        Some(5) => {
            if response.len() != 13 {
                return Err((502, String::from("malformed Clever HTTP decode response")));
            }
            let status_code = read_le_u32(&response, 1)
                .ok_or_else(|| (502, String::from("malformed Clever HTTP decode response")))?;
            let body_start = read_le_u64(&response, 5)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| (502, String::from("malformed Clever HTTP decode response")))?;
            if body_start > raw.len() {
                return Err((502, String::from("malformed HTTP response header offset")));
            }
            let body = decode_chunked_body_paged(raw, body_start, maximum_body_bytes)?;
            Ok((status_code, body))
        }
        Some(2..=4) => Err(decode_response_error(&response)),
        _ => Err((502, String::from("malformed Clever HTTP decode response"))),
    }
}

pub(super) fn read_http_response(
    stream: &mut TcpStream,
    maximum_body_bytes: usize,
) -> Result<(u32, Vec<u8>), (u32, String)> {
    read_http_response_from(stream, maximum_body_bytes)
}

pub(crate) fn read_http_response_from<R: Read>(
    stream: &mut R,
    maximum_body_bytes: usize,
) -> Result<(u32, Vec<u8>), (u32, String)> {
    const MAX_HEADER_BYTES: usize = 64 * 1024;
    let maximum_total = MAX_HEADER_BYTES.saturating_add(maximum_body_bytes);

    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut parsed_headers: Option<ParsedResponseHeaders> = None;

    loop {
        let bytes_read = match stream.read(&mut chunk) {
            Ok(bytes_read) => bytes_read,
            Err(ref error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err((502, format!("HTTP read failed: {error}"))),
        };
        if bytes_read == 0 {
            break;
        }
        if raw.len().saturating_add(bytes_read) > maximum_total {
            return Err((502, String::from("HTTP response exceeded maximum size limit")));
        }
        raw.extend_from_slice(&chunk[..bytes_read]);
        if parsed_headers.is_none() {
            parsed_headers = parse_response_headers_if_ready(&raw, maximum_body_bytes)?;
        }
        if parsed_headers.is_none() && raw.len() > MAX_HEADER_BYTES {
            return Err((502, String::from("HTTP response headers exceeded limit")));
        }

        // Stop reading immediately once a complete framed response arrives so keep-alive
        // servers never cause us to stall until socket read timeout.
        if let Some(headers) = parsed_headers.as_ref() {
            let body_start = headers
                .header_end
                .checked_add(4)
                .ok_or_else(|| (502, String::from("malformed HTTP response header offset")))?;
            let body_raw = raw
                .get(body_start..)
                .ok_or_else(|| (502, String::from("malformed HTTP response header offset")))?;
            if headers.is_chunked {
                if chunked_body_is_complete(body_raw)? {
                    break;
                }
            } else if let Some(length) = headers.content_length {
                if body_raw.len() >= length {
                    break;
                }
            } else if matches!(headers.status_code, 204 | 304) {
                break;
            }
        }
    }

    decode_http_response(&raw, maximum_body_bytes)
}
