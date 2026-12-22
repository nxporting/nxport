// What is seen at a place of the game's picture: for one frame each draw the game names an object for (Cmd::Object) is
// made once more first, of that one pixel, with a fragment stage of ours that keeps the depth it is drawn at; at the end
// of the frame the depth there is read. The object seen is the one whose draw is at that depth, the last if more are.

use objc2_metal::{MTLBlitCommandEncoder, MTLBlitOption, MTLCommandEncoder, MTLOrigin, MTLSize};

use super::*;

/// Our fragment stage, and where it keeps the depth: one record per draw (offsets of a bound buffer are aligned so).
pub(super) const ENTRY: &str = "nx_pick";
const DEPTH_BUFFER: usize = 27;
const RECORD: usize = 256;
const RECORDS: usize = 8192;
const SOURCE: &str = "#include <metal_stdlib>
using namespace metal;
fragment void nx_pick(float4 at [[position]], device uint* depth [[buffer(27)]]) { depth[0] = as_type<uint>(at.z); }
";
/// How far from the depth left at the place a draw is still the one that left it: polygon offset moves depths by a fixed
/// amount (and by the slope), which the depth a fragment stage is given leaves out; up close a share of 1 - depth (about near /
/// distance in OpenGL's depths: a share of the distance) is more, as metal/outline.rs has it.
const NEAR: f32 = 1e-4;
const NEAR_SHARE: f32 = 0.003;
/// NVN depth state: the test on, always passing, writing nothing; no stencil test.
const DEPTH_UNTOUCHED: u64 = 1 | 8 << 2;

pub(super) struct Pick {
    /// The place: x right, y down, from 0 to 1.
    at: [f32; 2],
    /// The frame looked at, the frame naming began, and whether this one drew from a list recorded before.
    frame: u64,
    named_from: u64,
    unnamed: bool,
    /// The draws made of it: their object and the depth target they are of.
    probes: Vec<(u64, u64, Vec<u64>)>,
    /// Their depths, and the depth targets' at the end of the frame: (target, the place in its texels).
    depths: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    targets: Vec<(u64, Tex, usize, usize, [usize; 2], u64)>,
    finals: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    /// The GPU work of that frame (submitted by its end), and the command buffer reading the depths back.
    serial: Option<u64>,
    read: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}

impl Pick {
    pub(super) fn new(at: [f32; 2], named_from: u64) -> Self {
        let frame = presented_frames() + 1;
        Pick { at, frame, named_from, unnamed: false, probes: Vec::new(), depths: None, targets: Vec::new(), finals: None, serial: None, read: None }
    }
}

/// Our fragment stage, as the translated draws take theirs.
pub(super) fn stage(device: &super::Device) -> Option<&'static shader_cache::CachedStage> {
    static STAGE: OnceLock<Option<shader_cache::CachedStage>> = OnceLock::new();
    STAGE
        .get_or_init(|| {
            let lib = device.newLibraryWithSource_options_error(&NSString::from_str(SOURCE), None).ok()?;
            translated::register_dynamic_library(ENTRY, lib);
            Some(shader_cache::CachedStage::fragment_of_engine(ENTRY))
        })
        .as_ref()
}

impl Gfx {
    /// Before a draw: draws the pixel looked at with `draw` (with our fragment stage, see plan_draw) and keeps its depth.
    pub(super) fn pick_draw(&self, st: &mut State, draw: impl FnOnce(&Self, &mut State)) {
        let Some((x, y, w, h)) = st.viewport else { return };
        // A view of the world (colours and depth) drawn from a submitted list recorded before naming began (or in the frame
        // it began, maybe before).
        let world = !st.colors.is_empty() && st.depth.is_some();
        if world && st.pick.as_ref().is_some_and(|p| p.frame == presented_frames() && st.list_recorded <= p.named_from) {
            if let Some(p) = st.pick.as_mut() {
                p.unnamed = true;
            }
            return;
        }
        let Some(p) = st.pick.as_ref().filter(|p| p.frame == presented_frames()) else { return };
        // The views of the world have colours and depth; its shadows no colours.
        if st.object == 0 || st.colors.is_empty() || st.depth.is_none() {
            return;
        }
        let pixel = (x + (p.at[0] * w as f32) as i32, y + (p.at[1] * h as f32) as i32, 1, 1);
        let (scissor, depth_stencil) = (st.scissor, st.depth_stencil);
        if scissor.is_some_and(|(x, y, w, h)| pixel.0 < x || pixel.1 < y || pixel.0 >= x + w || pixel.1 >= y + h) {
            return;
        }
        st.scissor = Some(pixel);
        st.depth_stencil = depth_stencil & !0x7f | DEPTH_UNTOUCHED;
        st.pick_probes = true;
        draw(self, st);
        st.pick_probes = false;
        st.scissor = scissor;
        st.depth_stencil = depth_stencil;
    }

