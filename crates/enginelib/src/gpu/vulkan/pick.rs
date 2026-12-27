// What is drawn at a place of the game's picture (the editor's click), found as agl's own picking finds it: agl's
// screen_pick program draws each pickable object writing its id, under the depth test and its alpha test, and the id
// left at the place is the object picked. Here the pickable objects are the draws the game names an object for
// (Cmd::Object), and those it names none for that write depth (the ground: what it covers is not seen), into the
// world's view: the depth texture, made over the memory the game's view record names, that the world was drawn into by
// the time the game's pass reading it begins (Cmd::MainViewDepth). For one frame each such draw into that memory is
// made once more, the same draw with its own stages, into a pick pass of one pixel at the place: colour images of its
// own, and a depth image per texture drawn into over that memory, cleared to the far value before its first draw, so
// the depth test runs among that view's draws only. Each repeat is counted by an occlusion query: a draw whose fragment
// passed would have left its id there, so the last of the world's that passed is the object picked. The game's fragment
// stages run, so what they discard is not picked. The world's depth at the place is read at the end of that frame (the
// editor makes the place clicked of it).

use super::*;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// How many draws of the frame looked at can be repeated.
const PROBES: u32 = 8192;

// What the editor asks and is answered, without the context's lock (held through each submit's recording; the editor
// asks each frame from the game's thread): the place to look at, what was seen, the world's view as the game names it
// (its depth target's storage and its viewport), and whether a look is under way.
static ASKED: Mutex<Option<([f32; 2], u64)>> = Mutex::new(None);
static SEEN: Mutex<Option<(u64, f32, Vec<u64>)>> = Mutex::new(None);
static MAIN: Mutex<Option<usize>> = Mutex::new(None);
static LOOKING: AtomicBool = AtomicBool::new(false);

/// Looks at `at` (x right, y down, from 0 to 1) in a coming frame drawn wholly from lists recorded after the frame
/// `named_from` (the one naming began in). False while another look is under way.
pub fn pick_object(at: [f32; 2], named_from: u64) -> bool {
    if LOOKING.swap(true, Ordering::AcqRel) {
        return false;
    }
    *ASKED.lock().unwrap() = Some((at, named_from));
    true
}

/// The object seen at the place asked for (0: none), the depth left there, and the uniform buffers that draw bound,
/// once known.
pub fn picked_object() -> Option<(u64, f32, Vec<u64>)> {
    SEEN.lock().unwrap().take()
}

/// The world's depth memory, as the game's view record names it: its storage.
pub fn set_main_depth(storage: u64) {
    *MAIN.lock().unwrap() = (storage != 0).then_some(storage as usize);
}

/// The world's depth memory as last named (outline.rs).
pub(super) fn main_storage() -> Option<usize> {
    *MAIN.lock().unwrap()
}

pub(super) struct Pick {
    /// The place: x right, y down, from 0 to 1.
    at: [f32; 2],
    /// The frame looked at (counted as presented_frames counts it), and whether its queries were reset.
    frame: u64,
    named_from: u64,
    /// Whether a view of the world was drawn from a list recorded before naming began (the next frame is looked at).
    unnamed: bool,
    reset: bool,
    /// The draws repeated, in order: their object, the uniform buffers they bind, the size of the depth texture they drew
    /// into, their viewport, and where that texture's depth is at the place (image, format, level, layer, texel).
    probes: Vec<Probe>,


    /// Whether a named draw into the world's memory was multisampled (not looked at).
    multisampled: bool,
    /// The size of the texture last drawn into over the world's depth memory, and, once the game's pass that reads the
    /// world's depth begins (Cmd::MainViewDepth), the size of the world's depth texture.
    last_size: Option<(i32, i32)>,
    world_size: Option<(i32, i32)>,
}

struct Probe {
    object: u64,
    blocks: Vec<u64>,
    size: (i32, i32),
    viewport: (i32, i32, i32, i32),
    depth_at: (vk::Image, vk::Format, u32, u32, (i32, i32)),
}

/// A one-pixel image of the pick pass, of one format.
pub(super) struct PickImage {
    format: vk::Format,
    /// The depth texture size its depth stands for (depth images: one per texture drawn over the world's memory).
    of: Option<(i32, i32)>,
    image: vk::Image,
    view: vk::ImageView,
    _memory: vk::DeviceMemory,
}

