//! Host-owned CPU texture storage passed zero-copy to CleverLang sprite samplers.

use cuju_platform::TextureFormat;

pub(super) struct TextureEntry {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: TextureFormat,
    pub(super) bytes_per_pixel: u32,
    pub(super) data: Vec<u8>,
}