    /// The draw being made of the pixel looked at, in the open encoder: where its depth is kept.
    pub(super) fn pick_record(&self, st: &mut State) {
        let (Some(enc), Some((target, level, layer))) = (st.enc.clone(), st.enc_depth.clone()) else { return };
        let scale = st.cached_rts.as_ref().map_or(1, |c| c.scale) as f32;
        let viewport = st.viewport;
        let object = st.object;
        let storage = depth_storage(st);
        // The uniform buffers it binds: one copy of a model drawn many times at once binds its own.
        let blocks: Vec<u64> = st.uniform_buffers.iter().map(|(_, &(at, _))| at).collect();
        let Some(p) = st.pick.as_mut() else { return };
        if p.probes.len() >= RECORDS {
            return;
        }
        if p.depths.is_none() {
            p.depths = self.device.newBufferWithLength_options(RECORD * RECORDS, MTLResourceOptions::StorageModeShared);
            let Some(b) = &p.depths else { return };
            // SAFETY: a new buffer of that length.
            unsafe { std::ptr::write_bytes(b.contents().as_ptr() as *mut u8, 0xff, RECORD * RECORDS) };
        }
        let Some(buf) = p.depths.clone() else { return };
        let key = translated::root_id(&target);
        if !p.targets.iter().any(|t| t.0 == key) {
            let (x, y, w, h) = viewport.unwrap_or_default();
            let at = [(x as f32 + p.at[0] * w as f32) * scale, (y as f32 + p.at[1] * h as f32) * scale].map(|v| v.max(0.0) as usize);
            p.targets.push((key, target, level, layer, at, storage));
        }
        enc.push(issuer::Op::FBuf(buf, p.probes.len() * RECORD, DEPTH_BUFFER));
        p.probes.push((object, key, blocks));
    }

    /// At the end of the frame looked at: the depth at the place in the depth targets its draws were made against.
    pub(super) fn pick_frame_end(&self, st: &mut State) {
        // A frame that drew from a list recorded before naming began: the next one is looked at instead.
        if let Some(p) = st.pick.as_mut().filter(|p| p.frame == presented_frames() && p.unnamed) {
            (p.frame, p.unnamed) = (p.frame + 1, false);
            (p.probes, p.targets, p.depths) = (Vec::new(), Vec::new(), None);
            return;
        }
        if !st.pick.as_ref().is_some_and(|p| p.frame == presented_frames() && !p.targets.is_empty()) {
            return;
        }
        self.end_encoder_keep_clears(st);
        st.issuer.sync(); // other command-buffer use: queued encoder ops first (metal/issuer.rs)
        // The frame's work is committed by now, as a rule: then the read is a command buffer of its own, after it.
        let own = st.cur_cb.is_none();
        let Some(cb) = st.cur_cb.clone().or_else(|| self.queue.commandBuffer()) else { return };
        let Some(p) = st.pick.as_mut() else { return };
        p.finals = self.device.newBufferWithLength_options(16 * p.targets.len(), MTLResourceOptions::StorageModeShared);
        let (Some(finals), Some(blit)) = (p.finals.clone(), cb.blitCommandEncoder()) else { return };
        blit.setLabel(Some(&NSString::from_str("pick depth")));
        for (i, (_, t, level, layer, at, _)) in p.targets.iter().enumerate() {
            let (w, h) = ((t.width() >> level).max(1), (t.height() >> level).max(1));
            let origin = MTLOrigin { x: at[0].min(w - 1), y: at[1].min(h - 1), z: 0 };
            let both = matches!(t.pixelFormat(), MTLPixelFormat::Depth32Float_Stencil8);
            let option = if both { MTLBlitOption::DepthFromDepthStencil } else { MTLBlitOption::None };
            // SAFETY: one texel inside the texture, into a buffer that holds it.
            unsafe {
                blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage_options(
                    t, *layer, *level, origin, MTLSize { width: 1, height: 1, depth: 1 }, &finals, 16 * i, 16, 16, option,
                );
            }
        }
        blit.endEncoding();
        p.serial = Some(submitted_serial());
        p.read = Some(cb.clone());
        if own {
            cb.commit();
        }
    }

