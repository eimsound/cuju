//! Replacement Vulkan entry points reporting to the tracker of the current thread.
//!
//! Handles are passed as `u64`, which matches both the dispatchable and the non-dispatchable ABI on
//! 64-bit targets. A requested Wayland surface is replaced by a `VK_EXT_headless_surface` one, so
//! the swapchain path runs without a compositor. Only the first physical device is visible, so every
//! renderer uses the same driver and a failed device query cannot fall back to another device.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::mem::transmute;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use ash::vk::{self, Handle as _, ObjectType};

use super::layouts::{
    barriers, framebuffer_created, recording_began, recording_submitted, render_pass_began,
    render_pass_created, sets_bound, view_created,
};
use super::sync::{acquired, acquiring, presented, queued, retiring};
use super::{
    bound, created, depends_on, destroyed, inject, set_gpu_busy, swapchain_images, view_owner,
    with_tracker,
};
use crate::loader::is_locked;

const _: () = assert!(size_of::<usize>() == size_of::<u64>());

type RawPointer = *const c_void;

static DRIVER: OnceLock<ash::Entry> = OnceLock::new();

/// Driver functions behind the hooks, by name.
static REAL: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// Longest wait for a swapchain image, in nanoseconds: running out of images must fail, not hang.
const ACQUIRE_TIMEOUT: u64 = 5_000_000_000;

