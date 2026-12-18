//! Per-frame header, render mode, and frame flags exchanged by `cuju_step`.

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};

/// Binary wire protocol version shared between Clever core and Rust shell.
pub const PROTOCOL_VERSION: u32 = 1;

/// Sentinel value for `FrameHeader::next_frame_delay_ms` meaning no frame timer is requested.
pub const FRAME_DELAY_NONE: u64 = u64::MAX;

/// Low-bit mask selecting the presentation channel (`0 = GpuScene`, `1 = PaintSink`).
pub const RENDER_MODE_MASK: u32 = 3;

/// `renderMode` bit 8 (`0x100`): disable `ui.memo` subtree pruning (`CUJU_DISABLE_MEMO=1`).
pub const RENDER_FLAG_DISABLE_MEMO: u32 = 0x100;

/// `renderMode` bit 9 (`0x200`): disable in-place attribute patching (`CUJU_DISABLE_PATCH=1`).
pub const RENDER_FLAG_DISABLE_PATCH: u32 = 0x200;

/// `renderMode` bit 10 (`0x400`): force full rebuild on boundary frames (init, resize, theme/scale
/// change, `.so` hot-reload, or post-trap `clv_reset()` recovery).
pub const RENDER_FLAG_FORCE_FULL_REBUILD: u32 = 0x400;

/// Presentation mode selected for `cuju_step`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderMode {
    /// Emit GPU primitive buffers in `outSceneBytes`.
    #[default]
    GpuScene = 0,
    /// Emit semantic retained PaintSink opcodes in `outPaintSinkBytes`.
    PaintSink = 1,
}

impl RenderMode {
    /// Converts a raw wire `u32` into a `RenderMode`.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::GpuScene),
            1 => Some(Self::PaintSink),
            _ => None,
        }
    }

    /// Returns the wire `u32` representation.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

impl TryFrom<u32> for RenderMode {
    type Error = u32;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::from_u32(value).ok_or(value)
    }
}

impl From<RenderMode> for u32 {
    fn from(mode: RenderMode) -> Self {
        mode.as_u32()
    }
}

bitflags! {
    /// Status flags returned in [`FrameHeader::flags`].
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct FrameFlags: u32 {
        /// The frame produced visual changes that should be presented.
        const HAS_FRAME_CHANGES = 1 << 0;
        /// The full frame must be redrawn rather than applying partial damage.
        const FULL_REDRAW       = 1 << 1;
        /// The application requested exit.
        const QUIT_REQUESTED    = 1 << 2;
        /// Accessibility tree diffs were emitted in `outA11yBytes`.
        const HAS_A11Y_DIFF     = 1 << 3;
    }
}

/// 64-byte zero-padding FFI header returned by `cuju_step`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct FrameHeader {
    pub frame_id: u64,
    pub next_frame_delay_ms: u64,
    pub protocol_version: u32,
    pub render_mode: u32,
    pub flags: u32,
    pub clear_color_rgba8: u32,
    pub clip_count: u32,
    pub quad_count: u32,
    pub shadow_count: u32,
    pub underline_count: u32,
    pub mono_sprite_count: u32,
    pub poly_sprite_count: u32,
    pub layer_count: u32,
    pub path_fill_count: u32,
}

impl FrameHeader {
    /// Decodes known bits from `self.flags`.
    pub const fn frame_flags(&self) -> FrameFlags {
        FrameFlags::from_bits_truncate(self.flags)
    }

    /// Decodes `self.render_mode` if valid.
    pub const fn mode(&self) -> Option<RenderMode> {
        RenderMode::from_u32(self.render_mode)
    }

    /// Converts packed `0xRRGGBBAA` clear color into normalized straight-alpha `[r, g, b, a]`.
    pub fn clear_color_f32(&self) -> [f32; 4] {
        let color = self.clear_color_rgba8;
        [
            ((color >> 24) & 0xFF) as f32 / 255.0,
            ((color >> 16) & 0xFF) as f32 / 255.0,
            ((color >> 8) & 0xFF) as f32 / 255.0,
            (color & 0xFF) as f32 / 255.0,
        ]
    }
}
