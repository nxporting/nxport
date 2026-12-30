// The Vulkan instance and device, memory, and one-shot command buffers.

use std::ffi::CStr;

use ash::vk;

pub struct Dev {
    /// Window output (the platform's surface extension, VK_KHR_swapchain), where the implementation has it.
    pub surfaces: Option<Surfaces>,
    pub _entry: ash::Entry,
    pub instance: ash::Instance,
    pub pdev: vk::PhysicalDevice,
    pub device: ash::Device,
    pub queue: vk::Queue,
    pub family: u32,
    pub mem: vk::PhysicalDeviceMemoryProperties,
    pub limits: vk::PhysicalDeviceLimits,
    /// VK_EXT_calibrated_timestamps: the queue's timestamps on the host clock.
    pub(super) gpu_clock: Option<super::gpu_clock::Calibration>,
    pub name: String,
    /// VK_EXT_external_memory_host: guest memory pools are GPU buffers in place.
    pub host_memory: Option<(ash::ext::external_memory_host::Device, u64)>,
    /// VK_EXT_depth_clip_control: NVN's -1..1 depth range without shader changes.
    pub depth_clip_control: bool,
    /// VK_EXT_provoking_vertex: a primitive's flat inputs come from its last vertex, as on the console (Vulkan's own rule
    /// is the first).
    pub last_vertex_provokes: bool,
    /// robustBufferAccess2: vertex fetches past a bound range read zero, as NVN's do.
    pub zero_past_vertices: bool,
    /// Largest allocation the device makes.
    pub max_allocation: u64,
    /// The wideLines feature: line widths other than 1 (set per draw; MoltenVK has none).
    pub wide_lines: bool,
    /// VK_EXT_custom_border_color for any format: how many samplers may have a border color that is not one of Vulkan's
    /// three (0 without it).
    pub custom_borders: u32,
    /// VK_EXT_image_2d_view_of_3d with sampling: a shader declaring a 2D texture where the game binds a 3D one samples a
    /// slice through a 2D view (3D images are then made 2D_VIEW_COMPATIBLE). Without it only portability implementations
    /// (MoltenVK's imageView2DOn3DImage) allow such views.
    pub view_2d_of_3d: bool,
    pub validation: bool,
    pub cmd_pool: vk::CommandPool,
    /// Alignment vertex strides and attribute offsets need, and whether attributes may read past their stride: Metal-based
    /// implementations (MoltenVK) need 4 and no; desktop drivers neither (1, yes).
    pub vertex_align: u32,
    pub beyond_stride: bool,
    /// Whether vertex attributes of 10, 10, 10 and 2 bit integers can be fetched, unsigned and signed.
    pub packed_vertex_integers: [bool; 2],
    /// Apple GPUs (MoltenVK): discarding fragment stages write their depth (sass2spv::accessor::Host::discard_writes_depth).
    pub discard_writes_depth: bool,
    /// Tile-based GPUs (MoltenVK): a draw may sample an attachment of its own pass begun after the last texture barrier:
    /// memory holds the pass-start contents until each tile is stored, what NVN's barrier gives the pixel being shaded.
    /// Elsewhere such draws read a copy taken after the barrier.
    pub feedback_in_place: bool,
    /// Fragment inputs must be written by the vertex stage (Metal links them; MoltenVK): unwritten ones are translated
    /// as zero.
    pub link_varyings: bool,
    /// Primitive restart follows Metal's rules (MoltenVK): strips only, compared after adding the base vertex.
    pub metal_restart: bool,
    /// vkCmdDrawIndirectCount (multi-draws with a count in GPU memory).
    pub draw_indirect_count: bool,
    /// Logic operations and the depth bounds test (device features).
    pub logic_op: bool,
    pub depth_bounds: bool,
    pub multi_viewport: bool,
    /// Fewest swapchain images: 3 on MoltenVK, whose image is acquirable again once its present's command buffer completes
    /// but whose drawable is let go only once on screen: with 2 images and its own submit thread an image comes back
    /// still holding a presented drawable ("addPresentedHandler cannot be called after drawable has been presented"),
    /// and its present handler crashes. Elsewhere 2.
    pub min_swapchain_images: u32,
    /// Occlusion queries count samples exactly (else only zero / nonzero).
    pub precise_occlusion: bool,
    /// What shader translation may use on this device.
    pub shader_host: sass2spv::accessor::Host,
    /// VK_KHR_push_descriptor: draws whose stages fit bind their resources in the command buffer (MoltenVK then binds them
    /// directly: its Metal argument buffers for descriptor sets cost about a microsecond of GPU time per draw).
    pub push: Option<PushDescriptors>,
    /// VK_KHR_push_descriptor where the device has it, whether or not draws use it: the backend's own compute work
    /// (vulkan/astc.rs) binds with it.
    pub push_ext: Option<ash::khr::push_descriptor::Device>,
    /// VK_EXT_device_fault: what the driver knows about a lost device (report_lost).
    pub fault: Option<ash::ext::device_fault::Device>,
    /// VK_NV_device_diagnostic_checkpoints, with --gpu-checkpoints: markers before each command (checkpoint).
    pub checkpoints: Option<ash::nv::device_diagnostic_checkpoints::Device>,
    /// --gpu-checkpoints-each: checkpoint_each marks every command and draw too.
    pub checkpoints_each: bool,
    /// A discrete GPU (its own memory): device-local memory the CPU maps is the BAR window over PCIe, slow to read.
    /// False for unified memory (Apple GPUs through MoltenVK, integrated GPUs).
    pub discrete: bool,
    /// graphics.vk_bindless_textures where the device has descriptor indexing (not portability implementations: macOS
    /// draws through Metal): the global texture set (vulkan/bindless.rs).
    pub bindless: Option<super::bindless::Global>,
    /// Shader stages a pipeline may require to run 32 lanes wide (VK_EXT_subgroup_size_control, core in 1.3): those whose
    /// shaders use subgroup operations are (shader.rs Module::stage). Empty where the device cannot.
    pub subgroup_32: vk::ShaderStageFlags,
}

