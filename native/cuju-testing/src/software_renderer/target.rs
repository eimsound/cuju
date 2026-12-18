//! Host-owned RGBA8 render target buffer delegating clear operations to CleverLang.

use crate::clever_ffi;
use crate::software_renderer::geometry::PxRect;

#[derive(Default)]
pub(super) struct Target {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: Vec<u8>,
    pub(super) in_use: bool,
}

impl Target {
    pub(super) fn ensure(&mut self, width: u32, height: u32) {
        let byte_length = (width as usize) * (height as usize) * 4;
        if self.pixels.len() < byte_length {
            self.pixels.resize(byte_length, 0);
        }
        self.width = width;
        self.height = height;
    }

    pub(super) fn active_slice(&self) -> &[u8] {
        let byte_length = (self.width as usize) * (self.height as usize) * 4;
        &self.pixels[..byte_length.min(self.pixels.len())]
    }

    pub(super) fn active_slice_mut(&mut self) -> &mut [u8] {
        let byte_length = (self.width as usize) * (self.height as usize) * 4;
        let length = byte_length.min(self.pixels.len());
        &mut self.pixels[..length]
    }

    pub(super) fn clear_all(&mut self, premultiplied_color: [f32; 4]) {
        let width = self.width;
        let height = self.height;
        clever_ffi::sw_target_clear_all(
            self.active_slice_mut(),
            width,
            height,
            premultiplied_color,
        );
    }

    pub(super) fn clear_rect(&mut self, bounds: PxRect, premultiplied_color: [f32; 4]) {
        let width = self.width;
        let height = self.height;
        clever_ffi::sw_target_clear_rect(
            self.active_slice_mut(),
            width,
            height,
            bounds,
            premultiplied_color,
        );
    }
}
