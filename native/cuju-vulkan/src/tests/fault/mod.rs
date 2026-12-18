//! Vulkan failure injection and object lifetime tracking.
//!
//! In test builds [`load_entry`] hands out an `ash::Entry` whose functions pass through [`hooks`]
//! before reaching the real driver. While a [`FaultSession`] exists on a thread, the hooks fail the
//! calls selected there and record every object together with the objects it depends on;
//! without a session they only forward.

mod hooks;
mod layouts;
mod sync;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use ash::vk;

pub(super) use hooks::has_headless_surface;
pub(crate) use hooks::load_entry;

pub(super) type Handle = (vk::ObjectType, u64);

/// Calls that do not return the result of the driver.
#[derive(Default)]
enum Fault {
    #[default]
    None,
    /// The N-th fallible call runs out of device memory.
    Call(u32),
    /// The next calls of one function return these codes.
    Results(&'static str, VecDeque<vk::Result>),
    /// Every wait for the GPU runs out of device memory.
    Waits,
}

#[derive(Default)]
struct Tracker {
    /// Live objects and the objects that have to outlive them.
    live: HashMap<Handle, Vec<Handle>>,
    /// Buffer or image view last written to each descriptor set binding.
    bindings: HashMap<(u64, u32), Handle>,
    /// Swapchain owning each presentable image.
    swapchain_images: HashMap<u64, u64>,
    calls: u32,
    fault: Fault,
    injected: Option<&'static str>,
    gpu_busy: bool,
    synchronization: sync::Sync,
    layouts: layouts::Layouts,
    violations: Vec<String>,
}

thread_local! {
    static TRACKER: RefCell<Option<Tracker>> = const { RefCell::new(None) };
}

/// Runs `callback` on this thread's tracker; does nothing without a session.
fn with_tracker<R: Default>(callback: impl FnOnce(&mut Tracker) -> R) -> R {
    TRACKER.with_borrow_mut(|tracker| tracker.as_mut().map(callback).unwrap_or_default())
}

/// Counts one fallible call; returns the code to report instead of the result of the driver, if any.
fn inject(name: &'static str) -> Option<vk::Result> {
    with_tracker(|tracker| {
        tracker.calls += 1;
        let code = match &mut tracker.fault {
            Fault::Call(call_index) if *call_index == tracker.calls => {
                Some(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)
            }
            Fault::Results(function, codes) if *function == name => codes.pop_front(),
            Fault::Waits if matches!(name, "vkWaitForFences" | "vkDeviceWaitIdle") => {
                Some(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)
            }
            _ => None,
        };
        if code.is_some() {
            tracker.injected = Some(name);
        }
        code
    })
}

fn created(object_type: vk::ObjectType, raw: u64, outlived_by: Vec<Handle>) {
    with_tracker(|tracker| {
        if tracker.live.insert((object_type, raw), outlived_by).is_some() {
            tracker
                .violations
                .push(format!("{object_type:?} handle created twice"));
        }
    });
}

/// Records that `owner` has to outlive the live object `object`.
fn depends_on(object: Handle, owner: Handle) {
    with_tracker(|tracker| {
        if let Some(owners) = tracker.live.get_mut(&object) {
            owners.push(owner);
        }
    });
}

/// Remembers the images of a swapchain, which live and die with it.
fn swapchain_images(swapchain: u64, images: &[u64]) {
    with_tracker(|tracker| {
        tracker
            .swapchain_images
            .extend(images.iter().map(|&image| (image, swapchain)))
    });
}

/// The object that has to outlive a view of `image`.
fn view_owner(image: u64) -> Handle {
    with_tracker(|tracker| tracker.swapchain_images.get(&image).copied())
        .map_or((vk::ObjectType::IMAGE, image), |swapchain| {
            (vk::ObjectType::SWAPCHAIN_KHR, swapchain)
        })
}

/// Records a destruction; `false` when the object was not live, so the driver must not see the call.
fn destroyed(object_type: vk::ObjectType, raw: u64) -> bool {
    if raw == 0 {
        return true;
    }
    let double_free = with_tracker(|tracker| {
        let handle = (object_type, raw);
        if tracker.live.remove(&handle).is_none() {
            tracker
                .violations
                .push(format!("{object_type:?} destroyed but not live (double free)"));
            return true;
        }
        if tracker.gpu_busy {
            tracker
                .violations
                .push(format!("{object_type:?} destroyed while the GPU may still use it"));
        }
        // Descriptor sets and command buffers are freed with their pool.
        tracker.live.retain(|(child, _), owners| {
            let pooled = matches!(
                *child,
                vk::ObjectType::DESCRIPTOR_SET | vk::ObjectType::COMMAND_BUFFER
            );
            !(pooled && object_type != vk::ObjectType::DEVICE && owners.contains(&handle))
        });
        for ((child, _), owners) in &tracker.live {
            if owners.contains(&handle) {
                tracker
                    .violations
                    .push(format!("{object_type:?} destroyed before its dependent {child:?}"));
            }
        }
        let live = &tracker.live;
        tracker
            .bindings
            .retain(|(set, _), _| live.contains_key(&(vk::ObjectType::DESCRIPTOR_SET, *set)));
        match object_type {
            vk::ObjectType::SWAPCHAIN_KHR => {
                let images = &tracker.swapchain_images;
                tracker
                    .layouts
                    .forget_images(|image| images.get(&image) == Some(&raw));
                tracker
                    .swapchain_images
                    .retain(|_, swapchain| *swapchain != raw);
                tracker.synchronization.swapchain_destroyed(raw);
            }
            vk::ObjectType::IMAGE => tracker.layouts.forget_images(|image| image == raw),
            vk::ObjectType::SEMAPHORE => tracker.synchronization.semaphore_destroyed(raw),
            _ => {}
        }
        false
    });
    !double_free
}

fn bound(set: u64, binding: u32, resource: Handle) {
    if resource.1 != 0 {
        with_tracker(|tracker| {
            tracker.bindings.insert((set, binding), resource);
        });
    }
}

fn set_gpu_busy(busy: bool) {
    with_tracker(|tracker| tracker.gpu_busy = busy);
}

/// Tracks every renderer created and dropped on this thread during its lifetime.
pub(super) struct FaultSession(());

impl FaultSession {
    pub(super) fn start() -> Self {
        TRACKER.set(Some(Tracker::default()));
        Self(())
    }

