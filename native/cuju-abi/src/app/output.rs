//! Borrowed `cuju_step` output streams and `FrameHeader` FFI conversion.

use cuju_platform::{
    A11yDiffOp, CodecError, FrameHeader, PaintOp, PlatformCmd, SceneData, decode_a11y_diff,
    decode_paint_ops, decode_platform_cmds, decode_scene,
};

use crate::ffi;

/// Decoded frame header and borrowed output byte slices from one [`CleverApp::step`](crate::CleverApp::step) call.
#[derive(Debug)]
pub struct StepOutput<'a> {
    pub header: FrameHeader,
    pub scene_bytes: &'a [u8],
    pub paint_sink_bytes: &'a [u8],
    pub platform_commands_bytes: &'a [u8],
    pub a11y_bytes: &'a [u8],
}

impl<'a> StepOutput<'a> {
    /// Decodes `scene_bytes` as a GPU [`SceneData`] stream.
    pub fn decode_scene(&self) -> Result<SceneData, CodecError> {
        decode_scene(self.scene_bytes)
    }

    /// Decodes `paint_sink_bytes` as framed [`PaintOp`] records.
    pub fn decode_paint_ops(&self) -> Result<Vec<PaintOp>, CodecError> {
        decode_paint_ops(self.paint_sink_bytes)
    }

    /// Decodes `platform_commands_bytes` as framed [`PlatformCmd`] records.
    pub fn decode_platform_cmds(&self) -> Result<Vec<PlatformCmd>, CodecError> {
        decode_platform_cmds(self.platform_commands_bytes)
    }

    /// Decodes `a11y_bytes` as framed [`A11yDiffOp`] records.
    pub fn decode_a11y_diff(&self) -> Result<Vec<A11yDiffOp>, CodecError> {
        decode_a11y_diff(self.a11y_bytes)
    }
}

pub(super) fn zeroed_ffi_header() -> ffi::FrameHeader {
    ffi::FrameHeader {
        frameId: 0,
        nextFrameDelayMs: 0,
        protocolVersion: 0,
        renderMode: 0,
        flags: 0,
        clearColorRgba8: 0,
        clipCount: 0,
        quadCount: 0,
        shadowCount: 0,
        underlineCount: 0,
        monoSpriteCount: 0,
        polySpriteCount: 0,
        layerCount: 0,
        pathFillCount: 0,
    }
}

pub(super) fn frame_header_from_ffi(header: ffi::FrameHeader) -> FrameHeader {
    FrameHeader {
        frame_id: header.frameId,
        next_frame_delay_ms: header.nextFrameDelayMs,
        protocol_version: header.protocolVersion,
        render_mode: header.renderMode,
        flags: header.flags,
        clear_color_rgba8: header.clearColorRgba8,
        clip_count: header.clipCount,
        quad_count: header.quadCount,
        shadow_count: header.shadowCount,
        underline_count: header.underlineCount,
        mono_sprite_count: header.monoSpriteCount,
        poly_sprite_count: header.polySpriteCount,
        layer_count: header.layerCount,
        path_fill_count: header.pathFillCount,
    }
}