/// The most recent checkpoints (Dev::checkpoint): marker, what follows it and its numbers.
static CHECKPOINTS: std::sync::Mutex<std::collections::VecDeque<(u64, &str, [u64; 4])>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
const CHECKPOINTS_KEPT: usize = 1 << 16;

/// What report_lost asks the driver: the device's fault and checkpoint functions and its queue (kept apart from Dev, so
/// any thread that sees the device lost can report it).
struct Reporter {
    fault: Option<ash::ext::device_fault::Device>,
    checkpoints: Option<ash::nv::device_diagnostic_checkpoints::Device>,
    queue: vk::Queue,
}
static REPORTER: std::sync::OnceLock<Reporter> = std::sync::OnceLock::new();

/// Reports a lost device, once, from whichever thread saw it first: the driver's fault report (VK_EXT_device_fault:
/// the faulting GPU addresses and the vendor's codes), the work the GPU had begun but not finished (from the
/// checkpoints), and the vendor's binary crash data, written to the game's data directory (gpu-faults/) for the
/// vendor's tools. `what` says where the loss was seen.
pub(super) fn report_lost(what: &str) {
    static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if REPORTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let frame = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed);
    println!("[vulkan] DEVICE LOST at presented frame {frame} ({what})");
    let Some(r) = REPORTER.get() else { return };
    unsafe {
        if let Some(f) = &r.fault {
            let get = f.fp().get_device_fault_info_ext;
            let mut counts = vk::DeviceFaultCountsEXT::default();
            if get(f.device(), &mut counts, std::ptr::null_mut()) == vk::Result::SUCCESS {
                let mut addresses = vec![vk::DeviceFaultAddressInfoEXT::default(); counts.address_info_count as usize];
                let mut vendor = vec![vk::DeviceFaultVendorInfoEXT::default(); counts.vendor_info_count as usize];
                let mut binary = vec![0u8; counts.vendor_binary_size as usize];
                let mut info = vk::DeviceFaultInfoEXT {
                    p_address_infos: addresses.as_mut_ptr(),
                    p_vendor_infos: vendor.as_mut_ptr(),
                    p_vendor_binary_data: if binary.is_empty() { std::ptr::null_mut() } else { binary.as_mut_ptr().cast() },
                    ..Default::default()
                };
                let res = get(f.device(), &mut counts, &mut info);
                let text = |c: &[std::ffi::c_char]| CStr::from_ptr(c.as_ptr()).to_string_lossy().into_owned();
                println!("[vulkan] device fault ({res:?}): {}", text(&info.description));
                for a in &addresses[..(counts.address_info_count as usize).min(addresses.len())] {
                    println!("[vulkan]   {:?} at {:#x} (within {:#x})", a.address_type, a.reported_address, a.address_precision);
                }
                for v in &vendor[..(counts.vendor_info_count as usize).min(vendor.len())] {
                    println!("[vulkan]   {}: code {:#x}, data {:#x}", text(&v.description), v.vendor_fault_code, v.vendor_fault_data);
                }
                binary.truncate(counts.vendor_binary_size as usize);
                if !binary.is_empty() {
                    if let Some(dir) = crate::profile::data_subdir("gpu-faults") {
                        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                        let path = dir.join(format!("fault_{secs}_frame{frame}.bin"));
                        match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, &binary)) {
                            Ok(()) => println!("[vulkan]   vendor crash data ({} bytes) written to {}", binary.len(), path.display()),
                            Err(e) => println!("[vulkan]   vendor crash data not written: {e}"),
                        }
                    }
                }
            } else {
                println!("[vulkan] device fault: the driver gives no report");
            }
        }
        if let Some(c) = &r.checkpoints {
            let get = c.fp().get_queue_checkpoint_data_nv;
            let mut n = 0u32;
            get(r.queue, &mut n, std::ptr::null_mut());
            let mut data = vec![vk::CheckpointDataNV::default(); n as usize];
            get(r.queue, &mut n, data.as_mut_ptr());
            let markers: Vec<u64> = data[..n as usize].iter().map(|d| d.p_checkpoint_marker as u64).collect();
            for (d, marker) in data.iter().zip(&markers) {
                println!("[vulkan]   last checkpoint at {:?}: {marker:#x}", d.stage);
            }
            // What the GPU had begun but not finished: from the oldest stage's checkpoint to the newest's.
            if let (Some(&lo), Some(&hi)) = (markers.iter().min(), markers.iter().max()) {
                for (m, what, args) in CHECKPOINTS.lock().unwrap().iter().filter(|(m, ..)| (lo..=hi).contains(m)) {
                    println!("[vulkan]     {m:#x} {what} {:#x} {:#x} {:#x} {:#x}", args[0], args[1], args[2], args[3]);
                }
            }
        }
    }
}

pub struct Surfaces {
    pub surface: ash::khr::surface::Instance,
    #[cfg(target_vendor = "apple")]
    pub metal: ash::ext::metal_surface::Instance,
    #[cfg(windows)]
    pub win32: ash::khr::win32_surface::Instance,
    pub swapchain: ash::khr::swapchain::Device,
}

/// The extension that makes surfaces on the host's windows (vulkan/window.rs): on the CAMetalLayer of Apple hosts, on the
/// HWND of Windows (host/display/sdl.rs).
#[cfg(target_vendor = "apple")]
const PLATFORM_SURFACE: &CStr = ash::ext::metal_surface::NAME;
#[cfg(windows)]
const PLATFORM_SURFACE: &CStr = ash::khr::win32_surface::NAME;

