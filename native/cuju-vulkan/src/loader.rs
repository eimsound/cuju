//! Vulkan calls during which the Khronos loader changes or walks its driver and device lists.
//!
//! The loader walks the lists of all instances to find the driver of a `VkDevice`, guarded by another
//! lock than the one held while they change (seen with 1.4.309). So creating or dropping a renderer on
//! one thread can crash another thread that only uses its own instance. Every such call of this crate
//! goes through this module, which lets one run at a time:
//! - changing the lists: creating and destroying instances and devices, and
//!   `vkEnumeratePhysicalDevices`, which unloads drivers without devices;
//! - walking them: `vkGetDeviceProcAddr` and `vkCreateSwapchainKHR`.
//!
//! None of them is made by a frame that keeps its swapchain. The lock is released when each function
//! returns, so it is never held during cleanup after an error or while another one is requested.
//! Vulkan calls the process makes outside this crate are not covered.

use std::sync::{Mutex, MutexGuard, PoisonError};

use ash::prelude::VkResult;
use ash::vk;

static LISTS: Mutex<()> = Mutex::new(());

/// Guards no data of its own, so a panic while holding it leaves nothing inconsistent.
fn lock() -> MutexGuard<'static, ()> {
    LISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether some thread is inside one of the functions below.
#[cfg(test)]
pub(crate) fn is_locked() -> bool {
    matches!(LISTS.try_lock(), Err(std::sync::TryLockError::WouldBlock))
}

pub(crate) unsafe fn create_instance(
    entry: &ash::Entry,
    create_information: &vk::InstanceCreateInfo,
) -> VkResult<ash::Instance> {
    let _lists = lock();
    unsafe { entry.create_instance(create_information, None) }
}

pub(crate) unsafe fn destroy_instance(instance: &ash::Instance) {
    let _lists = lock();
    unsafe { instance.destroy_instance(None) }
}

pub(crate) unsafe fn enumerate_physical_devices(
    instance: &ash::Instance,
) -> VkResult<Vec<vk::PhysicalDevice>> {
    let _lists = lock();
    unsafe { instance.enumerate_physical_devices() }
}

/// Also loads the device functions.
pub(crate) unsafe fn create_device(
    instance: &ash::Instance,
    physical_device: vk::PhysicalDevice,
    create_information: &vk::DeviceCreateInfo,
) -> VkResult<ash::Device> {
    let _lists = lock();
    unsafe { instance.create_device(physical_device, create_information, None) }
}

pub(crate) unsafe fn destroy_device(device: &ash::Device) {
    let _lists = lock();
    unsafe { device.destroy_device(None) }
}

pub(crate) fn load_swapchain_functions(
    instance: &ash::Instance,
    device: &ash::Device,
) -> ash::khr::swapchain::Device {
    let _lists = lock();
    ash::khr::swapchain::Device::new(instance, device)
}

#[cfg(target_os = "android")]
pub(crate) fn load_android_hardware_buffer_functions(
    instance: &ash::Instance,
    device: &ash::Device,
) -> ash::android::external_memory_android_hardware_buffer::Device {
    let _lists = lock();
    ash::android::external_memory_android_hardware_buffer::Device::new(instance, device)
}

pub(crate) unsafe fn create_swapchain(
    functions: &ash::khr::swapchain::Device,
    create_information: &vk::SwapchainCreateInfoKHR,
) -> VkResult<vk::SwapchainKHR> {
    let _lists = lock();
    unsafe { functions.create_swapchain(create_information, None) }
}
