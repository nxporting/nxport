// The workspace's windows outside the game window, on Vulkan (host/workspace/viewports.rs, host/ui/viewports_sdl.rs): each has a
// swapchain on its own HWND, and the overlay's pipeline and textures draw its Dear ImGui viewport into the image on a
// background colour. Nothing here waits: a window whose image or slot is not free is skipped for the frame, so a window
// that is slow to show or covered never holds back the game's present (window.rs).

use std::sync::Arc;

use ash::vk;

use super::{DrawData, Gpu, SlotData};
use crate::gpu::vulkan::device::Dev;
use crate::host::workspace::viewports::Surface;

/// Swapchain images' slots: the frames of the window in flight at most.
const SLOTS: usize = 3;

/// Behind the windows' contents, as the Metal host's.
const BACKGROUND: [f32; 4] = [0.09, 0.09, 0.10, 1.0];

struct Slot {
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    acquired: vk::Semaphore,
    data: SlotData,
}

pub(super) struct Extra {
    owner: Arc<Surface>,
    surface: vk::SurfaceKHR,
    swapchain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    extent: vk::Extent2D,
    /// Signaled when an image's drawing is done, waited by its present: one per swapchain image.
    done: Vec<vk::Semaphore>,
    slots: Vec<Slot>,
    next: usize,
    /// Swapchains a resize replaced, with the draws left before their last frames are certainly done.
    retired: Vec<(vk::SwapchainKHR, Vec<vk::Semaphore>, usize)>,
}

impl Extra {
    /// Whether this is the window of `surface` (a viewport of the same id can come again with another).
    pub(super) fn is_for(&self, surface: &Arc<Surface>) -> bool {
        Arc::ptr_eq(&self.owner, surface)
    }

