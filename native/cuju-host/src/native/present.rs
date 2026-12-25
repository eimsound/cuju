//! Pull-driven frame presentation adapter delegating side channels, scene skip/render,
//! paint-sink recording, and next-frame scheduling to [`cuju_runner::HostEngine`].

use cuju_platform::{
    A11yDiffOp, CUJU_PROTOCOL_VERSION, FrameFlags, PaintOp, PresentPayload, RenderMode, Renderer,
    decode_a11y_diff, decode_paint_ops, decode_platform_cmds, decode_present_payload,
};
use cuju_runner::{HostWindow, RENDER_MODE_MASK};

use crate::native::NativeCore;

impl<W: HostWindow, R: Renderer> NativeCore<W, R> {
    pub(crate) fn present_frame(&mut self, raw_bytes: &[u8]) -> Result<(), String> {
        let result = self.present_frame_inner(raw_bytes);
        if let Err(ref error) = result {
            self.engine.record_fatal_error(error.clone());
        }
        result
    }

    fn present_frame_inner(&mut self, raw_bytes: &[u8]) -> Result<(), String> {
        self.engine.clear_force_full_rebuild();
        let payload = decode_present_payload(raw_bytes).map_err(|error| error.to_string())?;
        if payload.header.protocol_version != CUJU_PROTOCOL_VERSION {
            return Err(format!(
                "FrameHeader protocol_version mismatch: host expected {CUJU_PROTOCOL_VERSION}, got {}",
                payload.header.protocol_version
            ));
        }
        let base_mode = RenderMode::from_u32(payload.header.render_mode & RENDER_MODE_MASK)
            .unwrap_or_else(|| self.engine.base_render_mode());

        self.apply_side_channels(&payload)?;

        let flags = payload.header.frame_flags();
        let full_redraw = flags.contains(FrameFlags::FULL_REDRAW);
        let elapsed_milliseconds = self
            .frame_start_instant
            .take()
            .map_or(0.0, |start_instant| {
                start_instant.elapsed().as_secs_f32() * 1000.0
            });

        match base_mode {
            RenderMode::GpuScene => {
                let clear_rgba = payload.header.clear_color_f32();
                self.engine
                    .present_scene_bytes(
                        payload.scene_bytes,
                        clear_rgba,
                        full_redraw,
                        elapsed_milliseconds,
                    )
                    .map_err(|error| error.to_string())?;
            }
            RenderMode::PaintSink => {
                let operations: Option<Vec<PaintOp>> = if payload.paint_sink_bytes.is_empty() {
                    None
                } else {
                    Some(
                        decode_paint_ops(payload.paint_sink_bytes)
                            .map_err(|error| error.to_string())?,
                    )
                };
                self.engine
                    .present_paint_ops(operations.as_deref(), full_redraw, elapsed_milliseconds)
                    .map_err(|error| error.to_string())?;
            }
        }

        self.engine.record_frame_completed();
        self.engine.schedule_next_frame(payload.header);
        Ok(())
    }

    /// Accessibility diffs, effect commands, and platform commands, in that order.
    fn apply_side_channels(&mut self, payload: &PresentPayload<'_>) -> Result<(), String> {
        if !payload.a11y_bytes.is_empty() {
            let operations: Vec<A11yDiffOp> =
                decode_a11y_diff(payload.a11y_bytes).map_err(|error| error.to_string())?;
            self.engine.apply_a11y_ops(&operations);
        }

        self.engine
            .submit_effect_wire(payload.effect_commands_bytes)
            .map_err(|error| error.to_string())?;

        if !payload.platform_commands_bytes.is_empty() {
            let commands = decode_platform_cmds(payload.platform_commands_bytes)
                .map_err(|error| error.to_string())?;
            self.engine.execute_platform_cmds(commands);
        }
        Ok(())
    }
}
