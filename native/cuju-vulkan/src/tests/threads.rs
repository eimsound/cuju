//! Renderers used from several threads at once.

use std::thread;

use crate::context::{VulkanContext, VulkanSurfaceTarget};

/// The Khronos loader can crash here without the lock in [`crate::loader`]. That every call takes it
/// is checked by the hooks in [`super::fault`].
#[test]
fn contexts_can_be_created_and_destroyed_on_several_threads() {
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..25 {
                    let (context, _) = VulkanContext::new(VulkanSurfaceTarget::Headless)
                        .expect("headless vulkan context");
                    unsafe { context.destroy() };
                }
            });
        }
    });
}
