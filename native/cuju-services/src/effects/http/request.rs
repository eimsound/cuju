//! Request side: URL parsing, header validation, and request serialisation (delegated to Clever).

use crate::clever_ffi;

fn read_le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes(slice.try_into().ok()?))
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_len_prefixed_str(bytes: &[u8], offset: &mut usize) -> Option<String> {
    let length = read_le_u32(bytes, *offset)? as usize;
    *offset = offset.checked_add(4)?;
    let end = offset.checked_add(length)?;
    let slice = bytes.get(*offset..end)?;
    *offset = end;
    Some(String::from_utf8_lossy(slice).into_owned())
}

pub(crate) fn format_host_port(host: &str, port: u16) -> String {
    match clever_ffi::http_format_host_port(host.as_bytes(), port) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => {
            if host.contains(':') {
                format!("[{host}]:{port}")
            } else {
                format!("{host}:{port}")
            }
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn format_host_header(host: &str, port: u16) -> String {
    match clever_ffi::http_format_host_header(host.as_bytes(), port) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => {
            if host.contains(':') {
                if port == 80 {
                    format!("[{host}]")
                } else {
                    format!("[{host}]:{port}")
                }
            } else if port == 80 {
                host.to_owned()
            } else {
                format!("{host}:{port}")
            }
        }
    }
}

pub(crate) fn validate_http_headers(headers: &str) -> Result<Vec<(String, String)>, (u32, String)> {
    let response = clever_ffi::http_validate_headers(headers.as_bytes())
        .map_err(|code| (400, format!("Clever HTTP header validator trapped (code {code})")))?;

    match response.first().copied() {
        Some(0) => {
            let count = read_le_u32(&response, 1)
                .ok_or_else(|| (400, String::from("malformed Clever HTTP headers response")))?;
            let mut offset = 5usize;
            let mut output = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let name = read_len_prefixed_str(&response, &mut offset)
                    .ok_or_else(|| (400, String::from("truncated Clever HTTP header name")))?;
                let value = read_len_prefixed_str(&response, &mut offset)
                    .ok_or_else(|| (400, String::from("truncated Clever HTTP header value")))?;
                output.push((name, value));
            }
            Ok(output)
        }
        Some(1) => {
            let code = read_le_u32(&response, 1).unwrap_or(400);
            let kind = response.get(5).copied().unwrap_or(0);
            let mut offset = 6usize;
            let offending = read_len_prefixed_str(&response, &mut offset).unwrap_or_default();
            let message = match kind {
                1 => format!("malformed HTTP header line: {offending:?}"),
                2 => format!("invalid HTTP header name: {offending:?}"),
                3 => format!("forbidden HTTP header: {offending:?}"),
                4 => format!("HTTP header {offending:?} value contains forbidden control characters"),
                _ => format!("invalid HTTP header: {offending:?}"),
            };
            Err((code, message))
        }
        _ => Err((400, String::from("malformed Clever HTTP headers response"))),
    }
}

fn push_len_prefixed_u32(
    wire: &mut Vec<u8>,
    bytes: &[u8],
    field: &str,
) -> Result<(), (u32, String)> {
    let length = u32::try_from(bytes.len())
        .map_err(|_| (400, format!("HTTP request {field} exceeds u32::MAX bytes")))?;
    wire.extend_from_slice(&length.to_le_bytes());
    wire.extend_from_slice(bytes);
    Ok(())
}

