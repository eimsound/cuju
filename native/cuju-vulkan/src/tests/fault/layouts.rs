//! Image layouts as left by submitted commands, checked against what later commands expect.
//!
//! Commands that are recorded but never submitted have no effect here, as on the GPU.

use std::collections::HashMap;

use ash::vk::{self, Handle as _, ImageLayout};

use super::{Tracker, with_tracker};

/// Image, mip level, and array layer.
type Subresource = (u64, u32, u32);

#[derive(Default)]
pub(super) struct Layouts {
    /// Layouts on the GPU; absent subresources are `UNDEFINED`.
    submitted: HashMap<Subresource, ImageLayout>,
    /// Layouts after the commands recorded so far.
    recorded: HashMap<Subresource, ImageLayout>,
    views: HashMap<u64, Vec<Subresource>>,
    /// Attachment views of each framebuffer.
    framebuffers: HashMap<u64, Vec<u64>>,
    /// Initial and final layout of each attachment.
    render_passes: HashMap<u64, Vec<(ImageLayout, ImageLayout)>>,
}

impl Layouts {
    /// Forgets the images for which `gone` holds, as their handles may be reused.
    pub(super) fn forget_images(&mut self, gone: impl Fn(u64) -> bool) {
        self.submitted.retain(|(image, ..), _| !gone(*image));
        self.recorded.retain(|(image, ..), _| !gone(*image));
    }

    fn recorded(&self, subresource: &Subresource) -> ImageLayout {
        self.recorded.get(subresource).copied().unwrap_or_default()
    }
}

fn subresources(image: vk::Image, range: &vk::ImageSubresourceRange) -> Vec<Subresource> {
    let levels = range.base_mip_level..range.base_mip_level + range.level_count;
    let layers = range.base_array_layer..range.base_array_layer + range.layer_count;
    levels
        .flat_map(|level| layers.clone().map(move |layer| (image.as_raw(), level, layer)))
        .collect()
}

pub(super) fn view_created(view: u64, create_information: &vk::ImageViewCreateInfo) {
    let covered = subresources(create_information.image, &create_information.subresource_range);
    with_tracker(|tracker| tracker.layouts.views.insert(view, covered));
}

pub(super) fn framebuffer_created(framebuffer: u64, views: &[vk::ImageView]) {
    let views = views.iter().map(|view| view.as_raw()).collect();
    with_tracker(|tracker| tracker.layouts.framebuffers.insert(framebuffer, views));
}

pub(super) fn render_pass_created(render_pass: u64, attachments: &[vk::AttachmentDescription]) {
    let layouts = attachments
        .iter()
        .map(|attachment| (attachment.initial_layout, attachment.final_layout))
        .collect();
    with_tracker(|tracker| tracker.layouts.render_passes.insert(render_pass, layouts));
}

pub(super) fn recording_began() {
    with_tracker(|tracker| tracker.layouts.recorded = tracker.layouts.submitted.clone());
}

pub(super) fn recording_submitted() {
    with_tracker(|tracker| tracker.layouts.submitted = tracker.layouts.recorded.clone());
}

fn transition(
    tracker: &mut Tracker,
    command: &str,
    covered: &[Subresource],
    old: ImageLayout,
    new: ImageLayout,
) {
    for subresource in covered {
        let actual = tracker.layouts.recorded(subresource);
        if old != ImageLayout::UNDEFINED && actual != old {
            tracker.violations.push(format!(
                "{command} expects VkImageLayout {}, image is in {}",
                old.as_raw(),
                actual.as_raw()
            ));
        }
        tracker.layouts.recorded.insert(*subresource, new);
    }
}

pub(super) fn barriers(barriers: &[vk::ImageMemoryBarrier]) {
    with_tracker(|tracker| {
        for barrier in barriers {
            let covered = subresources(barrier.image, &barrier.subresource_range);
            transition(
                tracker,
                "barrier",
                &covered,
                barrier.old_layout,
                barrier.new_layout,
            );
        }
    });
}

/// Applies the final layouts at once: no pass samples its own attachments.
pub(super) fn render_pass_began(render_pass: u64, framebuffer: u64) {
    with_tracker(|tracker| {
        let views = tracker.layouts.framebuffers[&framebuffer].clone();
        let layouts = tracker.layouts.render_passes[&render_pass].clone();
        for (view, (initial, last)) in views.iter().zip(layouts) {
            let covered = tracker.layouts.views[view].clone();
            transition(tracker, "render pass", &covered, initial, last);
        }
    });
}

/// Every image of a bound descriptor set has to be sampleable, including the parts not sampled.
pub(super) fn sets_bound(sets: &[u64]) {
    with_tracker(|tracker| {
        let Tracker {
            layouts,
            bindings,
            violations,
            ..
        } = tracker;
        for ((set, binding), (object_type, view)) in bindings.iter() {
            if *object_type != vk::ObjectType::IMAGE_VIEW || !sets.contains(set) {
                continue;
            }
            for subresource in layouts.views.get(view).into_iter().flatten() {
                let actual = layouts.recorded(subresource);
                if actual != ImageLayout::SHADER_READ_ONLY_OPTIMAL {
                    let (_, level, layer) = subresource;
                    violations.push(format!(
                        "binding {binding} samples level {level} layer {layer} in VkImageLayout {}",
                        actual.as_raw()
                    ));
                }
            }
        }
    });
}
