// The outline of what the editor has selected, where it is seen. Each frame each draw the game names it in (Cmd::Object)
// into the world's depth memory is made once more, the same draw with its own stages, into depth and colour images of
// its own (one depth per texture drawn into over that memory, cleared to the far value before its first draw), so they
// hold the depth of the selected one's nearest surface. A texel of the world's view is the selected one's where that
// depth is the one the world's depth target holds: what is seen there is its surface (the game's own EQUAL-tested
// passes rest on those depths being the same). Which texture is the world's is known at Cmd::MainViewDepth (pick.rs);
// outline_paint.rs paints the texels next to those over the presented picture.

use super::*;

use std::sync::atomic::Ordering;
use std::sync::Mutex;

use super::super::outline_paint::OutlinePaint;

/// What the editor outlines: the objects (Cmd::Object), and the uniform buffers one copy of a model drawn many times at
/// once binds (only those of its draws), if any.
static SELECTED: Mutex<Option<(Vec<u64>, Vec<u64>)>> = Mutex::new(None);

/// Outlines `objects` (none: no outline). Always true: this backend outlines.
pub fn outline_objects(objects: Vec<u64>, blocks: Vec<u64>, color: [f32; 4]) -> bool {
    *SELECTED.lock().unwrap() = (!objects.is_empty()).then_some((objects, blocks));
    *COLOR.lock().unwrap() = color;
    true
}

/// The colour the selected one is outlined in.
pub(in crate::gpu::vulkan) static COLOR: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([1.0, 0.85, 0.1, 1.0]);

/// One frame's outline: the textures drawn into over the world's memory by the selected one's draws (size, the value
/// their depth was cleared to, the viewport those draws used, and their image's size), the texture last drawn into
/// there, and the world's (image, format, level, layer, size) once known.
pub(super) struct OutlineFrame {
    frame: u64,
    drawn: Vec<((i32, i32), f32, (i32, i32, i32, i32), (u32, u32))>,
    last: Option<((i32, i32), vk::Image, vk::Format, u32, u32)>,
    world: Option<((i32, i32), vk::Image, vk::Format, u32, u32)>,
}

/// An image of the outline's own: format, size, whether depth, the image, its attachment view, and a view of its depth
/// to sample (depth images).
pub(super) struct OutlineImage {
    format: vk::Format,
    size: (u32, u32),
    image: vk::Image,
    view: vk::ImageView,
    sampled: vk::ImageView,
    _memory: vk::DeviceMemory,
}

impl Ctx {
    fn outline_recording_frame() -> u64 {
        super::super::VULKAN.frames.load(Ordering::Relaxed) + 1
    }

    /// At the start of a submit's recording: what is selected now.
    pub(super) fn outline_submit_begin(&mut self) {
        self.outline_sel = SELECTED.lock().unwrap().clone();
    }

    /// The frame being recorded's outline state.
    fn outline_frame(&mut self) -> &mut OutlineFrame {
        let frame = Self::outline_recording_frame();
        if self.outline.as_ref().is_none_or(|o| o.frame != frame) {
            self.outline = Some(OutlineFrame { frame, drawn: Vec::new(), last: None, world: None });
        }
        self.outline.as_mut().unwrap()
    }