impl Ctx {
    fn recording_frame() -> u64 {
        super::super::VULKAN.frames.load(Ordering::Relaxed) + 1
    }

    /// At the start of a submit's recording (outside any render pass): a place asked for is looked at in the frame being
    /// recorded, its queries reset here, in that frame's first submit.
    pub(super) fn pick_submit_begin(&mut self) {
        let frame = Self::recording_frame();
        if self.pick.is_none() {
            let Some((at, named_from)) = ASKED.lock().unwrap().take() else { return };
            if self.pick_pool == vk::QueryPool::null() {
                let info = vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::OCCLUSION).query_count(PROBES);
                self.pick_pool = unsafe { self.dev.device.create_query_pool(&info, None) }.unwrap_or(vk::QueryPool::null());
            }
            if self.pick_pool == vk::QueryPool::null() {
                *SEEN.lock().unwrap() = Some((0, 1.0, Vec::new()));
                LOOKING.store(false, Ordering::Release);
                return;
            }
            self.pick = Some(Pick { at, frame, named_from, unnamed: false, reset: false, probes: Vec::new(), multisampled: false, last_size: None, world_size: None });
        }
        let Some(p) = self.pick.as_mut().filter(|p| p.frame == frame && !p.reset) else { return };
        p.reset = true;
        let pool = self.pick_pool;
        self.rec.cmd(move |d, cb| unsafe { d.device.cmd_reset_query_pool(cb, pool, 0, PROBES) });
    }

    /// The pick pass's one-pixel colour image of `format`.
    unsafe fn pick_image(&mut self, format: vk::Format) -> Option<vk::ImageView> {
        self.pick_image_of(format, None)
    }

    /// The pick pass's one-pixel image of `format`, for the depth texture of size `of` if given (made at its first use, in
    /// the GENERAL layout).
    unsafe fn pick_image_of(&mut self, format: vk::Format, of: Option<(i32, i32)>) -> Option<vk::ImageView> {
        if let Some(i) = self.pick_images.iter().find(|i| i.format == format && i.of == of) {
            return Some(i.view);
        }
        let aspects = format::aspects(format);
        let usage = if aspects.contains(vk::ImageAspectFlags::DEPTH) || aspects.contains(vk::ImageAspectFlags::STENCIL) {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
        } else {
            vk::ImageUsageFlags::COLOR_ATTACHMENT
        };
        let d = &self.dev.device;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width: 1, height: 1, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage);
        let image = d.create_image(&info, None).ok()?;
        let memory = self.dev.alloc(d.get_image_memory_requirements(image), vk::MemoryPropertyFlags::DEVICE_LOCAL).ok()?;
        d.bind_image_memory(image, memory, 0).ok()?;
        let range = vk::ImageSubresourceRange::default().aspect_mask(aspects).level_count(1).layer_count(1);
        let view = d
            .create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(range), None)
            .ok()?;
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
        self.pick_images.push(PickImage { format, of, image, view, _memory: memory });
        Some(view)
    }

    /// Before a draw (`op`, its draw command) in the frame looked at: when it names an object and draws into the world's
    /// view, the same draw into the pick pass, counted by a query.
    pub(super) unsafe fn pick_probe(&mut self, op: &record::Op) {
        let frame = Self::recording_frame();
        let Some(p) = self.pick.as_ref().filter(|p| p.frame == frame && p.reset) else { return };
        // A view of the world (colours and depth) drawn from a submitted list recorded before naming began (or in the frame it
        // began, maybe before): the next frame is looked at instead.
        if self.pass.as_ref().is_some_and(|pass| pass.depth.is_some() && pass.colors.iter().any(Option::is_some)) && self.st.list_recorded <= p.named_from {
            if let Some(p) = self.pick.as_mut() {
                p.unnamed = true;
            }
            return;
        }
        let bits = self.st.depth_stencil.unwrap_or_else(state::default_depth_stencil);
        if (self.st.object == 0 && bits & 3 != 3) || p.probes.len() as u32 >= PROBES {
            return;
        }
        let Some(main_storage) = *MAIN.lock().unwrap() else { return };
        let Some(pass) = self.pass.as_ref() else { return };
        let (Some(&depth_image), Some((_, depth_format)), Some((storage, level, layer, size))) = (pass.images.last(), pass.depth, pass.depth_at) else {
            return;
        };
        // Into the world's depth memory, as the game's view record names it. Other textures are made over that memory at
        // other times of the frame; which one is the world's is known at Cmd::MainViewDepth, so each texture's draws get a
        // pick depth of their own, and the world's are looked at when the frame ends.
        if storage != main_storage {
            return;
        }
        if pass.samples != vk::SampleCountFlags::TYPE_1 {
            if let Some(p) = self.pick.as_mut() {
                p.multisampled = true;
            }
            return;
        }
        let (vx, vy, vw, vh) = self.st.viewport;
        if vw <= 0 || vh <= 0 {
            return;
        }
        // y down in the picture: NVN's LOWER_LEFT window origin keeps the bottom row first in memory (window.rs flips it
        // on the way out).
        let x = vx + (p.at[0] * vw as f32) as i32;
        let y = if crate::nvn::api::window_origin_mode() == 0 { vy + ((1.0 - p.at[1]) * vh as f32) as i32 } else { vy + (p.at[1] * vh as f32) as i32 };
        if x < 0 || y < 0 || x >= pass.extent.0 as i32 || y >= pass.extent.1 as i32 {
            return;
        }
        if self.st.scissor.is_some_and(|(sx, sy, sw, sh)| x < sx || y < sy || x >= sx + sw || y >= sy + sh) {
            return;
        }
        let repeat = match *op {
            record::Op::Draw(a, b, c, d) => record::Op::Draw(a, b, c, d),
            record::Op::DrawIndexed(a, b, c, d, e) => record::Op::DrawIndexed(a, b, c, d, e),
            _ => return,
        };
        // The game's attachments, to go on with after the repeat; the pick pass's, of the same formats.
        let colors: Vec<Option<(vk::ImageView, vk::Format)>> = pass.colors.iter().map(|c| c.map(|(v, f, _)| (v, f))).collect();
        let (main_depth_view, extent) = (pass.depth.map(|(v, _)| v), pass.extent);
        let mut pick_colors = Vec::with_capacity(colors.len());
        for c in &colors {
            pick_colors.push(match c {
                Some((_, f)) => Some(self.pick_image(*f)),
                None => None,
            });
        }
        let Some(pick_depth) = self.pick_image_of(depth_format, Some(size)) else { return };
        if pick_colors.iter().any(|c| matches!(c, Some(None))) {
            return;
        }
        // The far value of the draw's depth test: what passes every first fragment.
        let far = if matches!(state::compare((bits >> 2) & 0xf), vk::CompareOp::GREATER | vk::CompareOp::GREATER_OR_EQUAL) { 0.0 } else { 1.0 };
        let mut blocks: Vec<u64> = self.st.uniforms.fixed.iter().flatten().flatten().map(|&(at, _)| at).collect();
        blocks.extend(self.st.uniforms.rest.values().map(|&(at, _)| at));
        let (pool, scissor, viewport) = (self.pick_pool, self.cur_scissor, self.cur_viewport);
        let Some(p) = self.pick.as_mut() else { return };
        let q = p.probes.len() as u32;
        let clear = !p.probes.iter().any(|o| o.size == size);
        p.probes.push(Probe { object: self.st.object, blocks, size, viewport: self.st.viewport, depth_at: (depth_image, depth_format, level, layer, (x, y)) });
        let aspects = format::aspects(depth_format);
        let flags = if self.dev.precise_occlusion { vk::QueryControlFlags::PRECISE } else { vk::QueryControlFlags::empty() };
        // One occlusion query may be active at a time: a counter of the game's that is counting is ended around ours and
        // goes on in a query of its own, whose samples add to it (inflight.rs), so the game counts what it counted.
        let counting = self.occl.active.is_some();
        if counting {
            self.end_query();
        }
        let attach = |view: vk::ImageView, load: vk::AttachmentLoadOp| {
            vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::GENERAL).load_op(load).store_op(vk::AttachmentStoreOp::STORE)
        };
        let pick_ca: Vec<vk::RenderingAttachmentInfo<'static>> =
            pick_colors.iter().map(|c| c.flatten().map_or_else(vk::RenderingAttachmentInfo::default, |v| attach(v, vk::AttachmentLoadOp::DONT_CARE))).collect();
        let pick_load = if clear { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD };
        let pick_ds = attach(pick_depth, pick_load).clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: far, stencil: 0 } });
        let main_ca: Vec<vk::RenderingAttachmentInfo<'static>> =
            colors.iter().map(|c| c.map_or_else(vk::RenderingAttachmentInfo::default, |(v, _)| attach(v, vk::AttachmentLoadOp::LOAD))).collect();
        let main_ds = main_depth_view.map(|v| attach(v, vk::AttachmentLoadOp::LOAD));
        let (has_depth, has_stencil) = (aspects.contains(vk::ImageAspectFlags::DEPTH), aspects.contains(vk::ImageAspectFlags::STENCIL));
        // The draw's viewport moved so the place is the pick pass's one pixel.
        let mut moved = viewport;
        moved.x -= x as f32;
        moved.y -= y as f32;
        let one = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: 1, height: 1 } };
        self.rec.cmd(move |d, cb| {
            let d = &d.device;
            d.cmd_end_rendering(cb);
            let mut info = vk::RenderingInfo::default().render_area(one).layer_count(1).color_attachments(&pick_ca);
            if has_depth {
                info = info.depth_attachment(&pick_ds);
            }
            if has_stencil {
                info = info.stencil_attachment(&pick_ds);
            }
            d.cmd_begin_rendering(cb, &info);
            d.cmd_set_viewport(cb, 0, &[moved]);
            d.cmd_set_scissor(cb, 0, &[one]);
            d.cmd_begin_query(cb, pool, q, flags);
        });
        self.rec.op(repeat);
        self.rec.cmd(move |d, cb| {
            let d = &d.device;
            d.cmd_end_query(cb, pool, q);
            d.cmd_end_rendering(cb);
            let area = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: extent.0, height: extent.1 } };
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
            d.cmd_set_viewport(cb, 0, &[viewport]);
            d.cmd_set_scissor(cb, 0, &[scissor]);
        });
        if counting {
            self.begin_query();
        }
    }

    /// At the present of frame `n`: when it is the frame looked at, what was seen there.
    pub unsafe fn pick_frame_end(&mut self, n: u64) {
        let Some(p) = self.pick.as_mut().filter(|p| p.frame == n) else { return };
        if p.unnamed {
            // A view of the world was drawn from a list recorded before naming began: the next frame is looked at, its
            // queries reset in its first submit.
            *p = Pick { at: p.at, frame: n + 1, named_from: p.named_from, unnamed: false, reset: false, probes: Vec::new(), multisampled: false, last_size: None, world_size: None };
            return;
        }
        if !p.reset {
            // No submit began in that frame: the next one is looked at.
            p.frame = n + 1;
            return;
        }
        let Some(p) = self.pick.take() else { return };
        let seen = self.seen(&p);
        *SEEN.lock().unwrap() = Some(seen);
        LOOKING.store(false, Ordering::Release);
    }

    /// What a look saw, once its frame's work is done: the last draw whose repeat passed.
    unsafe fn seen(&self, p: &Pick) -> (u64, f32, Vec<u64>) {
        let count = p.probes.len();
        let mut passed = vec![0u64; count];
        if count > 0 {
            let flags = vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT;
            if self.dev.device.get_query_pool_results(self.pick_pool, 0, &mut passed, flags).is_err() {
                return (0, 1.0, Vec::new());
            }
        }
        // The world's draws: into the texture the world's depth was drawn in by the time the game's pass reading it began.
        // They are of one view, at one rectangle; draws at more than one are of more than one view, whose pixels at the
        // place are not the same place, and nothing is picked from that frame.
        let world: Vec<usize> = (0..count).filter(|&i| Some(p.probes[i].size) == p.world_size).collect();
        let mut rects: Vec<(i32, i32, i32, i32)> = world.iter().filter(|&&i| p.probes[i].object != 0).map(|&i| p.probes[i].viewport).collect();
        rects.sort_unstable();
        rects.dedup();
        let seen = world.iter().rev().copied().find(|&i| passed[i] > 0).filter(|_| rects.len() == 1).filter(|&i| p.probes[i].object != 0);
        let depth = world.first().and_then(|&i| self.depth_texel(p.probes[i].depth_at)).unwrap_or(1.0);
        let mut others: Vec<(i32, i32)> = p.probes.iter().map(|q| q.size).filter(|&s| Some(s) != p.world_size).collect();
        others.sort_unstable();
        others.dedup();
        println!(
            "[vulkan] pick at ({:.3}, {:.3}): world depth {:?}, {} of its draws repeated at {:?}, {} passed, seen {:#x}, depth {depth:.6}; other textures over its memory {:?}{}",
            p.at[0],
            p.at[1],
            p.world_size,
            world.len(),
            rects,
            world.iter().filter(|&&i| passed[i] > 0).count(),
            seen.map_or(0, |i| p.probes[i].object),
            others,
            if p.multisampled { " (multisampled draws not looked at)" } else { "" }
        );
        match seen {
            Some(i) => (p.probes[i].object, depth, p.probes[i].blocks.clone()),
            None => (0, depth, Vec::new()),
        }
    }

    /// The depth stored at a texel of a depth target (0 to 1), read after all work submitted before.
    unsafe fn depth_texel(&self, (image, format, level, layer, (x, y)): (vk::Image, vk::Format, u32, u32, (i32, i32))) -> Option<f32> {
        let buf = self.dev.host_buffer(16, vk::BufferUsageFlags::TRANSFER_DST).ok()?;
        let b = buf.buffer;
        self.dev
            .one_shot(|cb| {
                let d = &self.dev.device;
                // All work submitted before (the frame's depth writes) first.
                let all = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::MEMORY_WRITE).dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
                d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &all, &[], &[]);
                let region = vk::BufferImageCopy::default()
                    .image_subresource(
                        vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::DEPTH).mip_level(level).base_array_layer(layer).layer_count(1),
                    )
                    .image_offset(vk::Offset3D { x, y, z: 0 })
                    .image_extent(vk::Extent3D { width: 1, height: 1, depth: 1 });
                d.cmd_copy_image_to_buffer(cb, image, vk::ImageLayout::GENERAL, b, &[region]);
            })
            .ok()?;
        let at = buf.ptr as *const u8;
        let v = match format {
            vk::Format::D16_UNORM | vk::Format::D16_UNORM_S8_UINT => at.cast::<u16>().read_unaligned() as f32 / 65535.0,
            vk::Format::X8_D24_UNORM_PACK32 | vk::Format::D24_UNORM_S8_UINT => (at.cast::<u32>().read_unaligned() & 0xff_ffff) as f32 / 16_777_215.0,
            _ => at.cast::<f32>().read_unaligned(),
        };
        self.dev.free_host_buffer(&buf);
        Some(v)
    }

    /// A draw's command: repeated into the pick pass first in the frame looked at (pick_probe).
    pub(super) unsafe fn draw_op(&mut self, op: record::Op) {
        if self.pick.is_some() {
            self.pick_probe(&op);
        }
        self.outline_draw(&op);
        self.rec.op(op);
    }
}

impl Ctx {
    /// A render pass was made: in the frame looked at, the size of a texture drawn into over the world's depth memory.
    pub(super) fn pick_pass_begun(&mut self) {
        let frame = Self::recording_frame();
        let Some(p) = self.pick.as_mut().filter(|p| p.frame == frame) else { return };
        let Some(main_storage) = *MAIN.lock().unwrap() else { return };
        if let Some((storage, _, _, size)) = self.pass.as_ref().and_then(|pass| pass.depth_at) {
            if storage == main_storage {
                p.last_size = Some(size);
            }
        }
    }

    /// Cmd::MainViewDepth: the game's pass that reads the world's depth begins; the texture last drawn into over that
    /// memory is the world's.
    pub(super) fn pick_main_view_depth(&mut self) {
        let frame = Self::recording_frame();
        if let Some(p) = self.pick.as_mut().filter(|p| p.frame == frame && p.world_size.is_none()) {
            p.world_size = p.last_size;
        }
    }
}
