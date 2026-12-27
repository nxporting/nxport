// What is drawn at a place of the game's picture (the editor's click), found as agl's own picking finds it (its
// screen_pick program draws each pickable object writing its id under the depth test and its alpha test; the id left at
// the place is the object picked). For one frame each draw the game names an object for (Cmd::Object), and each it names
// none for that writes depth (the ground: what it covers is not seen), is made once more right before it, of that one
// pixel, with its own stages and the depth and stencil tests it is drawn with, writing no depth or stencil, counted into
// a visibility slot of its own: it passes where its fragment would be left there at that point of the frame. Of the draws
// into the world's depth target, the last that passed is the one seen. The world's depth at the place is read at the end
// of the frame (the editor makes the place clicked of it).

use objc2_metal::{MTLBlitCommandEncoder, MTLBlitOption, MTLCommandEncoder, MTLOrigin, MTLSize};

use super::*;

/// A pick is waiting for its frame's answer (set with State::pick, cleared when it is taken).
pub(super) static PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many draws of the frame looked at are repeated.
const PROBES: usize = 8192;
/// NVN's STENCIL_OP_KEEP, and where each face's stencil ops lie in the depth-stencil bits (fail, depth fail, pass).
const STENCIL_KEEP: u64 = 1;
const STENCIL_OPS: [u32; 6] = [7 + 4, 7 + 8, 7 + 12, 23 + 4, 23 + 8, 23 + 12];

/// NVN depth-stencil bits `bits` with their tests kept and nothing written (no depth write, every stencil op KEEP).
fn testing_only(bits: u64) -> u64 {
    STENCIL_OPS.iter().fold(bits & !(1 << 1), |b, &at| b & !(0xf << at) | STENCIL_KEEP << at)
}

/// Whether NVN depth-stencil bits `bits` leave a drawn fragment's depth (the test on, and the write).
fn writes_depth(bits: u64) -> bool {
    bits & 3 == 3
}

pub(super) struct Pick {
    /// The place: x right, y down, from 0 to 1.
    at: [f32; 2],
    /// The frame looked at, the frame naming began, and whether this one drew from a list recorded before.
    frame: u64,
    named_from: u64,
    unnamed: bool,
    /// The draws made of it: their object, the visibility slot they were counted in, the depth target they are of, and the
    /// uniform buffers they bound (one copy of a model drawn many times at once binds its own).
    probes: Vec<(u64, usize, u64, Vec<u64>)>,
    /// The depth targets at the end of the frame: (target, the place in its texels).
    targets: Vec<(u64, Tex, usize, usize, [usize; 2], u64)>,
    finals: Option<Retained<ProtocolObject<dyn MTLBuffer>>>,
    /// The GPU work of that frame (submitted by its end), and the command buffer reading the depths back.
    serial: Option<u64>,
    read: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}

impl Pick {
    pub(super) fn new(at: [f32; 2], named_from: u64) -> Self {
        let frame = presented_frames() + 1;
        Pick { at, frame, named_from, unnamed: false, probes: Vec::new(), targets: Vec::new(), finals: None, serial: None, read: None }
    }
}

impl Gfx {
    /// Before a draw: the same draw of the pixel looked at, writing nothing, counted (see the top of this file).
    pub(super) fn pick_draw(&self, st: &mut State, draw: impl FnOnce(&Self, &mut State)) {
        if st.rasterizer_discard {
            return;
        }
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
        let covers = st.object != 0 || writes_depth(st.depth_stencil);
        if !covers || st.colors.is_empty() || st.depth.is_none() || p.probes.len() >= PROBES {
            return;
        }
        let pixel = (x + (p.at[0] * w as f32) as i32, y + (p.at[1] * h as f32) as i32, 1, 1);
        let (scissor, depth_stencil) = (st.scissor, st.depth_stencil);
        if scissor.is_some_and(|(x, y, w, h)| pixel.0 < x || pixel.1 < y || pixel.0 >= x + w || pixel.1 >= y + h) {
            return;
        }
        st.scissor = Some(pixel);
        st.depth_stencil = testing_only(depth_stencil);
        st.pick_probes = true;
        draw(self, st);
        st.pick_probes = false;
        st.scissor = scissor;
        st.depth_stencil = depth_stencil;
        // The game's own count goes on where it was.
        if let Some(enc) = &st.enc {
            enc.push(match st.occl.cur {
                Some(c) => issuer::Op::Visibility(objc2_metal::MTLVisibilityResultMode::Counting, c * 8),
                None => issuer::Op::Visibility(objc2_metal::MTLVisibilityResultMode::Disabled, 0),
            });
        }
    }

