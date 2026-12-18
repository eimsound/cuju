//! Answers to the app's requests that came in a frame the app trapped in.

use std::collections::VecDeque;

use cuju_platform::InputEvent;

/// Keeps those answers for the app, whose restored state still waits for them.
///
/// Each is given once more, on its own, after a frame that did not trap. One that traps again is
/// dropped: the app cannot handle it.
#[derive(Default)]
pub(super) struct TrappedAnswers {
    held: VecDeque<InputEvent>,
    /// The first input of the next frame is an answer given for the second time.
    retrying: bool,
}

impl TrappedAnswers {
    /// Takes the inputs of a frame that trapped and keeps the answers among them.
    pub(super) fn after_trap(&mut self, inputs: &mut Vec<InputEvent>) {
        let already_retried = usize::from(std::mem::take(&mut self.retrying));
        self.held
            .extend(inputs.drain(..).skip(already_retried).filter(is_answer));
    }

    /// Replaces the inputs of a frame that worked by the next answer to give again, if any.
    pub(super) fn after_good_frame(&mut self, inputs: &mut Vec<InputEvent>) {
        inputs.clear();
        inputs.extend(self.held.pop_front());
        self.retrying = !inputs.is_empty();
    }
}

fn is_answer(event: &InputEvent) -> bool {
    matches!(
        event,
        InputEvent::ImageDecoded { .. } | InputEvent::FileDialogResult { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(request_id: u32) -> InputEvent {
        InputEvent::ImageDecoded {
            request_id,
            bitmap_id: request_id,
            width: 1,
            height: 1,
            ok: true,
        }
    }

    fn file(request_id: u32) -> InputEvent {
        InputEvent::FileDialogResult {
            request_id,
            accepted: true,
            path: String::from("/a"),
        }
    }

    fn tick() -> InputEvent {
        InputEvent::Tick {
            timestamp_milliseconds: 1,
        }
    }

    #[test]
    fn answers_come_back_one_by_one_after_good_frames() {
        let mut answers = TrappedAnswers::default();
        let mut inputs = vec![InputEvent::PointerLeave, image(1), file(2), tick()];
        answers.after_trap(&mut inputs);
        assert_eq!(inputs, []);

        for expected in [vec![image(1)], vec![file(2)], vec![]] {
            inputs.push(tick());
            answers.after_good_frame(&mut inputs);
            assert_eq!(inputs, expected);
        }
    }

    #[test]
    fn frames_that_trap_without_the_answer_do_not_lose_it() {
        let mut answers = TrappedAnswers::default();
        let mut inputs = vec![image(1)];
        for _ in 0..3 {
            inputs.push(tick());
            answers.after_trap(&mut inputs);
            assert_eq!(inputs, []);
        }
        answers.after_good_frame(&mut inputs);
        assert_eq!(inputs, [image(1)]);
    }

    #[test]
    fn an_answer_that_traps_twice_is_dropped_and_the_others_still_come() {
        let mut answers = TrappedAnswers::default();
        let mut inputs = vec![image(1), image(2)];
        answers.after_trap(&mut inputs);
        answers.after_good_frame(&mut inputs);
        inputs.push(image(3));
        answers.after_trap(&mut inputs);

        for expected in [vec![image(2)], vec![image(3)], vec![]] {
            answers.after_good_frame(&mut inputs);
            assert_eq!(inputs, expected);
        }
    }
}