    /// The outline's image of `format` and `size` (made at its first use, in the GENERAL layout).
    unsafe fn outline_image(&mut self, format: vk::Format, size: (u32, u32)) -> Option<(vk::ImageView, vk::ImageView)> {
        if let Some(i) = self.outline_images.iter().find(|i| i.format == format && i.size == size) {
            return Some((i.view, i.sampled));
        }
        let aspects = format::aspects(format);
        let depth = aspects.contains(vk::ImageAspectFlags::DEPTH) || aspects.contains(vk::ImageAspectFlags::STENCIL);
        let usage = if depth {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED
        } else {
            vk::ImageUsageFlags::COLOR_ATTACHMENT
        };
        let d = &self.dev.device;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width: size.0, height: size.1, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage);
        let image = d.create_image(&info, None).ok()?;
        let memory = self.dev.alloc(d.get_image_memory_requirements(image), vk::MemoryPropertyFlags::DEVICE_LOCAL).ok()?;
        d.bind_image_memory(image, memory, 0).ok()?;
        let range = vk::ImageSubresourceRange::default().aspect_mask(aspects).level_count(1).layer_count(1);
        let view_of = |aspect: vk::ImageAspectFlags| {
            let range = vk::ImageSubresourceRange::default().aspect_mask(aspect).level_count(1).layer_count(1);
            d.create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(range), None)
        };
        let view = view_of(aspects).ok()?;
        let sampled = if depth { view_of(vk::ImageAspectFlags::DEPTH).ok()? } else { view };
        self.dev
            .one_shot(|cb| {
                let to_general = [vk::ImageMemoryBarrier::default()
                    .image(image)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
                    .subresource_range(range)];
                d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::ALL_COMMANDS, vk::DependencyFlags::empty(), &[], &[], &to_general);
            })
            .ok()?;
        self.outline_images.push(OutlineImage { format, size, image, view, sampled, _memory: memory });
        Some((view, sampled))
    }

    /// A render pass was made: the texture it draws into over the world's depth memory, if it does.
    pub(super) fn outline_pass_begun(&mut self) {
        let Some(main) = super::pick::main_storage() else { return };
        let Some(pass) = self.pass.as_ref() else { return };
        let (Some(&image), Some((_, format)), Some((storage, level, layer, size))) = (pass.images.last(), pass.depth, pass.depth_at) else { return };
        if storage == main {
            self.outline_frame().last = Some((size, image, format, level, layer));
        }
    }

    /// Cmd::MainViewDepth: the texture last drawn into over the world's memory is the world's.
    pub(super) fn outline_main_view_depth(&mut self) {
        let o = self.outline_frame();
        if o.world.is_none() {
            o.world = o.last;
        }
    }

    /// Before a draw (`op`): when it draws the selected one into the world's depth memory, the same draw into the
    /// outline's images.
    pub(super) unsafe fn outline_probe(&mut self, op: &record::Op) {
        let Some((objects, blocks)) = self.outline_sel.as_ref() else { return };
        if self.st.object == 0 || !objects.contains(&self.st.object) {
            return;
        }
        if !blocks.is_empty() {
            let binds = |at: &u64| blocks.contains(at);
            let fixed = self.st.uniforms.fixed.iter().flatten().flatten().any(|(at, _)| binds(at));
            if !fixed && !self.st.uniforms.rest.values().any(|(at, _)| binds(at)) {
                return;
            }
        }
        let Some(main) = super::pick::main_storage() else { return };
        let Some(pass) = self.pass.as_ref() else { return };
        let (Some((_, depth_format)), Some((storage, _, _, size))) = (pass.depth, pass.depth_at) else { return };
        if storage != main || pass.samples != vk::SampleCountFlags::TYPE_1 {
            return;
        }
        let repeat = match *op {
            record::Op::Draw(a, b, c, d) => record::Op::Draw(a, b, c, d),
            record::Op::DrawIndexed(a, b, c, d, e) => record::Op::DrawIndexed(a, b, c, d, e),
            _ => return,
        };
        let colors: Vec<Option<(vk::ImageView, vk::Format)>> = pass.colors.iter().map(|c| c.map(|(v, f, _)| (v, f))).collect();
        let (main_depth_view, extent) = (pass.depth.map(|(v, _)| v), pass.extent);
        let mut outline_colors = Vec::with_capacity(colors.len());
        for c in &colors {
            match c {
                Some((_, f)) => match self.outline_image(*f, extent) {
                    Some((v, _)) => outline_colors.push(Some(v)),
                    None => return,
                },
                None => outline_colors.push(None),
            }
        }
        let Some((outline_depth, _)) = self.outline_image(depth_format, extent) else { return };
        let bits = self.st.depth_stencil.unwrap_or_else(state::default_depth_stencil);
        let far = if matches!(state::compare((bits >> 2) & 0xf), vk::CompareOp::GREATER | vk::CompareOp::GREATER_OR_EQUAL) { 0.0 } else { 1.0 };
        let viewport = self.st.viewport;
        let o = self.outline_frame();
        let clear = !o.drawn.iter().any(|t| t.0 == size);
        if clear {
            o.drawn.push((size, far, viewport, extent));
        }
        let counting = self.occl.active.is_some();
        if counting {
            self.end_query();
        }
        let attach = |view: vk::ImageView, load: vk::AttachmentLoadOp| {
            vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::GENERAL).load_op(load).store_op(vk::AttachmentStoreOp::STORE)
        };
        let own_ca: Vec<vk::RenderingAttachmentInfo<'static>> =
            outline_colors.iter().map(|c| c.map_or_else(vk::RenderingAttachmentInfo::default, |v| attach(v, vk::AttachmentLoadOp::DONT_CARE))).collect();
        let own_load = if clear { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD };
        let own_ds = attach(outline_depth, own_load).clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: far, stencil: 0 } });
        let main_ca: Vec<vk::RenderingAttachmentInfo<'static>> =
            colors.iter().map(|c| c.map_or_else(vk::RenderingAttachmentInfo::default, |(v, _)| attach(v, vk::AttachmentLoadOp::LOAD))).collect();
        let main_ds = main_depth_view.map(|v| attach(v, vk::AttachmentLoadOp::LOAD));
        let aspects = format::aspects(depth_format);
        let (has_depth, has_stencil) = (aspects.contains(vk::ImageAspectFlags::DEPTH), aspects.contains(vk::ImageAspectFlags::STENCIL));
        let area = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: extent.0, height: extent.1 } };
        self.rec.cmd(move |d, cb| {
            let d = &d.device;
            d.cmd_end_rendering(cb);
            let mut info = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&own_ca);
            if has_depth {
                info = info.depth_attachment(&own_ds);
            }
            if has_stencil {
                info = info.stencil_attachment(&own_ds);
            }
            d.cmd_begin_rendering(cb, &info);
        });
        self.rec.op(repeat);
        self.rec.cmd(move |d, cb| {
            let d = &d.device;
            d.cmd_end_rendering(cb);
            let mut info = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&main_ca);
            if let Some(ds) = main_ds.as_ref() {
                if has_depth {
                    info = info.depth_attachment(ds);
                }
                if has_stencil {
                    info = info.stencil_attachment(ds);
                }
            }
            d.cmd_begin_rendering(cb, &info);
        });
        if counting {
            self.begin_query();
        }
    }

    /// What the frame presented now (`n`) has to outline, if anything.
    pub(super) unsafe fn outline_paint(&mut self, n: u64) -> Option<OutlinePaint> {
        self.outline_sel.as_ref()?;
        let o = self.outline.as_ref().filter(|o| o.frame == n)?;
        let (size, image, format, level, layer) = o.world?;
        let &(_, far, (vx, vy, vw, vh), extent) = o.drawn.iter().find(|t| t.0 == size)?;
        let (_, sel) = self.outline_image(format, extent)?;
        let world = self.outline_world_view(n, image, format, level, layer)?;
        Some(OutlinePaint {
            sel,
            world,
            view: [vx as f32, vy as f32, vw as f32, vh as f32],
            far,
            flip: crate::nvn::api::window_origin_mode() == 0,
        })
    }

    /// A view of a depth image's depth at `level` and `layer`, to sample in frame `n` (made each frame: the image may not
    /// outlive it; those of frames the GPU is done with go).
    unsafe fn outline_world_view(&mut self, n: u64, image: vk::Image, format: vk::Format, level: u32, layer: u32) -> Option<vk::ImageView> {
        let d = &self.dev.device;
        self.outline_world_views.retain(|&(f, v)| {
            let keep = f + 8 > n;
            if !keep {
                d.destroy_image_view(v, None);
            }
            keep
        });
        let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::DEPTH).base_mip_level(level).level_count(1).base_array_layer(layer).layer_count(1);
        let info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(range);
        let view = self.dev.device.create_image_view(&info, None).ok()?;
        self.outline_world_views.push((n, view));
        Some(view)
    }

    /// A draw's command, for the outline (outline_probe).
    pub(super) unsafe fn outline_draw(&mut self, op: &record::Op) {
        if self.outline_sel.is_some() {
            self.outline_probe(op);
        }
    }
}