    /// The draw being made of the pixel looked at, in the open encoder: counted into a slot of its own.
    pub(super) fn pick_record(&self, st: &mut State) {
        let (Some(enc), Some((target, level, layer))) = (st.enc.clone(), st.enc_depth.clone()) else { return };
        let scale = st.cached_rts.as_ref().map_or(1, |c| c.scale) as f32;
        let viewport = st.viewport;
        let object = st.object;
        let storage = depth_storage(st);
        let blocks: Vec<u64> = st.uniform_buffers.iter().map(|(_, &(at, _))| at).collect();
        let slot = st.occl.take_slot();
        let Some(p) = st.pick.as_mut() else { return };
        let key = translated::root_id(&target);
        if !p.targets.iter().any(|t| t.0 == key) {
            let (x, y, w, h) = viewport.unwrap_or_default();
            let at = [(x as f32 + p.at[0] * w as f32) * scale, (y as f32 + p.at[1] * h as f32) * scale].map(|v| v.max(0.0) as usize);
            p.targets.push((key, target, level, layer, at, storage));
        }
        enc.push(issuer::Op::Visibility(objc2_metal::MTLVisibilityResultMode::Counting, slot * 8));
        p.probes.push((object, slot, key, blocks));
    }

    /// At the end of the frame looked at: the depth at the place in the depth targets its draws were made against.
    pub(super) fn pick_frame_end(&self, st: &mut State) {
        // A frame that drew from a list recorded before naming began: the next one is looked at instead.
        if let Some(p) = st.pick.as_mut().filter(|p| p.frame == presented_frames() && p.unnamed) {
            (p.frame, p.unnamed) = (p.frame + 1, false);
            (p.probes, p.targets) = (Vec::new(), Vec::new());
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
        // Asked every frame from the game's thread: the renderer's state (held while it encodes) only while a pick waits.
        if !PENDING.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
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
        PENDING.store(false, std::sync::atomic::Ordering::Release);
        let counts = st.occl.buf.clone();
        let (Some(finals), Some(counts)) = (&p.finals, counts) else { return Some((0, 1.0, Vec::new())) };
        // SAFETY: buffers the GPU is done with, of the lengths written.
        let samples = |slot: usize| unsafe { (counts.contents().as_ptr() as *const u64).add(slot).read() };
        let target_depth = |key: u64| {
            let i = p.targets.iter().position(|t| t.0 == key)?;
            let at = unsafe { (finals.contents().as_ptr() as *const u8).add(16 * i) };
            Some(match p.targets[i].1.pixelFormat() {
                MTLPixelFormat::Depth16Unorm => unsafe { at.cast::<u16>().read() as f32 / 65535.0 },
                _ => unsafe { at.cast::<f32>().read() },
            })
        };
        // The view of the world's depth target, as the game names it; until it has, the one most draws were made against
        // (reflections and the like have others). Smaller targets made over the same memory at other times of the frame
        // share its storage: the largest is it.
        let named = p
            .targets
            .iter()
            .filter(|t| main_depth != 0 && t.5 == main_depth)
            .max_by_key(|t| t.1.width() * t.1.height())
            .map(|t| t.0);
        let main = named.unwrap_or_else(|| {
            let mut keys: Vec<u64> = p.probes.iter().map(|q| q.2).collect();
            keys.sort_unstable();
            keys.chunk_by(|a, b| a == b).max_by_key(|c| c.len()).map_or(0, |c| c[0])
        });
        let seen = p.probes.iter().rev().find(|q| q.2 == main && samples(q.1) > 0);
        let there = target_depth(main).unwrap_or(1.0);
        Some(match seen {
            Some(q) => (q.0, there, q.3.clone()),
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
