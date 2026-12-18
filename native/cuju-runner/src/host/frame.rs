//! Push-driven frame step adapter: `CleverApp::step_raw` execution, legacy `renderMode` fallback,
//! trap recovery, and delegation to [`HostEngine`] for side channels and scene presentation.

use std::time::Instant;

use cuju_abi::AbiError;
use cuju_platform::{
    A11yDiffOp, CodecError, FrameFlags, FrameHeader, PaintOp, PlatformCmd, RenderMode, Renderer,
};

use crate::host::engine::{HostEngine, SceneStepOutput};
use crate::host::error::RunnerError;
use crate::host::window::HostWindow;
use crate::host::{HostCore, RENDER_MODE_MASK};

impl<W: HostWindow, R: Renderer> HostCore<W, R> {
    pub(super) fn step_and_render(
        &mut self,
        timestamp_milliseconds: u64,
        base_mode: RenderMode,
    ) -> Result<(), RunnerError> {
        let frame_start = Instant::now();

        self.engine.poll_services_for_frame();
        self.engine.encode_frame_inputs(timestamp_milliseconds);

        let requested_bits = self.compute_render_mode_bits(base_mode);
        let stepped = self.execute_clever_step(requested_bits)?;
        let Some(frame) = stepped else {
            self.trapped_answers
                .after_trap(self.engine.pending_inputs_mut());
            // Trap recovered cleanly; render active Error Overlay immediately over the last good
            // scene so the user sees diagnostic context instead of a frozen/blank window.
            if base_mode == RenderMode::GpuScene && self.engine.error_overlay().is_active() {
                self.engine.render_overlay_frame()?;
            }
            return Ok(());
        };
        self.trapped_answers
            .after_good_frame(self.engine.pending_inputs_mut());
        if !self.engine.pending_inputs().is_empty() {
            self.engine.request_frame_if_alive();
        }

        self.engine.apply_a11y_ops(&frame.a11y_operations);
        self.engine.execute_platform_cmds(frame.platform_commands);

        let flags = frame.header.frame_flags();
        let full_redraw = flags.contains(FrameFlags::FULL_REDRAW);
        let elapsed_milliseconds = frame_start.elapsed().as_secs_f32() * 1000.0;

        match base_mode {
            RenderMode::GpuScene => {
                if let Some(scene_output) = frame.scene {
                    let clear_rgba = frame.header.clear_color_f32();
                    self.engine.present_scene_step(
                        scene_output,
                        clear_rgba,
                        full_redraw,
                        elapsed_milliseconds,
                    )?;
                }
            }
            RenderMode::PaintSink => {
                self.engine.present_paint_ops(
                    frame.paint_operations.as_deref(),
                    full_redraw,
                    elapsed_milliseconds,
                )?;
            }
        }

        self.engine.record_frame_completed();
        self.last_header = Some(frame.header);
        self.engine.schedule_next_frame(frame.header);
        Ok(())
    }

    fn execute_clever_step(
        &mut self,
        requested_bits: u32,
    ) -> Result<Option<DecodedFrame>, RunnerError> {
        let base_mode =
            RenderMode::from_u32(requested_bits & RENDER_MODE_MASK).unwrap_or(RenderMode::GpuScene);

        match self
            .app
            .step_raw(self.engine.input_scratch(), requested_bits)
        {
            Ok(output) => {
                let decoded = decode_step_output(&output, base_mode, &mut self.engine)?;
                if (requested_bits & !RENDER_MODE_MASK) != 0 {
                    self.high_flags_accepted = true;
                }
                self.last_render_mode_bits_sent = Some(requested_bits);
                self.engine.clear_force_full_rebuild();
                Ok(Some(decoded))
            }
            Err(AbiError::Trap(code)) => {
                let has_high_flags = (requested_bits & !RENDER_MODE_MASK) != 0;
                if !self.high_flags_accepted && has_high_flags && !self.strict_render_mode_flags {
                    let base_bits = requested_bits & RENDER_MODE_MASK;
                    match self.app.step_raw(self.engine.input_scratch(), base_bits) {
                        Ok(output) => {
                            let decoded = decode_step_output(&output, base_mode, &mut self.engine)?;
                            if !self.legacy_render_mode_only {
                                eprintln!(
                                    "cuju-runner: warning: legacy Clever app rejected high renderMode flags (0x{requested_bits:x}); falling back to base mode {base_bits}"
                                );
                            }
                            self.legacy_render_mode_only = true;
                            self.last_render_mode_bits_sent = Some(base_bits);
                            self.engine.clear_force_full_rebuild();
                            return Ok(Some(decoded));
                        }
                        Err(AbiError::Trap(retry_code)) => {
                            self.record_runtime_trap(retry_code);
                            return Ok(None);
                        }
                        Err(other) => {
                            self.record_step_error(format!(
                                "CleverApp step error after fallback: {other}"
                            ));
                            return Ok(None);
                        }
                    }
                }

                self.record_runtime_trap(code);
                Ok(None)
            }
            Err(other) => {
                self.record_step_error(format!("CleverApp step error: {other}"));
                Ok(None)
            }
        }
    }

    fn record_runtime_trap(&mut self, code: u32) {
        let detail =
            format!("CleverApp trapped (status={code}); clv_reset() restored last_good_state");
        eprintln!("cuju-runner: {detail}");
        self.engine
            .error_overlay_mut()
            .set_runtime_trap(code, detail);
        self.engine.arm_force_full_damage();
        self.trap_recoveries += 1;
        self.engine.arm_force_full_rebuild();
    }

    fn record_step_error(&mut self, detail: String) {
        eprintln!("cuju-runner: {detail}");
        self.engine
            .error_overlay_mut()
            .set_host_error("STEP ERROR", detail);
        self.engine.arm_force_full_damage();
        self.engine.arm_force_full_rebuild();
    }
}

struct DecodedFrame {
    header: FrameHeader,
    scene: Option<SceneStepOutput>,
    paint_operations: Option<Vec<PaintOp>>,
    platform_commands: Vec<PlatformCmd>,
    a11y_operations: Vec<A11yDiffOp>,
}

fn decode_step_output<W: HostWindow, R: Renderer>(
    output: &cuju_abi::StepOutput<'_>,
    base_mode: RenderMode,
    engine: &mut HostEngine<W, R>,
) -> Result<DecodedFrame, CodecError> {
    let scene = if base_mode == RenderMode::GpuScene && !output.scene_bytes.is_empty() {
        let clear_rgba = output.header.clear_color_f32();
        let full_redraw = output
            .header
            .frame_flags()
            .contains(FrameFlags::FULL_REDRAW);
        Some(engine.prepare_scene_step(output.scene_bytes, clear_rgba, full_redraw)?)
    } else {
        None
    };
    let paint_operations =
        if base_mode == RenderMode::PaintSink && !output.paint_sink_bytes.is_empty() {
            Some(output.decode_paint_ops()?)
        } else {
            None
        };
    let platform_commands = if output.platform_commands_bytes.is_empty() {
        Vec::new()
    } else {
        output.decode_platform_cmds()?
    };
    let a11y_operations = if output.a11y_bytes.is_empty() {
        Vec::new()
    } else {
        output.decode_a11y_diff()?
    };

    Ok(DecodedFrame {
        header: output.header,
        scene,
        paint_operations,
        platform_commands,
        a11y_operations,
    })
}
