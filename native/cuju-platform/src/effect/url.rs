//! Safe external URL validation shared across native services and platform shells.

/// Maximum permitted byte length for an external URL passed to `openUrl`.
pub const MAX_OPEN_URL_LENGTH: usize = 8192;

/// Validates that `url` uses an allowed safe external scheme (`http://`, `https://`, or
/// `mailto:`), does not exceed [`MAX_OPEN_URL_LENGTH`] bytes, and contains no ASCII control
/// characters or whitespace.
pub fn validate_open_url(url: &str) -> Result<&str, String> {
    if url.is_empty() {
        return Err(String::from("URL must not be empty"));
    }
    if url.len() > MAX_OPEN_URL_LENGTH {
        return Err(format!(
            "URL exceeds maximum length ({MAX_OPEN_URL_LENGTH} bytes)"
        ));
    }
    if url
        .bytes()
        .any(|byte| byte < 0x20 || byte == 0x7F || byte.is_ascii_whitespace())
    {
        return Err(String::from(
            "URL must not contain control characters or whitespace",
        ));
    }
    let lowercase = url.to_ascii_lowercase();
    let allowed = lowercase.starts_with("http://")
        || lowercase.starts_with("https://")
        || lowercase.starts_with("mailto:");
    if !allowed {
        return Err(format!(
            "unsupported or unsafe URL scheme (allowed: http://, https://, mailto:): {url}"
        ));
    }
    // Require non-empty host/address after scheme prefix.
    if lowercase == "http://" || lowercase == "https://" || lowercase == "mailto:" {
        return Err(String::from(
            "URL missing authority or address after scheme",
        ));
    }
    Ok(url)
}