    /// A swapchain on `hwnd`, the window of `owner`.
    pub(super) unsafe fn new(dev: &Dev, owner: Arc<Surface>, hwnd: usize) -> Option<Extra> {
        extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
        }
        let s = dev.surfaces.as_ref()?;
        let info = vk::Win32SurfaceCreateInfoKHR::default().hinstance(GetModuleHandleW(std::ptr::null()) as isize).hwnd(hwnd as isize);
        let surface = s.win32.create_win32_surface(&info, None).ok()?;
        let mut e = Extra {
            owner,
            surface,
            swapchain: vk::SwapchainKHR::null(),
            images: Vec::new(),
            extent: vk::Extent2D::default(),
            done: Vec::new(),
            slots: Vec::new(),
            next: 0,
            retired: Vec::new(),
        };
        if !s.surface.get_physical_device_surface_support(dev.pdev, dev.family, surface).unwrap_or(false) {
            e.destroy(dev);
            return None;
        }
        for _ in 0..SLOTS {
            let made = (|| {
                let cb = dev
                    .device
                    .allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(dev.cmd_pool).command_buffer_count(1))
                    .ok()?[0];
                let fence = dev.device.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None).ok()?;
                let acquired = dev.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).ok()?;
                Some(Slot { cb, fence, acquired, data: SlotData::default() })
            })();
            match made {
                Some(slot) => e.slots.push(slot),
                None => {
                    e.destroy(dev);
                    return None;
                }
            }
        }
        // A window that is minimized has no size to make a swapchain at: it is made when the window is drawn.
        if e.recreate(dev).is_none() && e.swapchain == vk::SwapchainKHR::null() && !e.minimized(dev) {
            e.destroy(dev);
            return None;
        }
        Some(e)
    }

    unsafe fn minimized(&self, dev: &Dev) -> bool {
        let Some(s) = dev.surfaces.as_ref() else { return false };
        s.surface.get_physical_device_surface_capabilities(dev.pdev, self.surface).is_ok_and(|c| c.current_extent.width == 0 || c.current_extent.height == 0)
    }

    /// (Re)makes the swapchain at the window's current size.
    unsafe fn recreate(&mut self, dev: &Dev) -> Option<()> {
        let s = dev.surfaces.as_ref()?;
        let caps = s.surface.get_physical_device_surface_capabilities(dev.pdev, self.surface).ok()?;
        let extent = caps.current_extent;
        if extent.width == 0 || extent.height == 0 || extent.width == u32::MAX {
            return None;
        }
        let wanted = (caps.min_image_count + 1).max(SLOTS as u32).max(dev.min_swapchain_images);
        let count = wanted.min(if caps.max_image_count > 0 { caps.max_image_count } else { u32::MAX });
        // FIFO, which every implementation has: with no wait for an image (see `draw`), the window shows at the display's
        // refresh and needs no other mode.
        let info = vk::SwapchainCreateInfoKHR::default()
            .surface(self.surface)
            .min_image_count(count)
            .image_format(vk::Format::B8G8R8A8_UNORM)
            .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::COLOR_ATTACHMENT)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
            .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
            .present_mode(vk::PresentModeKHR::FIFO)
            .clipped(true)
            .old_swapchain(self.swapchain);
        let new = s.swapchain.create_swapchain(&info, None).ok()?;
        if self.swapchain != vk::SwapchainKHR::null() {
            // Its images may still be presented, and those presents still wait on its semaphores: destroyed once every slot
            // has been reused.
            self.retired.push((self.swapchain, std::mem::take(&mut self.done), SLOTS));
        }
        self.swapchain = new;
        self.images = s.swapchain.get_swapchain_images(new).ok()?;
        while self.done.len() < self.images.len() {
            self.done.push(dev.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).ok()?);
        }
        self.extent = extent;
        Some(())
    }

    /// Draws `data` (laid out in points, `scale` pixels to a point) and presents it, if the window has a free image and slot
    /// at once.
    pub(super) unsafe fn draw(&mut self, dev: &Dev, gpu: &mut Gpu, data: &DrawData, scale: f32) {
        let Some(s) = dev.surfaces.as_ref() else { return };
        let Ok(caps) = s.surface.get_physical_device_surface_capabilities(dev.pdev, self.surface) else { return };
        let size = caps.current_extent;
        // A minimized window has no size: nothing to draw until it is back.
        if size.width == 0 || size.height == 0 || size.width == u32::MAX {
            return;
        }
        if (size != self.extent || self.swapchain == vk::SwapchainKHR::null()) && self.recreate(dev).is_none() {
            return;
        }
        let d = &dev.device;
        let index_slot = self.next;
        let (fence, sem, cb) = (self.slots[index_slot].fence, self.slots[index_slot].acquired, self.slots[index_slot].cb);
        // The slot's last frame is not done: this window waits for the next pass.
        if d.get_fence_status(fence) != Ok(true) {
            return;
        }
        // A replaced swapchain may be destroyed once its presents are done, which the slots' fences do not cover: the device
        // is waited for, then every earlier submit's presents are done. Rare: only after a resize.
        if self.retired.iter().any(|&(_, _, left)| left == 1) {
            let _ = d.device_wait_idle();
        }
        self.retired.retain_mut(|(chain, done, left)| {
            *left -= 1;
            if *left == 0 {
                s.swapchain.destroy_swapchain(*chain, None);
                done.drain(..).for_each(|s| dev.device.destroy_semaphore(s, None));
            }
            *left > 0
        });
        // No image free: the display has not shown the earlier frames yet.
        let index = match s.swapchain.acquire_next_image(self.swapchain, 0, sem, vk::Fence::null()) {
            Ok((index, _)) => index,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                let _ = self.recreate(dev);
                return;
            }
            Err(_) => return,
        };
        self.next = (self.next + 1) % SLOTS;
        let _ = d.reset_fences(&[fence]);
        let image = self.images[index as usize];
        let _ = d.reset_command_buffer(cb, vk::CommandBufferResetFlags::empty());
        let _ = d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT));
        // After the game's frame, whose textures the draw reads.
        dev.full_barrier(cb);
        let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
        let to_dst = [vk::ImageMemoryBarrier::default()
            .image(image)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .subresource_range(range)];
        d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &to_dst);
        d.cmd_clear_color_image(cb, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &vk::ClearColorValue { float32: BACKGROUND }, &[range]);
        let drawn = gpu.draw_into(dev, cb, image, self.extent, scale, &mut self.slots[index_slot].data, data);
        if let Err(e) = &drawn {
            eprintln!("[!] Editor window: {e}");
        }
        // After a failed draw the layout is not known: the image is presented as it is.
        let (old_layout, src_access, src_stage) = if drawn.is_ok() {
            (vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::AccessFlags::COLOR_ATTACHMENT_WRITE, vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
        } else {
            (vk::ImageLayout::UNDEFINED, vk::AccessFlags::empty(), vk::PipelineStageFlags::TOP_OF_PIPE)
        };
        let to_present = [vk::ImageMemoryBarrier::default()
            .image(image)
            .old_layout(old_layout)
            .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .src_access_mask(src_access)
            .subresource_range(range)];
        d.cmd_pipeline_barrier(cb, src_stage, vk::PipelineStageFlags::BOTTOM_OF_PIPE, vk::DependencyFlags::empty(), &[], &[], &to_present);
        let _ = d.end_command_buffer(cb);
        let (cbs, waits, stages, signals) = ([cb], [sem], [vk::PipelineStageFlags::TRANSFER], [self.done[index as usize]]);
        let submit = vk::SubmitInfo::default().command_buffers(&cbs).wait_semaphores(&waits).wait_dst_stage_mask(&stages).signal_semaphores(&signals);
        if let Err(e) = d.queue_submit(dev.queue, &[submit], fence) {
            if e == vk::Result::ERROR_DEVICE_LOST {
                crate::gpu::vulkan::device::report_lost("drawing an editor window");
            }
            return;
        }
        let (chains, indices) = ([self.swapchain], [index]);
        let present = vk::PresentInfoKHR::default().wait_semaphores(&signals).swapchains(&chains).image_indices(&indices);
        match s.swapchain.queue_present(dev.queue, &present) {
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                let _ = self.recreate(dev);
            }
            Err(vk::Result::ERROR_DEVICE_LOST) => crate::gpu::vulkan::device::report_lost("presenting an editor window"),
            _ => {}
        }
    }

    /// Lets go of everything: the device must be idle.
    pub(super) unsafe fn destroy(&mut self, dev: &Dev) {
        let d = &dev.device;
        for slot in &mut self.slots {
            slot.data.free(dev);
            d.destroy_fence(slot.fence, None);
            d.destroy_semaphore(slot.acquired, None);
            d.free_command_buffers(dev.cmd_pool, &[slot.cb]);
        }
        self.slots.clear();
        self.done.drain(..).for_each(|s| d.destroy_semaphore(s, None));
        if let Some(s) = dev.surfaces.as_ref() {
            for (chain, done, _) in self.retired.drain(..) {
                s.swapchain.destroy_swapchain(chain, None);
                done.into_iter().for_each(|s| d.destroy_semaphore(s, None));
            }
            if self.swapchain != vk::SwapchainKHR::null() {
                s.swapchain.destroy_swapchain(self.swapchain, None);
                self.swapchain = vk::SwapchainKHR::null();
            }
            s.surface.destroy_surface(self.surface, None);
        }
    }
}