pub struct PushDescriptors {
    pub ext: ash::khr::push_descriptor::Device,
    /// Descriptors in one push set; per-stage samplers and buffers (vertex streams included) a push set may use.
    pub max: u32,
    pub samplers: u32,
    pub buffers: u32,
}

fn has(exts: &[vk::ExtensionProperties], name: &CStr) -> bool {
    exts.iter().any(|e| e.extension_name_as_c_str().ok() == Some(name))
}

unsafe extern "system" fn debug_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _ty: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user: *mut std::ffi::c_void,
) -> vk::Bool32 {
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) && !data.is_null() {
        let msg = (*data).message_as_c_str().map(|m| m.to_string_lossy().into_owned()).unwrap_or_default();
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 200 {
            println!("[vulkan] validation: {msg}");
        }
    }
    vk::FALSE
}

impl Dev {
    pub fn new(validation: bool) -> Result<Dev, String> {
        unsafe {
            // The system's loader, else where macOS package managers put it.
            let entry = match ash::Entry::load() {
                Ok(e) => e,
                Err(first) => ["/opt/homebrew/lib/libvulkan.1.dylib", "/usr/local/lib/libvulkan.1.dylib"]
                    .iter()
                    .find_map(|p| ash::Entry::load_from(p).ok())
                    .ok_or_else(|| format!("no Vulkan loader: {first}"))?,
            };
            let inst_exts = entry.enumerate_instance_extension_properties(None).map_err(|e| e.to_string())?;
            let mut exts: Vec<*const i8> = Vec::new();
            let mut flags = vk::InstanceCreateFlags::empty();
            if has(&inst_exts, ash::khr::portability_enumeration::NAME) {
                exts.push(ash::khr::portability_enumeration::NAME.as_ptr());
                flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
            }
            // Window output: a surface on the window's CAMetalLayer or HWND (vulkan/window.rs).
            let platform_surface = has(&inst_exts, ash::khr::surface::NAME) && has(&inst_exts, PLATFORM_SURFACE);
            if platform_surface {
                exts.push(ash::khr::surface::NAME.as_ptr());
                exts.push(PLATFORM_SURFACE.as_ptr());
            }
            let validation = validation && has(&inst_exts, ash::ext::debug_utils::NAME);
            let layer = c"VK_LAYER_KHRONOS_validation";
            let layers_available = entry.enumerate_instance_layer_properties().unwrap_or_default();
            let installed = layers_available.iter().any(|l| l.layer_name_as_c_str().ok() == Some(layer));
            if validation && !installed {
                println!("[!] Vulkan: --validate: VK_LAYER_KHRONOS_validation is not installed (the Vulkan SDK has it); running without it");
            }
            let validation = validation && installed;
            let mut layers = Vec::new();
            if validation {
                exts.push(ash::ext::debug_utils::NAME.as_ptr());
                layers.push(layer.as_ptr());
            }
            let app = vk::ApplicationInfo::default().application_name(c"nxport").api_version(vk::API_VERSION_1_3);
            // Validation includes synchronization validation (hazards between commands).
            let enables = [vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION];
            let mut vf = vk::ValidationFeaturesEXT::default().enabled_validation_features(&enables);
            // MoltenVK: shaders compiled without fast math (guest shaders rely on inf / NaN; with fast math TotK's
            // frames come out black on the Metal path).
            let layer_settings_ext = c"VK_EXT_layer_settings";
            let layer_settings = has(&inst_exts, layer_settings_ext);
            if layer_settings {
                exts.push(layer_settings_ext.as_ptr());
            }
            // MoltenVK: vkQueueSubmit encodes the Metal commands on its own thread instead of the caller's (the
            // Presentation Thread records the next commands meanwhile).
            // Descriptor sets bound directly instead of through Metal argument buffers, which cost GPU time per draw
            // (a large share of the frame); stages needing more than Metal's 16 samplers then use a sampler table
            // (Host::sampler_slots).
            let off: i32 = 0;
            let sync_submits = crate::settings::get().debug.mvk_sync_submits;
            let settings: Vec<vk::LayerSettingEXT> = [
                c"MVK_CONFIG_FAST_MATH_ENABLED",
                c"FAST_MATH_ENABLED",
                c"MVK_CONFIG_SYNCHRONOUS_QUEUE_SUBMITS",
                c"SYNCHRONOUS_QUEUE_SUBMITS",
                c"MVK_CONFIG_USE_METAL_ARGUMENT_BUFFERS",
                c"USE_METAL_ARGUMENT_BUFFERS",
            ]
            .iter()
            .filter(|name| !(sync_submits && name.to_bytes().ends_with(b"SYNCHRONOUS_QUEUE_SUBMITS")))
            .map(|name| vk::LayerSettingEXT {
                p_layer_name: c"MoltenVK".as_ptr(),
                p_setting_name: name.as_ptr(),
                ty: vk::LayerSettingTypeEXT::INT32,
                value_count: 1,
                p_values: &off as *const i32 as *const std::ffi::c_void,
                ..Default::default()
            })
            .collect();
            let mut lsi = vk::LayerSettingsCreateInfoEXT { setting_count: settings.len() as u32, p_settings: settings.as_ptr(), ..Default::default() };
            let mut ici = vk::InstanceCreateInfo::default()
                .application_info(&app)
                .enabled_extension_names(&exts)
                .enabled_layer_names(&layers)
                .flags(flags);
            if validation {
                ici = ici.push_next(&mut vf);
            }
            if layer_settings {
                ici = ici.push_next(&mut lsi);
            }
            let instance = entry
                .create_instance(&ici, None)
                .map_err(|e| format!("vkCreateInstance: {e}"))?;
            if validation {
                let du = ash::ext::debug_utils::Instance::new(&entry, &instance);
                let _ = du.create_debug_utils_messenger(
                    &vk::DebugUtilsMessengerCreateInfoEXT::default()
                        .message_severity(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING)
                        .message_type(vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION | vk::DebugUtilsMessageTypeFlagsEXT::GENERAL)
                        .pfn_user_callback(Some(debug_callback)),
                    None,
                );
            }
            let pdevs = instance.enumerate_physical_devices().map_err(|e| e.to_string())?;
            // A discrete GPU first, then integrated, then anything.
            let pdev = *pdevs
                .iter()
                .max_by_key(|&&p| match instance.get_physical_device_properties(p).device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 3,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
                    _ => 1,
                })
                .ok_or("no Vulkan device")?;
            let props = instance.get_physical_device_properties(pdev);
            let name = props.device_name_as_c_str().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let families = instance.get_physical_device_queue_family_properties(pdev);
            let family = families
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE))
                .ok_or("no graphics queue")? as u32;
            let dev_exts = instance.enumerate_device_extension_properties(pdev).map_err(|e| e.to_string())?;
            let mut dexts: Vec<*const i8> = Vec::new();
            let portability = c"VK_KHR_portability_subset";
            if has(&dev_exts, portability) {
                dexts.push(portability.as_ptr());
            }
            let host_memory = has(&dev_exts, ash::ext::external_memory_host::NAME) && !crate::settings::get().debug.no_host_import;
            if host_memory {
                dexts.push(ash::ext::external_memory_host::NAME.as_ptr());
            }
            let depth_clip_control = has(&dev_exts, ash::ext::depth_clip_control::NAME);
            if depth_clip_control {
                dexts.push(ash::ext::depth_clip_control::NAME.as_ptr());
            }
            let has_provoking = has(&dev_exts, ash::ext::provoking_vertex::NAME);
            let robustness2 = has(&dev_exts, ash::ext::robustness2::NAME);
            if robustness2 {
                dexts.push(ash::ext::robustness2::NAME.as_ptr());
            }
            let swapchain = platform_surface && has(&dev_exts, ash::khr::swapchain::NAME);
            if swapchain {
                dexts.push(ash::khr::swapchain::NAME.as_ptr());
            }
            let checkpoints = crate::settings::get().debug.gpu_checkpoints
                && has(&dev_exts, ash::nv::device_diagnostic_checkpoints::NAME);
            if checkpoints {
                dexts.push(ash::nv::device_diagnostic_checkpoints::NAME.as_ptr());
            }
            let device_fault = has(&dev_exts, ash::ext::device_fault::NAME);
            if device_fault {
                dexts.push(ash::ext::device_fault::NAME.as_ptr());
            }
            let calibrated = has(&dev_exts, ash::ext::calibrated_timestamps::NAME);
            if calibrated {
                dexts.push(ash::ext::calibrated_timestamps::NAME.as_ptr());
            }
            let push_descriptor = has(&dev_exts, ash::khr::push_descriptor::NAME);
            if push_descriptor {
                dexts.push(ash::khr::push_descriptor::NAME.as_ptr());
            }
            let custom_border = has(&dev_exts, ash::ext::custom_border_color::NAME);
            if custom_border {
                dexts.push(ash::ext::custom_border_color::NAME.as_ptr());
            }
            let view_2d_of_3d_ext = c"VK_EXT_image_2d_view_of_3d";
            let has_2d_of_3d = has(&dev_exts, view_2d_of_3d_ext);
            let prio = [1.0f32];
            let qinfo = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&prio)];
            // Every feature only where the device has it.
            let mut q13 = vk::PhysicalDeviceVulkan13Features::default();
            let mut q12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut q11 = vk::PhysicalDeviceVulkan11Features::default();
            let mut qr2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default();
            let mut qcb = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default();
            let mut q23 = vk::PhysicalDeviceImage2DViewOf3DFeaturesEXT::default();
            let mut q2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut q13).push_next(&mut q12).push_next(&mut q11);
            let mut qpv = vk::PhysicalDeviceProvokingVertexFeaturesEXT::default();
            if has_provoking {
                q2 = q2.push_next(&mut qpv);
            }
            if has_2d_of_3d {
                q2 = q2.push_next(&mut q23);
            }
            if robustness2 {
                q2 = q2.push_next(&mut qr2);
            }
            if custom_border {
                q2 = q2.push_next(&mut qcb);
            }
            instance.get_physical_device_features2(pdev, &mut q2);
            let supported = q2.features;
            // Both features or none: sampling slices is what the game needs.
            let view_2d_of_3d = has_2d_of_3d && q23.image2_d_view_of3_d != 0 && q23.sampler2_d_view_of3_d != 0;
            if view_2d_of_3d {
                dexts.push(view_2d_of_3d_ext.as_ptr());
            }
            // The game's pipelines share render passes with the engine's own, whose rule stays Vulkan's: chosen per pipeline.
            let last_vertex_provokes = has_provoking && qpv.provoking_vertex_last != 0 && {
                let mut pv = vk::PhysicalDeviceProvokingVertexPropertiesEXT::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut pv);
                instance.get_physical_device_properties2(pdev, &mut p2);
                pv.provoking_vertex_mode_per_pipeline != 0
            };
            if last_vertex_provokes {
                dexts.push(ash::ext::provoking_vertex::NAME.as_ptr());
            }
            let custom_borders = if custom_border && qcb.custom_border_colors != 0 && qcb.custom_border_color_without_format != 0 {
                let mut cb = vk::PhysicalDeviceCustomBorderColorPropertiesEXT::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut cb);
                instance.get_physical_device_properties2(pdev, &mut p2);
                cb.max_custom_border_color_samplers
            } else {
                0
            };
            let max_allocation = {
                let mut m3 = vk::PhysicalDeviceMaintenance3Properties::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut m3);
                instance.get_physical_device_properties2(pdev, &mut p2);
                m3.max_memory_allocation_size
            };
            if q13.dynamic_rendering == 0 {
                return Err(format!("{name}: no dynamic rendering"));
            }
            let features = vk::PhysicalDeviceFeatures {
                robust_buffer_access: supported.robust_buffer_access,
                occlusion_query_precise: supported.occlusion_query_precise,
                independent_blend: supported.independent_blend,
                depth_clamp: supported.depth_clamp,
                depth_bias_clamp: supported.depth_bias_clamp,
                fill_mode_non_solid: supported.fill_mode_non_solid,
                sampler_anisotropy: supported.sampler_anisotropy,
                texture_compression_bc: supported.texture_compression_bc,
                texture_compression_astc_ldr: supported.texture_compression_astc_ldr,
                shader_int16: supported.shader_int16,
                fragment_stores_and_atomics: supported.fragment_stores_and_atomics,
                vertex_pipeline_stores_and_atomics: supported.vertex_pipeline_stores_and_atomics,
                shader_storage_image_write_without_format: supported.shader_storage_image_write_without_format,
                shader_storage_image_read_without_format: supported.shader_storage_image_read_without_format,
                image_cube_array: supported.image_cube_array,
                multi_viewport: supported.multi_viewport,
                dual_src_blend: supported.dual_src_blend,
                logic_op: supported.logic_op,
                depth_bounds: supported.depth_bounds,
                shader_clip_distance: supported.shader_clip_distance,
                wide_lines: supported.wide_lines,
                shader_float64: supported.shader_float64,
                shader_int64: supported.shader_int64,
                geometry_shader: supported.geometry_shader,
                tessellation_shader: supported.tessellation_shader,
                sample_rate_shading: supported.sample_rate_shading,
                shader_image_gather_extended: supported.shader_image_gather_extended,
                shader_sampled_image_array_dynamic_indexing: supported.shader_sampled_image_array_dynamic_indexing,
                ..Default::default()
            };
            let mut f11 = vk::PhysicalDeviceVulkan11Features::default().shader_draw_parameters(q11.shader_draw_parameters != 0);
            // Scaled vertex formats (*_UI2F / *_I2F) are fetched as integers and converted in the vertex stage: not every
            // device has the USCALED formats.
            let shader_host = sass2spv::accessor::Host {
                depth_clip_control: false,
                shader_float64: supported.shader_float64 != 0,
                fragment_shader_interlock: false,
                scaled_vertex_formats: false,
                image_gather_extended: supported.shader_image_gather_extended != 0,
                draw_parameters: q11.shader_draw_parameters != 0,
                discard_writes_depth: false,
                cbuf_limits: false,
                reduced_precision: false,
                stage_set: None,
                binding_base: 0,
                fragment_inputs: None,
                sampler_slots: 0,
                texture_heap: false,
                bindless_textures: false,
                // One set per stage, resources matched by binding (shader.rs build_stage): arrays take consecutive bindings.
                array_sets: false,
                scaled_indexed_inputs: false,
                buffer_textures: Vec::new(),
            };
            // Stages that may be required to run 32 lanes wide (Module::stage): sass2spv writes subgroup operations for 32.
            let subgroup_32 = {
                let mut p13 = vk::PhysicalDeviceVulkan13Properties::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut p13);
                instance.get_physical_device_properties2(pdev, &mut p2);
                let fits = (p13.min_subgroup_size..=p13.max_subgroup_size).contains(&32);
                if q13.subgroup_size_control != 0 && fits { p13.required_subgroup_size_stages } else { vk::ShaderStageFlags::empty() }
            };
            let mut f13 = vk::PhysicalDeviceVulkan13Features::default()
                .dynamic_rendering(true)
                .subgroup_size_control(!subgroup_32.is_empty())
                .synchronization2(q13.synchronization2 != 0)
                .shader_demote_to_helper_invocation(q13.shader_demote_to_helper_invocation != 0);
            // Bindless textures (vulkan/bindless.rs): runtime arrays of sampled images and samplers, partially bound and
            // written after binding, indexed by push constants (dynamically uniform), null descriptors for unresolved ones.
            let bindless = crate::settings::get().graphics.vk_bindless_textures
                && !has(&dev_exts, portability)
                && qr2.null_descriptor != 0
                && supported.shader_sampled_image_array_dynamic_indexing != 0
                && q12.descriptor_indexing != 0
                && q12.runtime_descriptor_array != 0
                && q12.descriptor_binding_partially_bound != 0
                && q12.descriptor_binding_sampled_image_update_after_bind != 0
                && q12.descriptor_binding_update_unused_while_pending != 0;
            let mut f12 = vk::PhysicalDeviceVulkan12Features::default()
                .descriptor_indexing(bindless)
                .runtime_descriptor_array(bindless)
                .descriptor_binding_partially_bound(bindless)
                .descriptor_binding_sampled_image_update_after_bind(bindless)
                .descriptor_binding_update_unused_while_pending(bindless)
                .timeline_semaphore(q12.timeline_semaphore != 0)
                .draw_indirect_count(q12.draw_indirect_count != 0)
                .sampler_mirror_clamp_to_edge(q12.sampler_mirror_clamp_to_edge != 0)
                .scalar_block_layout(q12.scalar_block_layout != 0)
                .shader_float16(q12.shader_float16 != 0)
                .shader_int8(q12.shader_int8 != 0)
                .storage_buffer8_bit_access(q12.storage_buffer8_bit_access != 0)
                .uniform_and_storage_buffer8_bit_access(q12.uniform_and_storage_buffer8_bit_access != 0);
            let mut r2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default()
                .robust_buffer_access2(qr2.robust_buffer_access2 != 0)
                .null_descriptor(qr2.null_descriptor != 0);
            let mut dcc = vk::PhysicalDeviceDepthClipControlFeaturesEXT::default().depth_clip_control(true);
            let mut cbc = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default()
                .custom_border_colors(qcb.custom_border_colors != 0)
                .custom_border_color_without_format(qcb.custom_border_color_without_format != 0);
            // Portability implementations (MoltenVK): everything they offer.
            let mut port = vk::PhysicalDevicePortabilitySubsetFeaturesKHR::default();
            let has_portability = has(&dev_exts, portability);
            let (mut vertex_align, mut beyond_stride) = (1, true);
            let packed_vertex_integers = [vk::Format::A2B10G10R10_UINT_PACK32, vk::Format::A2B10G10R10_SINT_PACK32].map(|f| {
                instance.get_physical_device_format_properties(pdev, f).buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER)
            });
            if has_portability {
                let mut q = vk::PhysicalDeviceFeatures2::default().push_next(&mut port);
                instance.get_physical_device_features2(pdev, &mut q);
                let mut pp = vk::PhysicalDevicePortabilitySubsetPropertiesKHR::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut pp);
                instance.get_physical_device_properties2(pdev, &mut p2);
                // MoltenVK reports alignment 1 and reads past the stride, but on Apple GPUs attributes at offsets that are
                // not 4-byte aligned fetch wrong data (TotK's skinned meshes: bone indices at offset 6, weights at 9 of a
                // 12-byte stream, checked against the Metal backend): Metal's own rule, 4 and nothing past the stride.
                let _ = pp.min_vertex_input_binding_stride_alignment;
                let _ = port.vertex_attribute_access_beyond_stride;
                vertex_align = 4;
                beyond_stride = false;
            }
            let mut info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&qinfo)
                .enabled_extension_names(&dexts)
                .enabled_features(&features)
                .push_next(&mut f13)
                .push_next(&mut f12)
                .push_next(&mut f11);
            if robustness2 {
                info = info.push_next(&mut r2);
            }
            let mut fault_features = vk::PhysicalDeviceFaultFeaturesEXT::default().device_fault(true);
            if device_fault {
                info = info.push_next(&mut fault_features);
            }
            if depth_clip_control {
                info = info.push_next(&mut dcc);
            }
            if custom_border {
                info = info.push_next(&mut cbc);
            }
            if has_portability {
                info = info.push_next(&mut port);
            }
            let mut fpv = vk::PhysicalDeviceProvokingVertexFeaturesEXT::default().provoking_vertex_last(true);
            if last_vertex_provokes {
                info = info.push_next(&mut fpv);
            }
            let mut f23 = vk::PhysicalDeviceImage2DViewOf3DFeaturesEXT::default()
                .image2_d_view_of3_d(view_2d_of_3d)
                .sampler2_d_view_of3_d(view_2d_of_3d);
            if view_2d_of_3d {
                info = info.push_next(&mut f23);
            }
            let device = instance.create_device(pdev, &info, None).map_err(|e| format!("vkCreateDevice: {e}"))?;
            let bindless = if bindless {
                let mut ip = vk::PhysicalDeviceDescriptorIndexingProperties::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut ip);
                instance.get_physical_device_properties2(pdev, &mut p2);
                super::bindless::create(&device, &ip)
            } else {
                None
            };
            if crate::settings::get().graphics.vk_bindless_textures {
                let what = bindless.as_ref().map_or("unsupported".to_string(), |g| format!("on ({} views per type, {} samplers)", g.images, g.samplers));
                println!("[vulkan] bindless textures {what}");
            }
            let queue = device.get_device_queue(family, 0);
            let gpu_clock = calibrated
                .then(|| super::gpu_clock::Calibration::new(&entry, &instance, pdev, &device, families[family as usize].timestamp_valid_bits, props.limits.timestamp_period))
                .flatten();
            let mem = instance.get_physical_device_memory_properties(pdev);
            let host_memory = host_memory.then(|| {
                let mut hp = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
                let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut hp);
                instance.get_physical_device_properties2(pdev, &mut p2);
                let align = hp.min_imported_host_pointer_alignment;
                (ash::ext::external_memory_host::Device::new(&instance, &device), align)
            });
            // Push descriptors (VK_KHR_push_descriptor) do not support dynamic uniform buffers
            // (VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC), which nxport uses for uniform buffers to share
            // descriptor sets across draws. Pushing dynamic descriptors violates VUID-VkDescriptorSetLayoutCreateInfo-flags-00280
            // and loses dynamic offsets (forcing offset 0), causing GPU faults and device loss on desktop Vulkan.
            let push: Option<PushDescriptors> = None;
            let push_ext = push_descriptor.then(|| ash::khr::push_descriptor::Device::new(&instance, &device));
            let fault = device_fault.then(|| ash::ext::device_fault::Device::new(&instance, &device));
            let checkpoints = checkpoints.then(|| ash::nv::device_diagnostic_checkpoints::Device::new(&instance, &device));
            let _ = REPORTER.set(Reporter { fault: fault.clone(), checkpoints: checkpoints.clone(), queue });
            let cmd_pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default()
                        .queue_family_index(family)
                        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(|e| e.to_string())?;
            println!(
                "[vulkan] {} (Vulkan {}.{}), host memory import {}, depth clip control {}, robustness2 {}, 2D views of 3D images {}, push descriptors {}, validation {}",
                name,
                vk::api_version_major(props.api_version),
                vk::api_version_minor(props.api_version),
                host_memory.as_ref().map_or("no".to_string(), |h| format!("yes (alignment {:#x})", h.1)),
                depth_clip_control,
                robustness2,
                if view_2d_of_3d {
                    "yes"
                } else if has_portability && port.image_view2_d_on3_d_image != 0 {
                    "portability"
                } else {
                    "no (sampled slices invalid)"
                },
                push.is_some(),
                validation
            );
            let surfaces = swapchain.then(|| Surfaces {
                surface: ash::khr::surface::Instance::new(&entry, &instance),
                #[cfg(target_vendor = "apple")]
                metal: ash::ext::metal_surface::Instance::new(&entry, &instance),
                #[cfg(windows)]
                win32: ash::khr::win32_surface::Instance::new(&entry, &instance),
                swapchain: ash::khr::swapchain::Device::new(&instance, &device),
            });
            Ok(Dev {
                surfaces,
                subgroup_32,
                _entry: entry,
                instance,
                pdev,
                device,
                queue,
                family,
                mem,
                limits: props.limits,
                gpu_clock,
                name,
                host_memory,
                depth_clip_control,
                last_vertex_provokes,
                zero_past_vertices: qr2.robust_buffer_access2 != 0,
                max_allocation,
                wide_lines: supported.wide_lines != 0,
                custom_borders,
                view_2d_of_3d,
                validation,
                // MoltenVK's bounds checking does not cover uniform buffers (reads past a binding return what lies
                // after it in memory): the shaders check them.
                shader_host: sass2spv::accessor::Host {
                    depth_clip_control,
                    cbuf_limits: has_portability,
                    reduced_precision: has_portability,
                    sampler_slots: if has_portability { 16 } else { 0 },
                    bindless_textures: bindless.is_some(),
                    // One set per stage, resources matched by binding (shader.rs build_stage): arrays take consecutive bindings.
                    array_sets: false,
                scaled_indexed_inputs: false,
                buffer_textures: Vec::new(),
                    ..shader_host
                },
                vertex_align,
                beyond_stride,
                packed_vertex_integers,
                discard_writes_depth: has_portability,
                feedback_in_place: has_portability,
                link_varyings: true,
                metal_restart: has_portability,
                draw_indirect_count: q12.draw_indirect_count != 0,
                logic_op: supported.logic_op != 0,
                depth_bounds: supported.depth_bounds != 0,
                multi_viewport: supported.multi_viewport != 0,
                min_swapchain_images: if has_portability { 3 } else { 2 },
                precise_occlusion: supported.occlusion_query_precise != 0,
                cmd_pool,
                push,
                push_ext,
                fault,
                checkpoints,
                checkpoints_each: crate::settings::get().debug.gpu_checkpoints_each,
                discrete: props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU,
                bindless,
            })
        }
    }

    pub fn memory_type(&self, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem.memory_type_count).find(|&i| {
            bits & (1 << i) != 0 && self.mem.memory_types[i as usize].property_flags.contains(want)
        })
    }

    pub unsafe fn alloc(&self, req: vk::MemoryRequirements, want: vk::MemoryPropertyFlags) -> Result<vk::DeviceMemory, String> {
        let ty = self
            .memory_type(req.memory_type_bits, want)
            .or_else(|| self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::empty()))
            .ok_or("no memory type")?;
        self.device
            .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None)
            .map_err(|e| format!("vkAllocateMemory ({} bytes): {e}", req.size))
    }

    /// A host-visible, coherent buffer (staging, readback, uniform arenas), mapped.
    pub unsafe fn host_buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> Result<HostBuffer, String> {
        let buffer = self
            .device
            .create_buffer(&vk::BufferCreateInfo::default().size(size.max(16)).usage(usage), None)
            .map_err(|e| e.to_string())?;
        let req = self.device.get_buffer_memory_requirements(buffer);
        let memory = self.alloc(req, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
        self.device.bind_buffer_memory(buffer, memory, 0).map_err(|e| e.to_string())?;
        let ptr = self
            .device
            .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            .map_err(|e| e.to_string())? as *mut u8;
        Ok(HostBuffer { buffer, memory, ptr, size })
    }

    /// A host-visible buffer the CPU reads back from, mapped: host-cached memory where the device has it (reads from
    /// write-combined memory are uncached: copying render targets out of it takes tens to hundreds of milliseconds).
    pub unsafe fn readback_buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> Result<HostBuffer, String> {
        let buffer = self
            .device
            .create_buffer(&vk::BufferCreateInfo::default().size(size.max(16)).usage(usage), None)
            .map_err(|e| e.to_string())?;
        let req = self.device.get_buffer_memory_requirements(buffer);
        let mapped = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let memory = self
            .memory_type(req.memory_type_bits, mapped | vk::MemoryPropertyFlags::HOST_CACHED)
            .and_then(|ty| self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None).ok());
        let memory = match memory {
            Some(m) => m,
            None => self.alloc(req, mapped)?,
        };
        self.device.bind_buffer_memory(buffer, memory, 0).map_err(|e| e.to_string())?;
        let ptr = self
            .device
            .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            .map_err(|e| e.to_string())? as *mut u8;
        Ok(HostBuffer { buffer, memory, ptr, size })
    }

    /// A mapped buffer in device-local memory the CPU can map (the BAR window) where the device has it, else as
    /// host_buffer.
    pub unsafe fn mapped_device_buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> Result<HostBuffer, String> {
        let buffer = self
            .device
            .create_buffer(&vk::BufferCreateInfo::default().size(size.max(16)).usage(usage), None)
            .map_err(|e| e.to_string())?;
        let req = self.device.get_buffer_memory_requirements(buffer);
        let mapped = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let memory = self
            .memory_type(req.memory_type_bits, mapped | vk::MemoryPropertyFlags::DEVICE_LOCAL)
            .and_then(|ty| self.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None).ok());
        let memory = match memory {
            Some(m) => m,
            None => self.alloc(req, mapped)?,
        };
        self.device.bind_buffer_memory(buffer, memory, 0).map_err(|e| e.to_string())?;
        let ptr = self
            .device
            .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            .map_err(|e| e.to_string())? as *mut u8;
        Ok(HostBuffer { buffer, memory, ptr, size })
    }

    pub unsafe fn free_host_buffer(&self, b: &HostBuffer) {
        self.device.destroy_buffer(b.buffer, None);
        self.device.free_memory(b.memory, None);
    }

    /// Guest memory [addr, addr + size) as a buffer over the same pages; None if the host cannot import it.
    pub unsafe fn import(&self, addr: usize, size: usize) -> Option<(vk::Buffer, vk::DeviceMemory)> {
        let (ext, align) = self.host_memory.as_ref()?;
        let align = *align as usize;
        if addr % align != 0 || size % align != 0 || size == 0 {
            return None;
        }
        let ht = vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT;
        let mut props = vk::MemoryHostPointerPropertiesEXT::default();
        let r = (ext.fp().get_memory_host_pointer_properties_ext)(ext.device(), ht, addr as *const _, &mut props);
        if r != vk::Result::SUCCESS {
            return None;
        }
        let mut ext_info = vk::ExternalMemoryBufferCreateInfo::default().handle_types(ht);
        let usage = vk::BufferUsageFlags::VERTEX_BUFFER
            | vk::BufferUsageFlags::INDEX_BUFFER
            | vk::BufferUsageFlags::UNIFORM_BUFFER
            | vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::UNIFORM_TEXEL_BUFFER
            | vk::BufferUsageFlags::STORAGE_TEXEL_BUFFER
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::INDIRECT_BUFFER;
        let buffer = self
            .device
            .create_buffer(&vk::BufferCreateInfo::default().size(size as u64).usage(usage).push_next(&mut ext_info), None)
            .ok()?;
        let req = self.device.get_buffer_memory_requirements(buffer);
        let bits = req.memory_type_bits & props.memory_type_bits;
        let Some(ty) = self.memory_type(bits, vk::MemoryPropertyFlags::HOST_VISIBLE) else {
            self.device.destroy_buffer(buffer, None);
            return None;
        };
        let mut import = vk::ImportMemoryHostPointerInfoEXT::default().handle_type(ht).host_pointer(addr as *mut _);
        let memory = match self.device.allocate_memory(
            &vk::MemoryAllocateInfo::default().allocation_size(size as u64).memory_type_index(ty).push_next(&mut import),
            None,
        ) {
            Ok(m) => m,
            Err(_) => {
                self.device.destroy_buffer(buffer, None);
                return None;
            }
        };
        if self.device.bind_buffer_memory(buffer, memory, 0).is_err() {
            self.device.destroy_buffer(buffer, None);
            self.device.free_memory(memory, None);
            return None;
        }
        Some((buffer, memory))
    }

    /// Records with `f` into a new command buffer, submits it and waits.
    pub unsafe fn one_shot(&self, f: impl FnOnce(vk::CommandBuffer)) -> Result<(), String> {
        let cb = self
            .device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default().command_pool(self.cmd_pool).command_buffer_count(1),
            )
            .map_err(|e| e.to_string())?[0];
        self.device
            .begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))
            .map_err(|e| e.to_string())?;
        f(cb);
        self.device.end_command_buffer(cb).map_err(|e| e.to_string())?;
        let t = std::time::Instant::now();
        let r = self.submit_wait(cb);
        super::ONE_SHOTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        super::ONE_SHOT_NS.fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        self.device.free_command_buffers(self.cmd_pool, &[cb]);
        r
    }

    pub unsafe fn submit_wait(&self, cb: vk::CommandBuffer) -> Result<(), String> {
        let fence = self.device.create_fence(&vk::FenceCreateInfo::default(), None).map_err(|e| e.to_string())?;
        let cbs = [cb];
        let r = self
            .device
            .queue_submit(self.queue, &[vk::SubmitInfo::default().command_buffers(&cbs)], fence)
            .map_err(|e| format!("vkQueueSubmit: {e}"))
            .and_then(|_| self.device.wait_for_fences(&[fence], true, u64::MAX).map_err(|e| format!("GPU: {e}")));
        self.device.destroy_fence(fence, None);
        if r.as_ref().is_err_and(|e| e.contains("DEVICE_LOST")) {
            report_lost("a one-time submit");
        }
        r
    }

    /// A marker the GPU passes before what `cb` records next (VK_NV_device_diagnostic_checkpoints, on unless
    /// --gpu-checkpoints=false): `what` and `args` are kept with it, and formatted only if the device is lost, when
    /// report_lost names the work the GPU had begun but not finished. Cheap enough for every command.
    pub unsafe fn checkpoint(&self, cb: vk::CommandBuffer, what: &'static str, args: [u64; 4]) {
        let Some(c) = &self.checkpoints else { return };
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let marker = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            let mut log = CHECKPOINTS.lock().unwrap();
            if log.len() == CHECKPOINTS_KEPT {
                log.pop_front();
            }
            log.push_back((marker, what, args));
        }
        (c.fp().cmd_set_checkpoint_nv)(cb, marker as *const std::ffi::c_void);
    }

    /// A checkpoint for each command or draw: only with --gpu-checkpoints-each (a marker before every one of thousands of
    /// draws doubles TotK's GPU time).
    pub unsafe fn checkpoint_each(&self, cb: vk::CommandBuffer, what: &'static str, args: [u64; 4]) {
        if self.checkpoints_each {
            self.checkpoint(cb, what, args);
        }
    }

    /// A barrier between everything before and everything after (all stages, all memory).
    pub unsafe fn full_barrier(&self, cb: vk::CommandBuffer) {
        let mb = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::MEMORY_READ)
            .dst_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::MEMORY_READ)];
        self.device.cmd_pipeline_barrier(
            cb,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &mb,
            &[],
            &[],
        );
    }
}

pub struct HostBuffer {
    pub buffer: vk::Buffer,
    pub memory: vk::DeviceMemory,
    pub ptr: *mut u8,
    pub size: u64,
}

unsafe impl Send for HostBuffer {}