/// Records when one of the calls listed in [`crate::loader`] bypasses its lock. Another thread holding
/// the lock can hide that, but not cause a false report.
fn check_loader_lock(name: &str) {
    let listed = matches!(
        name,
        "vkCreateInstance"
            | "vkDestroyInstance"
            | "vkEnumeratePhysicalDevices"
            | "vkCreateDevice"
            | "vkDestroyDevice"
            | "vkGetDeviceProcAddr"
            | "vkCreateSwapchainKHR"
    );
    if listed {
        with_tracker(|tracker| {
            if !is_locked() {
                tracker
                    .violations
                    .push(format!("{name} called without the loader lock"));
            }
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The driver function that the hook `name` is about to call.
fn real(name: &str) -> RawPointer {
    check_loader_lock(name);
    lock(&REAL).as_ref().expect("no driver function loaded")[name] as RawPointer
}

/// Test replacement for `ash::Entry::load`.
pub(crate) unsafe fn load_entry() -> Result<ash::Entry, ash::LoadingError> {
    unsafe {
        let _ = DRIVER.set(ash::Entry::load()?);
        Ok(ash::Entry::from_static_fn(ash::StaticFn {
            get_instance_proc_addr,
        }))
    }
}

/// Whether the loader offers the extension that stands in for `VK_KHR_wayland_surface`.
pub(crate) fn has_headless_surface() -> bool {
    let extensions = unsafe {
        let entry = ash::Entry::load().expect("Vulkan loader");
        entry.enumerate_instance_extension_properties(None)
    };
    extensions
        .expect("instance extensions")
        .iter()
        .any(|extension| extension.extension_name_as_c_str() == Ok(ash::ext::headless_surface::NAME))
}

unsafe extern "system" fn get_instance_proc_addr(
    instance: vk::Instance,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    unsafe {
        let driver = DRIVER.get().expect("driver entry").static_fn();
        let wanted = CStr::from_ptr(name);
        let source = if wanted == c"vkCreateWaylandSurfaceKHR" {
            c"vkCreateHeadlessSurfaceEXT"
        } else {
            wanted
        };
        hooked(wanted, (driver.get_instance_proc_addr)(instance, source.as_ptr()))
    }
}

unsafe extern "system" fn get_device_proc_addr(
    device: vk::Device,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    unsafe {
        let driver: vk::PFN_vkGetDeviceProcAddr = transmute(real("vkGetDeviceProcAddr"));
        hooked(CStr::from_ptr(name), driver(device, name))
    }
}

/// Remembers the driver function and returns its hook, or the function itself if it has none.
unsafe fn hooked(name: &CStr, function: vk::PFN_vkVoidFunction) -> vk::PFN_vkVoidFunction {
    let name = name.to_str().expect("ASCII Vulkan function name");
    let address = function? as RawPointer as usize;
    lock(&REAL)
        .get_or_insert_default()
        .insert(name.to_owned(), address);
    match hook_for(name) {
        Some(hook) => unsafe { transmute::<RawPointer, vk::PFN_vkVoidFunction>(hook) },
        None => function,
    }
}

macro_rules! hooks {
    (
        fallible { $( $fallible_name:ident($($fallible_argument:ident: $fallible_type:ty),*) $fallible_after:block )* }
        infallible { $( $infallible_name:ident($($infallible_argument:ident: $infallible_type:ty),*) $(-> $infallible_return:ty)? $infallible_before:block )* }
        destroying { $( $destroy_name:ident($destroy_type:ident) )* }
    ) => {
        $(
            #[allow(non_snake_case)]
            unsafe extern "system" fn $fallible_name($($fallible_argument: $fallible_type),*) -> vk::Result {
                unsafe {
                    if let Some(code) = inject(stringify!($fallible_name)) {
                        return code;
                    }
                    let driver: unsafe extern "system" fn($($fallible_type),*) -> vk::Result =
                        transmute(real(stringify!($fallible_name)));
                    let result = driver($($fallible_argument),*);
                    if result == vk::Result::SUCCESS {
                        $fallible_after
                    }
                    result
                }
            }
        )*
        $(
            #[allow(non_snake_case)]
            unsafe extern "system" fn $infallible_name($($infallible_argument: $infallible_type),*) $(-> $infallible_return)? {
                unsafe {
                    $infallible_before
                    let driver: unsafe extern "system" fn($($infallible_type),*) $(-> $infallible_return)? =
                        transmute(real(stringify!($infallible_name)));
                    driver($($infallible_argument),*)
                }
            }
        )*
        $(
            /// A double free is recorded but not forwarded, as it may crash the driver.
            #[allow(non_snake_case)]
            unsafe extern "system" fn $destroy_name(owner: u64, raw: u64, allocator: RawPointer) {
                unsafe {
                    if destroyed(ObjectType::$destroy_type, raw) {
                        let driver: unsafe extern "system" fn(u64, u64, RawPointer) =
                            transmute(real(stringify!($destroy_name)));
                        driver(owner, raw, allocator)
                    }
                }
            }
        )*
        fn hook_for(name: &str) -> Option<RawPointer> {
            match name {
                $( stringify!($destroy_name) => Some($destroy_name as RawPointer), )*
                $( stringify!($fallible_name) => Some($fallible_name as RawPointer), )*
                $( stringify!($infallible_name) => Some($infallible_name as RawPointer), )*
                "vkGetImageMemoryRequirements" => Some(vkGetImageMemoryRequirements as RawPointer),
                "vkGetBufferMemoryRequirements" => Some(vkGetBufferMemoryRequirements as RawPointer),
                "vkGetDeviceProcAddr" => Some(get_device_proc_addr as RawPointer),
                "vkCreateInstance" => Some(vkCreateInstance as RawPointer),
                "vkEnumeratePhysicalDevices" => Some(vkEnumeratePhysicalDevices as RawPointer),
                "vkCreateSwapchainKHR" => Some(vkCreateSwapchainKHR as RawPointer),
                "vkAcquireNextImageKHR" => Some(vkAcquireNextImageKHR as RawPointer),
                "vkQueuePresentKHR" => Some(vkQueuePresentKHR as RawPointer),
                "vkCreateWaylandSurfaceKHR" => Some(vkCreateWaylandSurfaceKHR as RawPointer),
                _ => None,
            }
        }
    };
}

hooks! {
    fallible {
        // Instance level
        vkEnumerateDeviceExtensionProperties(physical_device: u64, layer: RawPointer, count: *mut u32, output: RawPointer) {}
        vkGetPhysicalDeviceSurfaceSupportKHR(physical_device: u64, family: u32, surface: u64, output: *mut u32) {}
        vkGetPhysicalDeviceSurfaceCapabilitiesKHR(physical_device: u64, surface: u64, output: RawPointer) {}
        vkGetPhysicalDeviceSurfaceFormatsKHR(physical_device: u64, surface: u64, count: *mut u32, output: RawPointer) {}
        vkCreateDevice(physical_device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::DEVICE, *output, live_instances());
        }

        // Objects owned by the device
        vkCreateImage(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::IMAGE, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateBuffer(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::BUFFER, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkAllocateMemory(device: u64, allocate_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::DEVICE_MEMORY, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateImageView(
            device: u64, create_information: *const vk::ImageViewCreateInfo<'static>, allocator: RawPointer, output: *mut u64
        ) {
            let image = view_owner((*create_information).image.as_raw());
            created(ObjectType::IMAGE_VIEW, *output, vec![(ObjectType::DEVICE, device), image]);
            view_created(*output, &*create_information);
        }
        vkCreateFramebuffer(
            device: u64, create_information: *const vk::FramebufferCreateInfo<'static>, allocator: RawPointer, output: *mut u64
        ) {
            let views = std::slice::from_raw_parts(
                (*create_information).p_attachments,
                (*create_information).attachment_count as usize,
            );
            let mut owners = vec![(ObjectType::DEVICE, device)];
            owners.extend(views.iter().map(|view| (ObjectType::IMAGE_VIEW, view.as_raw())));
            created(ObjectType::FRAMEBUFFER, *output, owners);
            framebuffer_created(*output, views);
        }
        vkCreateRenderPass(
            device: u64, create_information: *const vk::RenderPassCreateInfo<'static>, allocator: RawPointer, output: *mut u64
        ) {
            created(ObjectType::RENDER_PASS, *output, vec![(ObjectType::DEVICE, device)]);
            let attachments = std::slice::from_raw_parts(
                (*create_information).p_attachments,
                (*create_information).attachment_count as usize,
            );
            render_pass_created(*output, attachments);
        }
        vkCreateShaderModule(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::SHADER_MODULE, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateSampler(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::SAMPLER, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateDescriptorSetLayout(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::DESCRIPTOR_SET_LAYOUT, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreatePipelineLayout(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::PIPELINE_LAYOUT, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateGraphicsPipelines(
            device: u64, cache: u64, count: u32, create_information_list: RawPointer, allocator: RawPointer, output: *mut u64
        ) {
            for &pipeline in std::slice::from_raw_parts(output, count as usize) {
                created(ObjectType::PIPELINE, pipeline, vec![(ObjectType::DEVICE, device)]);
            }
        }
        vkCreateCommandPool(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::COMMAND_POOL, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateDescriptorPool(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::DESCRIPTOR_POOL, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateFence(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::FENCE, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkCreateSemaphore(device: u64, create_information: RawPointer, allocator: RawPointer, output: *mut u64) {
            created(ObjectType::SEMAPHORE, *output, vec![(ObjectType::DEVICE, device)]);
        }
        vkAllocateCommandBuffers(
            device: u64, allocate_information: *const vk::CommandBufferAllocateInfo<'static>, output: *mut u64
        ) {
            let pool = (ObjectType::COMMAND_POOL, (*allocate_information).command_pool.as_raw());
            for &command_buffer in std::slice::from_raw_parts(output, (*allocate_information).command_buffer_count as usize) {
                created(ObjectType::COMMAND_BUFFER, command_buffer, vec![(ObjectType::DEVICE, device), pool]);
            }
        }
        vkAllocateDescriptorSets(
            device: u64, allocate_information: *const vk::DescriptorSetAllocateInfo<'static>, output: *mut u64
        ) {
            let pool = (ObjectType::DESCRIPTOR_POOL, (*allocate_information).descriptor_pool.as_raw());
            for &set in std::slice::from_raw_parts(output, (*allocate_information).descriptor_set_count as usize) {
                created(ObjectType::DESCRIPTOR_SET, set, vec![(ObjectType::DEVICE, device), pool]);
            }
        }

        // Fallible steps between creations
        vkBindImageMemory(_device: u64, image: u64, memory: u64, _offset: u64) {
            depends_on((ObjectType::IMAGE, image), (ObjectType::DEVICE_MEMORY, memory));
        }
        vkBindBufferMemory(_device: u64, buffer: u64, memory: u64, _offset: u64) {
            depends_on((ObjectType::BUFFER, buffer), (ObjectType::DEVICE_MEMORY, memory));
        }
        vkMapMemory(device: u64, memory: u64, offset: u64, size: u64, flags: u32, output: RawPointer) {}
        vkGetSwapchainImagesKHR(device: u64, swapchain: u64, count: *mut u32, output: *mut u64) {
            if !output.is_null() {
                swapchain_images(swapchain, std::slice::from_raw_parts(output, *count as usize));
            }
        }
        vkResetCommandBuffer(command_buffer: u64, flags: u32) {}
        vkBeginCommandBuffer(command_buffer: u64, begin_information: RawPointer) { recording_began(); }
        vkEndCommandBuffer(command_buffer: u64) {}
        vkResetFences(device: u64, count: u32, fences: RawPointer) {}
        vkQueueSubmit(
            queue: u64, count: u32, submits: *const vk::SubmitInfo<'static>, fence: u64
        ) {
            set_gpu_busy(true);
            recording_submitted();
            for submit in std::slice::from_raw_parts(submits, count as usize) {
                queued(
                    raw_handles(submit.p_wait_semaphores, submit.wait_semaphore_count),
                    raw_handles(submit.p_signal_semaphores, submit.signal_semaphore_count),
                );
            }
        }
        vkWaitForFences(device: u64, count: u32, fences: RawPointer, all: u32, timeout: u64) {
            set_gpu_busy(false);
        }
        vkDeviceWaitIdle(device: u64) { set_gpu_busy(false); }
    }
    infallible {
        vkDestroyInstance(instance: u64, allocator: RawPointer) { destroyed(ObjectType::INSTANCE, instance); }
        vkDestroyDevice(device: u64, allocator: RawPointer) { destroyed(ObjectType::DEVICE, device); }
        vkFreeDescriptorSets(device: u64, pool: u64, count: u32, sets: *const u64) -> vk::Result {
            for &set in std::slice::from_raw_parts(sets, count as usize) {
                destroyed(ObjectType::DESCRIPTOR_SET, set);
            }
        }
        vkCmdPipelineBarrier(
            command_buffer: u64, source_stage: u32, destination_stage: u32, flags: u32,
            memory_count: u32, memory: RawPointer, buffer_count: u32, buffers: RawPointer,
            image_count: u32, images: *const vk::ImageMemoryBarrier<'static>
        ) {
            barriers(std::slice::from_raw_parts(images, image_count as usize));
        }
        vkCmdBeginRenderPass(
            command_buffer: u64, begin_information: *const vk::RenderPassBeginInfo<'static>, contents: i32
        ) {
            render_pass_began(
                (*begin_information).render_pass.as_raw(),
                (*begin_information).framebuffer.as_raw(),
            );
        }
        vkCmdBindDescriptorSets(
            command_buffer: u64, bind_point: i32, layout: u64, first: u32, count: u32, sets: *const u64,
            offset_count: u32, offsets: RawPointer
        ) {
            sets_bound(std::slice::from_raw_parts(sets, count as usize));
        }
        vkUpdateDescriptorSets(
            device: u64, count: u32, writes: *const vk::WriteDescriptorSet<'static>,
            copy_count: u32, copies: RawPointer
        ) {
            for write in std::slice::from_raw_parts(writes, count as usize) {
                let resource = if write.p_buffer_info.is_null() {
                    (ObjectType::IMAGE_VIEW, (*write.p_image_info).image_view.as_raw())
                } else {
                    (ObjectType::BUFFER, (*write.p_buffer_info).buffer.as_raw())
                };
                bound(write.dst_set.as_raw(), write.dst_binding, resource);
            }
        }
    }
    destroying {
        vkDestroySurfaceKHR(SURFACE_KHR)
        vkDestroySwapchainKHR(SWAPCHAIN_KHR)
        vkDestroyImage(IMAGE)
        vkDestroyBuffer(BUFFER)
        vkFreeMemory(DEVICE_MEMORY)
        vkDestroyImageView(IMAGE_VIEW)
        vkDestroyFramebuffer(FRAMEBUFFER)
        vkDestroyRenderPass(RENDER_PASS)
        vkDestroyShaderModule(SHADER_MODULE)
        vkDestroySampler(SAMPLER)
        vkDestroyDescriptorSetLayout(DESCRIPTOR_SET_LAYOUT)
        vkDestroyPipelineLayout(PIPELINE_LAYOUT)
        vkDestroyPipeline(PIPELINE)
        vkDestroyCommandPool(COMMAND_POOL)
        vkDestroyDescriptorPool(DESCRIPTOR_POOL)
        vkDestroyFence(FENCE)
        vkDestroySemaphore(SEMAPHORE)
    }
}

/// Non-dispatchable handles as raw values.
unsafe fn raw_handles<'a, T>(handles: *const T, count: u32) -> &'a [u64] {
    const { assert!(size_of::<T>() == size_of::<u64>()) };
    if count == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(handles.cast(), count as usize) }
}

/// Retires the old swapchain even when the creation fails, as Vulkan does.
#[allow(non_snake_case)]
unsafe extern "system" fn vkCreateSwapchainKHR(
    device: u64,
    create_information: *const vk::SwapchainCreateInfoKHR<'static>,
    allocator: RawPointer,
    output: *mut u64,
) -> vk::Result {
    unsafe {
        retiring((*create_information).old_swapchain.as_raw());
        if let Some(code) = inject("vkCreateSwapchainKHR") {
            return code;
        }
        let driver: unsafe extern "system" fn(u64, RawPointer, RawPointer, *mut u64) -> vk::Result =
            transmute(real("vkCreateSwapchainKHR"));
        let result = driver(device, create_information.cast(), allocator, output);
        if result == vk::Result::SUCCESS {
            let surface = (ObjectType::SURFACE_KHR, (*create_information).surface.as_raw());
            created(
                ObjectType::SWAPCHAIN_KHR,
                *output,
                vec![(ObjectType::DEVICE, device), surface],
            );
        }
        result
    }
}

/// `VK_SUBOPTIMAL_KHR` is a success code, so injecting it still acquires an image.
#[allow(non_snake_case)]
unsafe extern "system" fn vkAcquireNextImageKHR(
    device: u64,
    swapchain: u64,
    timeout: u64,
    semaphore: u64,
    fence: u64,
    output: *mut u32,
) -> vk::Result {
    unsafe {
        let injected = inject("vkAcquireNextImageKHR");
        if let Some(code) = injected
            && code != vk::Result::SUBOPTIMAL_KHR
        {
            return code;
        }
        acquiring(swapchain, semaphore);
        let driver: unsafe extern "system" fn(u64, u64, u64, u64, u64, *mut u32) -> vk::Result =
            transmute(real("vkAcquireNextImageKHR"));
        let timeout = timeout.min(ACQUIRE_TIMEOUT);
        let result = driver(device, swapchain, timeout, semaphore, fence, output);
        if matches!(result, vk::Result::SUCCESS | vk::Result::SUBOPTIMAL_KHR) {
            acquired(swapchain, semaphore, *output);
            return injected.unwrap_or(result);
        }
        result
    }
}

/// Whether a presentation with this result still waits for its semaphores and releases its image.
fn releases_image(result: vk::Result) -> bool {
    matches!(
        result,
        vk::Result::SUCCESS
            | vk::Result::SUBOPTIMAL_KHR
            | vk::Result::ERROR_OUT_OF_DATE_KHR
            | vk::Result::ERROR_SURFACE_LOST_KHR
    )
}

/// An injected result that releases the image replaces the one of a real presentation, so the driver
/// releases it as well.
#[allow(non_snake_case)]
unsafe extern "system" fn vkQueuePresentKHR(
    queue: u64,
    present_information: *const vk::PresentInfoKHR<'static>,
) -> vk::Result {
    unsafe {
        let injected = inject("vkQueuePresentKHR");
        if let Some(code) = injected
            && !releases_image(code)
        {
            return code;
        }
        let driver: unsafe extern "system" fn(u64, RawPointer) -> vk::Result =
            transmute(real("vkQueuePresentKHR"));
        let result = driver(queue, present_information.cast());
        if !releases_image(result) {
            return result;
        }
        let present_information = &*present_information;
        queued(
            raw_handles(
                present_information.p_wait_semaphores,
                present_information.wait_semaphore_count,
            ),
            &[],
        );
        presented(
            (*present_information.p_swapchains).as_raw(),
            *present_information.p_image_indices,
        );
        injected.unwrap_or(result)
    }
}

/// Owners of a new device; a session creates at most one renderer at a time.
fn live_instances() -> Vec<super::Handle> {
    with_tracker(|tracker| {
        tracker
            .live
            .keys()
            .copied()
            .filter(|(object_type, _)| *object_type == ObjectType::INSTANCE)
            .collect()
    })
}

/// Reports at most the first device.
#[allow(non_snake_case)]
unsafe extern "system" fn vkEnumeratePhysicalDevices(
    instance: u64,
    count: *mut u32,
    output: *mut u64,
) -> vk::Result {
    unsafe {
        if let Some(code) = inject("vkEnumeratePhysicalDevices") {
            return code;
        }
        let driver: unsafe extern "system" fn(u64, *mut u32, *mut u64) -> vk::Result =
            transmute(real("vkEnumeratePhysicalDevices"));
        if !output.is_null() {
            *count = (*count).min(1);
        }
        let result = driver(instance, count, output);
        *count = (*count).min(1);
        if result == vk::Result::INCOMPLETE { vk::Result::SUCCESS } else { result }
    }
}

/// Creates the instance with `VK_EXT_headless_surface` in place of `VK_KHR_wayland_surface`.
#[allow(non_snake_case)]
unsafe extern "system" fn vkCreateInstance(
    create_information: *const vk::InstanceCreateInfo<'static>,
    allocator: RawPointer,
    output: *mut u64,
) -> vk::Result {
    unsafe {
        if let Some(code) = inject("vkCreateInstance") {
            return code;
        }
        let mut create_information = *create_information;
        let mut names: Vec<*const c_char> = (0..create_information.enabled_extension_count as usize)
            .map(|i| *create_information.pp_enabled_extension_names.add(i))
            .collect();
        for name in &mut names {
            if CStr::from_ptr(*name) == ash::khr::wayland_surface::NAME {
                *name = ash::ext::headless_surface::NAME.as_ptr();
            }
        }
        create_information.pp_enabled_extension_names = names.as_ptr();
        let driver: unsafe extern "system" fn(RawPointer, RawPointer, *mut u64) -> vk::Result =
            transmute(real("vkCreateInstance"));
        let result = driver((&raw const create_information).cast(), allocator, output);
        if result == vk::Result::SUCCESS {
            created(ObjectType::INSTANCE, *output, Vec::new());
        }
        result
    }
}

/// Creates a headless surface; `real` already resolves to `vkCreateHeadlessSurfaceEXT`.
#[allow(non_snake_case)]
unsafe extern "system" fn vkCreateWaylandSurfaceKHR(
    instance: u64,
    _create_information: RawPointer,
    allocator: RawPointer,
    output: *mut u64,
) -> vk::Result {
    unsafe {
        if let Some(code) = inject("vkCreateWaylandSurfaceKHR") {
            return code;
        }
        let create_information = vk::HeadlessSurfaceCreateInfoEXT::default();
        let driver: unsafe extern "system" fn(u64, RawPointer, RawPointer, *mut u64) -> vk::Result =
            transmute(real("vkCreateWaylandSurfaceKHR"));
        let result = driver(
            instance,
            (&raw const create_information).cast(),
            allocator,
            output,
        );
        if result == vk::Result::SUCCESS {
            created(
                ObjectType::SURFACE_KHR,
                *output,
                vec![(ObjectType::INSTANCE, instance)],
            );
        }
        result
    }
}

/// An injected failure reports requirements that no memory type satisfies.
unsafe fn memory_requirements(
    name: &'static str,
    device: u64,
    object: u64,
    output: *mut vk::MemoryRequirements,
) {
    unsafe {
        let driver: unsafe extern "system" fn(u64, u64, *mut vk::MemoryRequirements) =
            transmute(real(name));
        driver(device, object, output);
        if inject(name).is_some() {
            (*output).memory_type_bits = 0;
        }
    }
}

#[allow(non_snake_case)]
unsafe extern "system" fn vkGetImageMemoryRequirements(
    device: u64,
    image: u64,
    output: *mut vk::MemoryRequirements,
) {
    unsafe { memory_requirements("vkGetImageMemoryRequirements", device, image, output) }
}

#[allow(non_snake_case)]
unsafe extern "system" fn vkGetBufferMemoryRequirements(
    device: u64,
    buffer: u64,
    output: *mut vk::MemoryRequirements,
) {
    unsafe { memory_requirements("vkGetBufferMemoryRequirements", device, buffer, output) }
}
