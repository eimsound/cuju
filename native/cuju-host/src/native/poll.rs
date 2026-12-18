//! Frame poll payload assembly (header, input events, effect events).

use std::time::Instant;

use cuju_platform::{
    FRAME_DELAY_NONE, FrameHeader, PROTOCOL_VERSION, Renderer, encode_poll_payload_into,
};
use cuju_runner::HostWindow;

use crate::native::NativeCore;

impl<W: HostWindow, R: Renderer> NativeCore<W, R> {
    pub(crate) fn build_poll_payload(&mut self, timestamp_milliseconds: u64, output: &mut Vec<u8>) {
        self.frame_start_instant = Some(Instant::now());

        self.engine.poll_services_for_frame();

        if !self.initial_sync_sent {
            self.initial_sync_sent = true;
            self.engine.prepend_initial_sync_inputs();
        }

        self.engine.encode_frame_inputs(timestamp_milliseconds);
        self.engine.clear_pending_inputs();

        let effect_bytes = self.engine.take_effect_events_wire();

        self.next_frame_sequence = self.next_frame_sequence.saturating_add(1);
        let render_mode_bits = self
            .engine
            .compute_render_mode_bits(self.engine.base_render_mode(), false);
        let header = FrameHeader {
            frame_id: self.next_frame_sequence,
            next_frame_delay_ms: FRAME_DELAY_NONE,
            protocol_version: PROTOCOL_VERSION,
            render_mode: render_mode_bits,
            flags: 0,
            clear_color_rgba8: 0,
            clip_count: 0,
            quad_count: 0,
            shadow_count: 0,
            underline_count: 0,
            mono_sprite_count: 0,
            poly_sprite_count: 0,
            layer_count: 0,
            path_fill_count: 0,
        };

        encode_poll_payload_into(output, &header, self.engine.input_scratch(), &effect_bytes);
    }
}
