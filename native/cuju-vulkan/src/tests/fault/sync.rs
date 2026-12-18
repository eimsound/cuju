//! Binary semaphore, acquired swapchain image, and retired swapchain bookkeeping.

use std::collections::HashSet;

use super::with_tracker;

#[derive(Default)]
pub(super) struct Sync {
    /// Semaphores with a signal operation that nothing has waited for yet.
    signaled: HashSet<u64>,
    /// Images acquired and not presented since, as (swapchain, index).
    acquired: HashSet<(u64, u32)>,
    /// Swapchains already passed as `oldSwapchain`, which also happens when the creation fails.
    retired: HashSet<u64>,
}

impl Sync {
    /// Number of images not presented and of semaphores not waited for.
    pub(super) fn pending(&self) -> (usize, usize) {
        (self.acquired.len(), self.signaled.len())
    }

    pub(super) fn semaphore_destroyed(&mut self, semaphore: u64) {
        self.signaled.remove(&semaphore);
    }

    pub(super) fn swapchain_destroyed(&mut self, swapchain: u64) {
        self.acquired.retain(|(owner, _)| *owner != swapchain);
        self.retired.remove(&swapchain);
    }
}

/// Checks an acquisition before the driver sees it. The renderer never needs two images at once, so
/// one still held here was lost by an earlier frame.
pub(super) fn acquiring(swapchain: u64, semaphore: u64) {
    with_tracker(|tracker| {
        if tracker.synchronization.signaled.contains(&semaphore) {
            tracker
                .violations
                .push("acquire signals a semaphore that is still signaled".into());
        }
        if tracker
            .synchronization
            .acquired
            .iter()
            .any(|(owner, _)| *owner == swapchain)
        {
            tracker
                .violations
                .push("acquire while an earlier image was never presented".into());
        }
        if tracker.synchronization.retired.contains(&swapchain) {
            tracker
                .violations
                .push("acquire from a retired swapchain".into());
        }
    });
}

pub(super) fn acquired(swapchain: u64, semaphore: u64, index: u32) {
    with_tracker(|tracker| {
        tracker.synchronization.signaled.insert(semaphore);
        tracker.synchronization.acquired.insert((swapchain, index));
    });
}

/// Records the semaphore operations of a successful submission or presentation.
pub(super) fn queued(waits: &[u64], signals: &[u64]) {
    with_tracker(|tracker| {
        for wait in waits {
            if !tracker.synchronization.signaled.remove(wait) {
                tracker
                    .violations
                    .push("wait for a semaphore that nothing signals".into());
            }
        }
        for signal in signals {
            if !tracker.synchronization.signaled.insert(*signal) {
                tracker
                    .violations
                    .push("submission signals a semaphore that is still signaled".into());
            }
        }
    });
}

pub(super) fn presented(swapchain: u64, index: u32) {
    with_tracker(|tracker| {
        if !tracker.synchronization.acquired.remove(&(swapchain, index)) {
            tracker
                .violations
                .push("present of an image that is not acquired".into());
        }
    });
}

pub(super) fn retiring(old_swapchain: u64) {
    if old_swapchain != 0 {
        with_tracker(|tracker| {
            if !tracker.synchronization.retired.insert(old_swapchain) {
                tracker
                    .violations
                    .push("retired swapchain passed as oldSwapchain".into());
            }
        });
    }
}
