//! Thread-safe thin Rust FFI bridge to the CleverLang `cuju.services.clever` module.
//!
//! All calls are serialized behind a crate-local [`Mutex`] because Clever's `--trap=return`
//! runtime tracks per-unit trap and heap state globally. Any non-zero trap status triggers
//! `clv_reset()` while the lock is held before returning `Err(status)`.

use std::ptr;
use std::slice;
use std::sync::Mutex;

#[allow(clippy::all, dead_code)]
mod ffi {
    include!(concat!(env!("OUT_DIR"), "/cuju_services_clever.rs"));
}

static CLEVER_SERVICES_LOCK: Mutex<()> = Mutex::new(());

/// Copies a Clever `Bytes` handle into a Rust `Vec<u8>` and releases the Clever handle.
///
/// # Safety
/// Must be called while holding `CLEVER_SERVICES_LOCK` with a handle owned by the host.
unsafe fn take_clv_bytes(block: *mut ffi::ClvBlock) -> Vec<u8> {
    if block.is_null() {
        return Vec::new();
    }
    let length = unsafe { ffi::clv_bytes_len(block) } as usize;
    let output = if length == 0 {
        Vec::new()
    } else {
        let data = unsafe { ffi::clv_bytes_data(block) };
        if data.is_null() {
            Vec::new()
        } else {
            unsafe { slice::from_raw_parts(data, length) }.to_vec()
        }
    };
    unsafe { ffi::clv_drop(block) };
    output
}

fn call_u32(call: impl FnOnce(&mut u32) -> u32) -> Result<u32, u32> {
    let _guard = CLEVER_SERVICES_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output = 0u32;
    let status = call(&mut output);
    if status != 0 {
        unsafe { ffi::clv_reset() };
        return Err(status);
    }
    Ok(output)
}

fn call_u64(call: impl FnOnce(&mut u64) -> u32) -> Result<u64, u32> {
    let _guard = CLEVER_SERVICES_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output = 0u64;
    let status = call(&mut output);
    if status != 0 {
        unsafe { ffi::clv_reset() };
        return Err(status);
    }
    Ok(output)
}

fn call_bytes(call: impl FnOnce(&mut *mut ffi::ClvBlock) -> u32) -> Result<Vec<u8>, u32> {
    let _guard = CLEVER_SERVICES_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output: *mut ffi::ClvBlock = ptr::null_mut();
    let status = call(&mut output);
    if status != 0 {
        unsafe { ffi::clv_reset() };
        return Err(status);
    }
    Ok(unsafe { take_clv_bytes(output) })
}

pub(crate) fn kv_validate_key(key: &[u8]) -> Result<u32, u32> {
    call_u32(|output| unsafe {
        ffi::cuju_services_kv_validate_key(key.as_ptr(), key.len() as u64, output)
    })
}

pub(crate) fn fnv1a64_init() -> Result<u64, u32> {
    call_u64(|output| unsafe { ffi::cuju_services_fnv1a64_init(output) })
}

pub(crate) fn fnv1a64_update(state: u64, chunk: &[u8]) -> Result<u64, u32> {
    call_u64(|output| unsafe {
        ffi::cuju_services_fnv1a64_update(state, chunk.as_ptr(), chunk.len() as u64, output)
    })
}

pub(crate) fn kv_encode_header(count: u64) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe { ffi::cuju_services_kv_encode_header(count, output) })
}

pub(crate) fn kv_encode_entry_meta(key: &[u8], value_length: u64) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_kv_encode_entry_meta(
            key.as_ptr(),
            key.len() as u64,
            value_length,
            output,
        )
    })
}

pub(crate) fn kv_decode(file_bytes: &[u8]) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_kv_decode(file_bytes.as_ptr(), file_bytes.len() as u64, output)
    })
}

pub(crate) fn http_parse_url(url: &[u8]) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_parse_url(url.as_ptr(), url.len() as u64, output)
    })
}

pub(crate) fn http_format_host_port(host: &[u8], port: u16) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_format_host_port(host.as_ptr(), host.len() as u64, port, output)
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn http_format_host_header(host: &[u8], port: u16) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_format_host_header(host.as_ptr(), host.len() as u64, port, output)
    })
}

pub(crate) fn http_validate_headers(headers: &[u8]) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_validate_headers(headers.as_ptr(), headers.len() as u64, output)
    })
}

pub(crate) fn http_build_request_head(wire: &[u8], body_length: u64) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_build_request_head(
            wire.as_ptr(),
            wire.len() as u64,
            body_length,
            output,
        )
    })
}

pub(crate) fn http_parse_response_headers(
    raw: &[u8],
    maximum_body_bytes: u64,
) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_parse_response_headers(
            raw.as_ptr(),
            raw.len() as u64,
            maximum_body_bytes,
            output,
        )
    })
}

pub(crate) fn http_chunked_is_complete(body_raw: &[u8]) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_chunked_is_complete(
            body_raw.as_ptr(),
            body_raw.len() as u64,
            output,
        )
    })
}

pub(crate) fn http_decode_response(raw: &[u8], maximum_body_bytes: u64) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_decode_response(
            raw.as_ptr(),
            raw.len() as u64,
            maximum_body_bytes,
            output,
        )
    })
}

pub(crate) fn http_decode_chunked_page(
    raw: &[u8],
    position: u64,
    total_so_far: u64,
    maximum_body_bytes: u64,
    maximum_spans: u64,
) -> Result<Vec<u8>, u32> {
    call_bytes(|output| unsafe {
        ffi::cuju_services_http_decode_chunked_page(
            raw.as_ptr(),
            raw.len() as u64,
            position,
            total_so_far,
            maximum_body_bytes,
            maximum_spans,
            output,
        )
    })
}