pub(crate) fn build_http_request(
    method: &str,
    parsed: &ParsedHttpUrl<'_>,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<Vec<u8>, (u32, String)> {
    let header_count = u32::try_from(headers.len())
        .map_err(|_| (400, String::from("HTTP request header count exceeds u32::MAX")))?;
    let mut wire = Vec::with_capacity(64 + parsed.host.len() + parsed.path_and_query.len());
    push_len_prefixed_u32(&mut wire, method.as_bytes(), "method")?;
    push_len_prefixed_u32(&mut wire, parsed.host.as_bytes(), "host")?;
    wire.extend_from_slice(&parsed.port.to_le_bytes());
    push_len_prefixed_u32(&mut wire, parsed.path_and_query.as_bytes(), "path")?;
    wire.extend_from_slice(&header_count.to_le_bytes());
    for (name, value) in headers {
        push_len_prefixed_u32(&mut wire, name.as_bytes(), "header name")?;
        push_len_prefixed_u32(&mut wire, value.as_bytes(), "header value")?;
    }

    let response =
        clever_ffi::http_build_request_head(&wire, body.len() as u64).map_err(|code| {
            (
                500,
                format!("Clever HTTP request head builder trapped (code {code})"),
            )
        })?;

    match response.first().copied() {
        Some(0) => {
            let head = response.get(1..).ok_or_else(|| {
                (
                    500,
                    String::from("malformed Clever HTTP request head response"),
                )
            })?;
            let total_length = head
                .len()
                .checked_add(body.len())
                .ok_or_else(|| (400, String::from("HTTP request size overflow")))?;
            let mut request = Vec::with_capacity(total_length);
            request.extend_from_slice(head);
            request.extend_from_slice(body);
            Ok(request)
        }
        Some(1) => {
            let mut offset = 1usize;
            let message = read_len_prefixed_str(&response, &mut offset)
                .unwrap_or_else(|| String::from("invalid HTTP request wire"));
            Err((400, message))
        }
        _ => Err((
            500,
            String::from("malformed Clever HTTP request head response"),
        )),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParsedHttpUrl<'a> {
    pub(crate) host: &'a str,
    pub(crate) port: u16,
    pub(crate) path_and_query: &'a str,
}

pub(crate) fn parse_http_url(url: &str) -> Result<ParsedHttpUrl<'_>, (u32, String)> {
    let response = clever_ffi::http_parse_url(url.as_bytes())
        .map_err(|code| (400, format!("Clever HTTP URL parser trapped (code {code})")))?;

    match response.first().copied() {
        Some(0) => {
            let host_start = read_le_u32(&response, 1)
                .ok_or_else(|| (400, String::from("malformed Clever HTTP URL response")))?
                as usize;
            let host_length = read_le_u32(&response, 5)
                .ok_or_else(|| (400, String::from("malformed Clever HTTP URL response")))?
                as usize;
            let port = read_le_u16(&response, 9)
                .ok_or_else(|| (400, String::from("malformed Clever HTTP URL response")))?;
            let path_start = read_le_u32(&response, 11)
                .ok_or_else(|| (400, String::from("malformed Clever HTTP URL response")))?
                as usize;
            let path_length = read_le_u32(&response, 15)
                .ok_or_else(|| (400, String::from("malformed Clever HTTP URL response")))?
                as usize;

            let host_end = host_start
                .checked_add(host_length)
                .ok_or_else(|| (400, String::from("invalid host span in HTTP URL")))?;
            let host = url
                .get(host_start..host_end)
                .ok_or_else(|| (400, String::from("invalid host span in HTTP URL")))?;

            let path_and_query = if path_length == 0 {
                "/"
            } else {
                let path_end = path_start
                    .checked_add(path_length)
                    .ok_or_else(|| (400, String::from("invalid path span in HTTP URL")))?;
                url.get(path_start..path_end)
                    .ok_or_else(|| (400, String::from("invalid path span in HTTP URL")))?
            };

            Ok(ParsedHttpUrl {
                host,
                port,
                path_and_query,
            })
        }
        Some(1) => {
            let code = read_le_u32(&response, 1).unwrap_or(400);
            let mut offset = 5usize;
            let message = read_len_prefixed_str(&response, &mut offset)
                .unwrap_or_else(|| String::from("invalid HTTP URL"));
            Err((code, message))
        }
        _ => Err((400, String::from("malformed Clever HTTP URL response"))),
    }
}