    /// The object seen at the place asked for (0: none) and the depth left there, once they are known.
    pub(super) fn picked(&self) -> Option<(u64, f32, Vec<u64>)> {
        let mut st = self.state.lock().unwrap();
        let main_depth = st.main_depth;
        let p = st.pick.as_mut().filter(|p| presented_frames() > p.frame)?;
        // That frame's work and the read: no later frame's.
        let serial = *p.serial.get_or_insert_with(submitted_serial);
        let read_done = p.read.as_ref().is_none_or(|cb| matches!(cb.status(), MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error));
        if completed_serial() < serial || !read_done {
            return None;
        }
        let p = st.pick.take()?;
        let (Some(depths), Some(finals)) = (&p.depths, &p.finals) else { return Some((0, 1.0, Vec::new())) };
        // SAFETY: buffers the GPU is done with, of the lengths written.
        let depth = |i: usize| unsafe { (depths.contents().as_ptr() as *const u8).add(i * RECORD).cast::<u32>().read() };
        let target_depth = |key: u64| {
            let i = p.targets.iter().position(|t| t.0 == key)?;
            let at = unsafe { (finals.contents().as_ptr() as *const u8).add(16 * i) };
            Some(match p.targets[i].1.pixelFormat() {
                MTLPixelFormat::Depth16Unorm => unsafe { at.cast::<u16>().read() as f32 / 65535.0 }.to_bits(),
                _ => unsafe { at.cast::<u32>().read() },
            })
        };
        // How far from the depth left there each draw is. A draw leaves its depth offset a little where the game has it
        // so (polygon offset, which the depth a fragment stage is given does not include).
        let off = |i: usize, key: u64| {
            let (drawn, there) = (depth(i), f32::from_bits(target_depth(key)?));
            (drawn != u32::MAX).then(|| (f32::from_bits(drawn) - there).abs() / NEAR.max((1.0 - there) * NEAR_SHARE))
        };
        // The view of the world's depth target, as the game names it; until it has, the one most draws were made against
        // (reflections and the like have others).
        // (Smaller targets made over the same memory at other times of the frame share its storage: the largest is it.)
        let named = p
            .targets
            .iter()
            .filter(|t| main_depth != 0 && t.5 == main_depth)
            .max_by_key(|t| t.1.width() * t.1.height())
            .map(|t| t.0);
        let main = named.unwrap_or_else(|| {
            let mut keys: Vec<u64> = p.probes.iter().map(|p| p.1).collect();
            keys.sort_unstable();
            keys.chunk_by(|a, b| a == b).max_by_key(|c| c.len()).map_or(0, |c| c[0])
        });
        let nearest = p
            .probes
            .iter()
            .enumerate()
            .filter(|(_, q)| q.1 == main)
            .filter_map(|(i, q)| Some((off(i, q.1)?, i)))
            .filter(|&(d, _)| d <= 1.0)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(std::cmp::Ordering::Greater));
        let there = target_depth(main).map_or(1.0, f32::from_bits);
        Some(match nearest {
            Some((_, i)) => (p.probes[i].0, there, p.probes[i].2.clone()),
            None => (0, there, Vec::new()),
        })
    }
}

/// The storage of the depth target bound now (its texture's, as recorded).
pub(super) fn depth_storage(st: &State) -> u64 {
    st.depth
        .as_ref()
        .and_then(|r| {
            // SAFETY: a texture object the recorded commands name, resolved as they were recorded.
            unsafe { super::tex_info(crate::nvn::api::resolve_texture_ref(r.texture, r.gen)) }.map(|(_, t)| t.storage as u64)
        })
        .unwrap_or(0)
}
