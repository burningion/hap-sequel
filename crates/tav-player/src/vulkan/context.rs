//! Vulkan instance + physical/logical device + graphics queue + gpu-allocator.
//!
//! Picks the first physical device that supports:
//! - a single queue family with GRAPHICS + PRESENT on the given surface
//! - `textureCompressionASTC_LDR`
//! - Vulkan 1.3 `dynamicRendering`
//!
//! Portability enumeration is added automatically on macOS (MoltenVK).

use std::ffi::{c_char, CStr};

use ash::{khr, vk, Device, Entry, Instance};
use gpu_allocator::vulkan::{Allocator, AllocatorCreateDesc};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::error::{PlayerError, PlayerResult};

pub struct VkContext {
    pub entry: Entry,
    pub instance: Instance,
    pub surface_loader: khr::surface::Instance,
    pub surface: vk::SurfaceKHR,
    pub physical_device: vk::PhysicalDevice,
    pub device: Device,
    pub queue: vk::Queue,
    pub queue_family_index: u32,
    pub allocator: Option<Allocator>,
}

impl VkContext {
    pub fn new(
        display_handle: RawDisplayHandle,
        window_handle: RawWindowHandle,
        enable_validation: bool,
    ) -> PlayerResult<Self> {
        let entry = unsafe { Entry::load()? };

        // ---- Instance ----
        let app_name = CStr::from_bytes_with_nul(b"tav-player\0").unwrap();
        let app_info = vk::ApplicationInfo::default()
            .application_name(app_name)
            .application_version(0)
            .engine_name(app_name)
            .engine_version(0)
            .api_version(vk::API_VERSION_1_3);

        #[allow(unused_mut)]
        let mut extension_names =
            ash_window::enumerate_required_extensions(display_handle)?.to_vec();

        #[cfg(target_os = "macos")]
        {
            extension_names.push(khr::portability_enumeration::NAME.as_ptr());
            extension_names.push(ash::khr::get_physical_device_properties2::NAME.as_ptr());
        }

        let validation_layer =
            CStr::from_bytes_with_nul(b"VK_LAYER_KHRONOS_validation\0").unwrap();
        let layer_names: Vec<*const c_char> = if enable_validation {
            let available_layers = unsafe { entry.enumerate_instance_layer_properties()? };
            let has_validation = available_layers.iter().any(|p| {
                let name = unsafe { CStr::from_ptr(p.layer_name.as_ptr()) };
                name == validation_layer
            });
            if has_validation {
                vec![validation_layer.as_ptr()]
            } else {
                eprintln!("warning: VK_LAYER_KHRONOS_validation not available, skipping");
                vec![]
            }
        } else {
            vec![]
        };

        let instance_flags = if cfg!(target_os = "macos") {
            vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR
        } else {
            vk::InstanceCreateFlags::empty()
        };

        let create_info = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_extension_names(&extension_names)
            .enabled_layer_names(&layer_names)
            .flags(instance_flags);

        let instance = unsafe { entry.create_instance(&create_info, None)? };

        // ---- Surface ----
        let surface = unsafe {
            ash_window::create_surface(&entry, &instance, display_handle, window_handle, None)?
        };
        let surface_loader = khr::surface::Instance::new(&entry, &instance);

        // ---- Physical device ----
        let physical_devices = unsafe { instance.enumerate_physical_devices()? };
        let (physical_device, queue_family_index) =
            pick_physical_device(&instance, &surface_loader, surface, &physical_devices)?;

        let device_props = unsafe { instance.get_physical_device_properties(physical_device) };
        let device_name = unsafe { CStr::from_ptr(device_props.device_name.as_ptr()) };
        eprintln!(
            "tav-player: picked device {:?} (api {}.{}.{})",
            device_name,
            vk::api_version_major(device_props.api_version),
            vk::api_version_minor(device_props.api_version),
            vk::api_version_patch(device_props.api_version),
        );

        // ---- Logical device ----
        let queue_priorities = [1.0f32];
        let queue_infos = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family_index)
            .queue_priorities(&queue_priorities)];

        #[allow(unused_mut)]
        let mut device_extensions: Vec<*const c_char> = vec![khr::swapchain::NAME.as_ptr()];
        #[cfg(target_os = "macos")]
        {
            device_extensions.push(khr::portability_subset::NAME.as_ptr());
        }

        let enabled_features = vk::PhysicalDeviceFeatures::default()
            .texture_compression_astc_ldr(true);

        let mut features_1_3 = vk::PhysicalDeviceVulkan13Features::default()
            .dynamic_rendering(true)
            .synchronization2(true);

        let device_create_info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_infos)
            .enabled_extension_names(&device_extensions)
            .enabled_features(&enabled_features)
            .push_next(&mut features_1_3);

        let device = unsafe { instance.create_device(physical_device, &device_create_info, None)? };
        let queue = unsafe { device.get_device_queue(queue_family_index, 0) };

        // ---- Allocator ----
        let allocator = Allocator::new(&AllocatorCreateDesc {
            instance: instance.clone(),
            device: device.clone(),
            physical_device,
            debug_settings: Default::default(),
            buffer_device_address: false,
            allocation_sizes: Default::default(),
        })
        .map_err(|e| PlayerError::Msg(format!("gpu-allocator init: {:?}", e)))?;

        Ok(Self {
            entry,
            instance,
            surface_loader,
            surface,
            physical_device,
            device,
            queue,
            queue_family_index,
            allocator: Some(allocator),
        })
    }
}

fn pick_physical_device(
    instance: &Instance,
    surface_loader: &khr::surface::Instance,
    surface: vk::SurfaceKHR,
    physical_devices: &[vk::PhysicalDevice],
) -> PlayerResult<(vk::PhysicalDevice, u32)> {
    for &pd in physical_devices {
        let features = unsafe { instance.get_physical_device_features(pd) };
        if features.texture_compression_astc_ldr == vk::FALSE {
            continue;
        }

        // Check Vulkan 1.3 dynamic_rendering support.
        let mut vk13 = vk::PhysicalDeviceVulkan13Features::default();
        let mut features2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut vk13);
        unsafe { instance.get_physical_device_features2(pd, &mut features2) };
        if vk13.dynamic_rendering == vk::FALSE {
            continue;
        }

        let queue_families =
            unsafe { instance.get_physical_device_queue_family_properties(pd) };

        for (i, q) in queue_families.iter().enumerate() {
            if !q.queue_flags.contains(vk::QueueFlags::GRAPHICS) {
                continue;
            }
            let present_ok = unsafe {
                surface_loader.get_physical_device_surface_support(pd, i as u32, surface)?
            };
            if present_ok {
                return Ok((pd, i as u32));
            }
        }
    }

    Err(PlayerError::Msg(
        "no Vulkan 1.3 device with ASTC LDR + dynamic_rendering + graphics/present queue found"
            .into(),
    ))
}

impl Drop for VkContext {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            // Drop allocator before device so it releases its allocations.
            self.allocator.take();
            self.device.destroy_device(None);
            self.surface_loader.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}