    /// Makes the `call_index`-th (1-based) fallible call from now on fail.
    pub(super) fn fail_call(&self, call_index: u32) {
        self.arm(Fault::Call(call_index));
    }

    /// Makes the next calls of `function` return `codes`, one each.
    pub(super) fn return_codes(&self, function: &'static str, codes: &[vk::Result]) {
        self.arm(Fault::Results(function, codes.iter().copied().collect()));
    }

    /// Makes every wait for the GPU fail from now on.
    pub(super) fn fail_waits(&self) {
        self.arm(Fault::Waits);
    }

    fn arm(&self, fault: Fault) {
        with_tracker(|tracker| {
            tracker.calls = 0;
            tracker.fault = fault;
            tracker.injected = None;
        });
    }

    /// Stops injecting; returns the Vulkan function that was failed, if the call was reached. All codes
    /// passed to [`Self::return_codes`] must have been used.
    pub(super) fn disarm(&self) -> Option<&'static str> {
        with_tracker(|tracker| {
            if let Fault::Results(function, codes) = std::mem::take(&mut tracker.fault) {
                assert!(codes.is_empty(), "{function} did not return {codes:?}");
            }
            tracker.injected.take()
        })
    }

    pub(super) fn live_objects(&self) -> Vec<Handle> {
        let mut live: Vec<Handle> = with_tracker(|tracker| tracker.live.keys().copied().collect());
        live.sort_unstable();
        live
    }

    /// Asserts that no descriptor set still refers to a destroyed buffer or image view.
    pub(super) fn assert_bindings_live(&self, context: &str) {
        let dangling: Vec<String> = with_tracker(|tracker| {
            tracker
                .bindings
                .iter()
                .filter(|(_, resource)| !tracker.live.contains_key(resource))
                .map(|((_, binding), (object_type, _))| {
                    format!("binding {binding} -> {object_type:?}")
                })
                .collect()
        });
        assert!(dangling.is_empty(), "{context}: dangling descriptors {dangling:?}");
    }

    pub(super) fn assert_no_violations(&self, context: &str) {
        let violations = with_tracker(|tracker| tracker.violations.clone());
        assert!(violations.is_empty(), "{context}: {violations:?}");
    }

    /// Asserts that every acquired image was presented and every signaled semaphore waited for.
    pub(super) fn assert_nothing_pending(&self, context: &str) {
        let pending = with_tracker(|tracker| tracker.synchronization.pending());
        assert_eq!(pending, (0, 0), "{context}: pending images and semaphores");
    }

    /// Asserts that everything created so far was destroyed exactly once and in a valid order.
    pub(super) fn assert_all_released(&self, context: &str) {
        let leaked: Vec<vk::ObjectType> = self
            .live_objects()
            .iter()
            .map(|(object_type, _)| *object_type)
            .collect();
        assert!(leaked.is_empty(), "{context}: leaked {leaked:?}");
        self.assert_no_violations(context);
    }
}

impl Drop for FaultSession {
    fn drop(&mut self) {
        TRACKER.set(None);
    }
}
