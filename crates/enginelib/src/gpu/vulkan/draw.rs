// Draws: the pipeline for the bound state, the resources each stage's bindings name, vertex and index buffers.

use super::*;
use sass2spv::accessor::{BufferElement, BufferTexture};

const DRIVER_CBUF_SIZE: usize = 0x1000;

/// One draw's or dispatch's descriptors: (binding, type, buffer) and (binding, type, images).
#[derive(Default, Clone)]
pub(super) struct DescWrites {
    pub(super) buffers: smallvec::SmallVec<[(u32, vk::DescriptorType, vk::DescriptorBufferInfo); 24]>,
    pub(super) images: smallvec::SmallVec<[(u32, vk::DescriptorType, smallvec::SmallVec<[vk::DescriptorImageInfo; 1]>); 24]>,
    /// Buffer textures: the descriptor type and the view of the memory.
    pub(super) texels: smallvec::SmallVec<[(u32, vk::DescriptorType, vk::BufferView); 2]>,
}

/// Writes `w` into `set`, or pushes it into `cb` for `push` (bind point, layout). Dynamic uniform buffers are written at
/// offset 0 (their offsets are bound with the set).
pub(super) unsafe fn write_set(dev: &Dev, cb: vk::CommandBuffer, set: vk::DescriptorSet, w: &DescWrites, push: Option<(vk::PipelineBindPoint, vk::PipelineLayout)>) {
    let bi: smallvec::SmallVec<[[vk::DescriptorBufferInfo; 1]; 32]> = w
        .buffers
        .iter()
        .map(|b| if b.1 == vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC { [vk::DescriptorBufferInfo { offset: 0, ..b.2 }] } else { [b.2] })
        .collect();
    let views: smallvec::SmallVec<[[vk::BufferView; 1]; 2]> = w.texels.iter().map(|t| [t.2]).collect();
    let mut writes: smallvec::SmallVec<[vk::WriteDescriptorSet; 64]> = w
        .buffers
        .iter()
        .zip(&bi)
        .map(|((binding, ty, _), info)| vk::WriteDescriptorSet::default().dst_set(set).dst_binding(*binding).descriptor_type(*ty).buffer_info(info))
        .collect();
    for (binding, ty, infos) in &w.images {
        writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(*binding).descriptor_type(*ty).image_info(infos));
    }
    for ((binding, ty, _), view) in w.texels.iter().zip(&views) {
        writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(*binding).descriptor_type(*ty).texel_buffer_view(view));
    }
    match push {
        Some((point, layout)) => {
            if let Some(p) = &dev.push {
                p.ext.cmd_push_descriptor_set(cb, point, layout, 0, &writes);
            }
        }
        None => dev.device.update_descriptor_sets(&writes, &[]),
    }
}
/// The support buffer with the constant buffer bound sizes (sass2spv::accessor::Host::cbuf_limits).
const SUPPORT_SIZE: usize = sass2spv::translation::properties::SUPPORT_SAMPLER_SLOTS_OFFSET
    + 16 * sass2spv::translation::properties::SUPPORT_SAMPLER_SLOTS_COUNT as usize;

/// The support buffer's constant part: render scales of 1 for every texture (no resolution scaling).
fn support_template() -> &'static [u8; SUPPORT_SIZE] {
    static T: std::sync::OnceLock<[u8; SUPPORT_SIZE]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut s = [0u8; SUPPORT_SIZE];
        for i in 0..73 {
            s[192 + i * 16..196 + i * 16].copy_from_slice(&1.0f32.to_le_bytes());
        }
        s
    })
}

/// Largest vertex stream kept repacked across submits.
const REPACK_CACHE_MAX: usize = 8 << 20;

/// How many of the `n` elements a draw fetches from stream `v` a repacked copy holds, of which the game bound `size` bytes.
/// Elements that start past them read zero: the device's bounds check gives that (`zero_past`), else zeros in the copy,
/// which is at most `max` bytes.
fn repacked_elements(v: &VStream, size: usize, n: usize, base_instance: usize, zero_past: bool, max: usize) -> usize {
    let n = n.min(max / v.stride.max(1) as usize);
    if !zero_past || v.src_stride == 0 {
        return n;
    }
    let source = size.div_ceil(v.src_stride as usize);
    let elements = match source.checked_sub(base_instance) {
        // Past the base instance, `divisor` elements share each source element.
        Some(after) if v.per_instance && v.divisor > 1 => base_instance.saturating_add(after.saturating_mul(v.divisor as usize)),
        _ => source,
    };
    n.min(elements)
}

/// A uniform buffer's copy for a stage reading its first `extent` bytes at literal offsets (negative: it indexes at run
/// time, any of them), of which the game bound `bound`: the bytes to copy, and the copy's size. Reads past the bound
/// size are zeros.
fn uniform_copy(extent: i32, bound: usize) -> (usize, usize) {
    match usize::try_from(extent) {
        Ok(e) => {
            let e = e.clamp(16, UNIFORM_MAX);
            (e.min(bound), e)
        }
        Err(_) => (bound, bound),
    }
}

/// The largest uniform buffer NVN binds.
const UNIFORM_MAX: usize = 0x10000;

#[cfg(test)]
mod repacked_elements_tests {
    use super::{repacked_elements, VStream};

    fn stream(src_stride: u32, divisor: u32) -> VStream {
        VStream { stream: 0, stride: 16, src_stride, divisor, per_instance: divisor != 0, repack: true, attrs: Vec::new() }
    }

    #[test]
    fn a_copy_ends_with_the_bound_bytes_where_the_device_reads_zeros_past_it() {
        let n = |v: &VStream, elements, base, zero_past| repacked_elements(v, 100, elements, base, zero_past, 1 << 20);
        let v = stream(12, 0);
        assert_eq!(n(&v, 4, 0, true), 4, "only what is drawn");
        assert_eq!(n(&v, u32::MAX as usize, 0, true), 9, "100 bytes bound, the ninth element in part");
        assert_eq!(n(&v, 50, 0, false), 50, "zeros in the copy");
        assert_eq!(n(&v, u32::MAX as usize, 0, false), 1 << 16, "at most the device's largest allocation");
        // Element b + i reads source element b + i / 3: the last one bound is 8.
        assert_eq!(n(&stream(12, 3), 1000, 2, true), 2 + 7 * 3);
        assert_eq!(n(&stream(12, 3), 1000, 20, true), 9, "the base instance is past the bound size");
        assert_eq!(n(&stream(0, 0), 50, 0, true), 50, "no stride: every element is the first");
    }
}

#[cfg(test)]
mod uniform_copy_tests {
    use super::uniform_copy;

    #[test]
    fn reads_past_the_bound_size_are_covered_by_zeros() {
        assert_eq!(uniform_copy(256, 64), (64, 256), "64 bytes bound, 256 read");
        assert_eq!(uniform_copy(64, 256), (64, 64), "only what is read is copied");
        assert_eq!(uniform_copy(4, 4), (4, 16));
        assert_eq!(uniform_copy(-1, 4096), (4096, 4096), "indexed at run time: all of it");
        assert_eq!(uniform_copy(1 << 20, 0x10000), (0x10000, 0x10000));
    }
}

/// `n` elements of guest memory at `a`, which need not be aligned for them.
unsafe fn guest_values<T: Copy>(a: usize, n: usize) -> impl Iterator<Item = T> {
    let p = a as *const T;
    (0..n).map(move |i| unsafe { std::ptr::read_unaligned(p.add(i)) })
}

/// A vertex stream repacked for all its elements, with the hash of its guest bytes then and the last frame a draw
/// used it.
pub(in crate::gpu::vulkan) struct RepackedStream {
    pub(super) buf: crate::gpu::vulkan::device::HostBuffer,
    elems: usize,
    token: u64,
    pub(super) used: u64,
}

/// A vertex attribute as the pipeline reads it, and where its data is in the guest's stream.
#[derive(Clone, Copy, Hash)]
pub(super) struct VAttr {
    location: u32,
    format: i32,
    offset: u32,
    src_offset: u32,
    /// Bytes in the stream the pipeline reads, and in the guest's.
    size: u32,
    src_size: u32,
    /// Integers of 10, 10, 10 and 2 bits the device cannot fetch, as 16-bit ones (signed or not) in the repacked stream.
    unpack: Option<bool>,
}

impl VAttr {
    /// Copies the attribute of the element at `s` in the guest's stream to `d` in the repacked one. Past the bound size reads
    /// zero (NVN bounds-checks vertex fetches).
    fn copy(&self, src: &[u8], s: usize, dst: &mut [u8], d: usize) {
        let (s, d) = (s + self.src_offset as usize, d + self.offset as usize);
        let Some(rest) = src.get(s..) else { return };
        let len = (self.src_size as usize).min(rest.len());
        match self.unpack {
            Some(signed) => {
                let mut word = [0u8; 4];
                word[..len].copy_from_slice(&rest[..len]);
                let wide = crate::gpu::packed_vertex::unpack_integers(u32::from_le_bytes(word), signed);
                dst[d..d + 8].copy_from_slice(&wide.to_le_bytes());
            }
            None => dst[d..d + len].copy_from_slice(&rest[..len]),
        }
    }
}

/// A vertex stream as the pipeline reads it.
#[derive(Clone, Hash)]
pub(in crate::gpu::vulkan) struct VStream {
    stream: u32,
    stride: u32,
    src_stride: u32,
    divisor: u32,
    per_instance: bool,
    /// Copied into an aligned layout (`stride`, the attributes' `offset`) instead of bound in place.
    repack: bool,
    attrs: Vec<VAttr>,
}
/// The constant buffer NVN keeps bound texture and image handles in: handles a shader reads from it are the bound
/// tables (the Metal backend reads every handle from them).
const TEXTURE_TABLE_CBUF: i32 = 2;

/// The texture handle a stage's texture names (`h`: the texture's word in bits 0-13, a separate sampler's word in bits
/// 14-27, the handle type in bits 28-31) for array element `j`, as the Metal backend reads it (translated/binding.rs
/// texture_handle). From the bound table (`cbuf_slot` < 0 or the table's slot in its low 16 bits, `table` by bound
/// index): combined textures from word 8, separate textures from word 90, separate samplers from word 346. Else from
/// constant buffers: the texture's slot in the low 16 bits, the sampler's plus one in the high 16 (0: the same). A type
/// 1 or 2 handle ORs the sampler's word in (type 2 shifted by 20).
fn texture_handle(
    table: &dyn Fn(i32) -> Option<u64>,
    cbuf: &mut dyn FnMut(i32) -> Option<&'static [u8]>,
    cbuf_slot: i32,
    h: i32,
    j: i32,
) -> Option<u64> {
    let h = h as u32;
    let (tex_word, sampler_word, ty) = ((h & 0x3fff) + 2 * j as u32, (h >> 14) & 0x3fff, h >> 28);
    let (handle, sampler) = if cbuf_slot < 0 || cbuf_slot & 0xffff == TEXTURE_TABLE_CBUF {
        let word = |w: u32| {
            table(match w {
                90..=345 => crate::nvn::cmd::SEPARATE_TEXTURE_INDEX + ((w - 90) / 2) as i32,
                346.. => crate::nvn::cmd::SEPARATE_SAMPLER_INDEX + ((w - 346) / 2) as i32,
                _ => (w.wrapping_sub(8) / 2) as i32,
            })
        };
        (word(tex_word)?, if ty != 0 { word(sampler_word) } else { None })
    } else {
        let slot0 = cbuf_slot & 0xffff;
        let slot1 = match (cbuf_slot as u32 >> 16) as i32 {
            0 => slot0,
            s => s - 1,
        };
        let mut word = |slot: i32, w: u32| -> Option<u64> {
            let c = cbuf(slot)?;
            let o = w as usize * 4;
            (o + 4 <= c.len()).then(|| u32::from_le_bytes(c[o..o + 4].try_into().unwrap()) as u64)
        };
        let t = word(slot0, tex_word)?;
        (t, if ty != 0 { word(slot1, sampler_word) } else { None })
    };
    Some(match (ty, sampler) {
        (2, Some(s)) => handle | s << 20,
        (_, Some(s)) => handle | s,
        _ => handle,
    })
}

/// What a draw's pipeline was made from and what it came to (draw_state), with the state it depends on (`key`: mode,
/// Ctx::pipe_gen, Ctx::pass_gen, origin and depth modes): draws after it with the same state reuse it (most draws change
/// only the resources they bind).
#[derive(Clone)]
pub(super) struct DrawMemo {
    key: (i32, u64, u64, i32, i32),
    /// (code, control section, key in Ctx::stages).
    vs: (u64, u64, u64),
    gs: Option<(u64, u64, u64)>,
    fs: Option<(u64, u64, u64)>,
    vl: std::sync::Arc<[VStream]>,
    pipe: vk::Pipeline,
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    push: bool,
}

/// Uniform buffer slots per stage with a memo of their last binding (Ctx::ubo_slot_memo).
pub(super) const UBO_MEMO: usize = 16;

/// Bound texture slots per stage with a memo of their last resolution (Ctx::tex_memo).
pub(super) const TEX_MEMO: usize = 48;

/// Bindless textures: what a (handle, view type) resolved to (bindless_word): the packed word, the image (render-target
/// feedback is checked against the pass), the texture's description and where it lives (Textures::locate), checked once
/// per submit (`serial`: Textures::serial then).
#[derive(Clone, Copy)]
pub(in crate::gpu::vulkan) struct BlEntry {
    word: u32,
    image: vk::Image,
    place: Option<(super::texture::Desc, (super::texture::Desc, u32, u32))>,
    serial: u64,
    /// Resolved to a view: unresolved ones are tried again in the next submit (as texture_binding does), a texture whose
    /// memory or image is not there yet not kept as nothing until the pools change.
    resolved: bool,
    /// Sampled while the current pass renders to it: (barrier epoch, the word of its feedback copy then).
    fb: (u64, u32),
}

/// Bindless textures: a push constant word's last resolution (Ctx::bl_memo), good within the submit (`serial`) while
/// the image is not rendered to (`fb` 0) or, while it is, for the feedback copy of barrier epoch `fb`.
#[derive(Clone, Copy, Default)]
pub(in crate::gpu::vulkan) struct BlMemo {
    pub(super) handle: u64,
    pub(super) declared: vk::ImageViewType,
    pub(super) serial: u64,
    pub(super) fb: u64,
    pub(super) image: vk::Image,
    pub(super) word: u32,
}

/// What the handle bound at a texture slot resolved to (texture_binding), while Ctx::bindings holds it (`gen`:
/// Ctx::bindings_gen then).
#[derive(Clone, Copy, Default)]
pub(super) struct TexMemo {
    pub(super) gen: u64,
    pub(super) handle: u64,
    pub(super) declared: vk::ImageViewType,
    pub(super) shadow: bool,
    pub(super) blended: bool,
    pub(super) image: vk::Image,
    pub(super) view: vk::ImageView,
    pub(super) sampler: vk::Sampler,
}

/// Draw states kept (Ctx::draw_memos) before they are dropped and worked out again.
const DRAW_MEMOS: usize = 8192;

/// The vertex binding that feeds unbound attributes (above NVN's 16 streams).

impl Ctx {
    /// The guest program's vertex, geometry, and fragment stages: (code, control section, content hash).
    fn graphics_stages(&self) -> Option<((u64, u64, u64), Option<(u64, u64, u64)>, Option<(u64, u64, u64)>)> {
        let mut vs = None;
        let mut gs = None;
        let mut fs = None;
        // Each stage's shader comes from the program bound for that stage (Nvn::stage_programs: vertex, fragment,
        // geometry; tessellation is not translated).
        for (slot, &program) in self.st.stage_programs.iter().enumerate().take(3) {
            let Some(stages) = self.programs.get(&program) else { continue };
            for &(data, control, content) in stages {
                if data < 0x10000 {
                    continue;
                }
                let sph = unsafe { std::ptr::read_unaligned((data + 0x30) as *const u32) };
                match (slot, (sph >> 10) & 0xF) {
                    (1, 5) => fs = Some((data, control, content)),
                    (2, 4) => gs = Some((data, control, content)),
                    (0, 0 | 1) => vs = Some((data, control, content)),
                    _ => {}
                }
            }
        }
        Some((vs?, gs, fs))
    }

    /// The vertex stage's state: attribute types from the bound attribute formats, NVN's clip conventions, and for a
    /// draw of points the point size the game set (Vulkan takes it from the stage, which writes it in every vertex stage:
    /// left at 1, a pass the game splats with large points would keep single pixels).
    fn vertex_state(&self, points: bool) -> (GraphicsState, u64) {
        let mut s = vertex_graphics_state(self.enabled_attribs().map(|(i, b)| (i as usize, b)), crate::nvn::api::depth_mode() == 0);
        // An array hashes as the slice a Vec would (length included): the same keys, without an allocation per draw.
        let codes: [u8; 32] = s.attribute_types.map(attr_type_code);
        let key = hash(&(codes, s.depth_mode));
        if points && self.st.point_size != 1.0 {
            s.point_size = self.st.point_size;
            return (s, hash(&(key, self.st.point_size.to_bits())));
        }
        (s, key)
    }

    /// The fragment stage's state: output types from the bound color targets' formats.
    fn fragment_state(&self) -> (GraphicsState, u64) {
        // Unbound slots keep the engine default (Uint): a code of their own, or a stage translated for a pass with an
        // unbound slot is reused for one with a float target there.
        let rendered: smallvec::SmallVec<[(usize, i32); 8]> =
            self.pass.iter().flat_map(|p| p.colors.iter().enumerate().take(8).filter_map(|(i, c)| c.map(|c| (i, c.2)))).collect();
        let mut s = fragment_graphics_state(rendered.iter().copied());
        // The colour state's alpha test is part of the translation, as the reference is.
        let func = crate::nvn::state::alpha_test(self.st.color_state, self.st.colors.len()).unwrap_or(0);
        let alpha = match func {
            1 => Some(sass2spv::types::AlphaTestOp::Never),
            2 => Some(sass2spv::types::AlphaTestOp::Less),
            3 => Some(sass2spv::types::AlphaTestOp::Equal),
            4 => Some(sass2spv::types::AlphaTestOp::LessOrEqual),
            5 => Some(sass2spv::types::AlphaTestOp::Greater),
            6 => Some(sass2spv::types::AlphaTestOp::NotEqual),
            7 => Some(sass2spv::types::AlphaTestOp::GreaterOrEqual),
            _ => None,
        };
        let alpha_key = alpha.map(|op| {
            s.alpha_test_compare = op;
            s.alpha_test_reference = self.st.alpha_ref;
            (func, self.st.alpha_ref.to_bits())
        });
        let mut codes = [0xFFu8; 8];
        for &(i, _) in &rendered {
            codes[i] = attr_type_code(s.fragment_output_types[i]);
        }
        let depth = self.discard_depth();
        (s, hash(&(codes, depth, alpha_key)))
    }

    /// Whether this pass's discarding fragment stages write their depth (Dev::discard_writes_depth, with a depth target).
    fn discard_depth(&self) -> bool {
        self.dev.discard_writes_depth && self.pass.as_ref().is_some_and(|p| p.depth.is_some_and(|(_, f)| format::aspects(f).contains(vk::ImageAspectFlags::DEPTH)))
    }

    /// `fragment_inputs`: for a fragment stage, the varyings its vertex stage writes (part of `key`).
    /// `vertex`: a graphics vertex stage (its translation depends only on the attributes it reads).
    /// `may_skip`: the draw may be skipped while the async workers translate the stage.
    #[allow(clippy::too_many_arguments)]
    unsafe fn stage(&mut self, data: u64, control: u64, index: usize, state: GraphicsState, key: u64, set: u32, fragment_inputs: Option<u32>, vertex: bool, may_skip: bool, buffers: &[BufferTexture]) -> bool {
        let discard_depth = set == 1 && self.discard_depth();
        let k = (data, key);
        if self.stages.contains_key(&k) {
            return true;
        }
        if self.failed_stages.contains(&k) {
            return false;
        }
        // Graphics stages share set 0: vertex starts at 0, geometry at 128, fragment at 256.
        let base = if set == 1 {
            shader::FRAGMENT_BINDING_BASE
        } else if set == 4 {
            shader::GEOMETRY_BINDING_BASE
        } else {
            0
        };
        let code = shader::guest_code(data, control);
        let prep = shader::prep(code, shader::guest_ctrl(control), index);
        let known = crate::gpu::vulkan::stage_cache::identify(code, &prep);
        // Graphics stages translate on the async workers when async pipelines are on (compute stays here: a skipped
        // dispatch would leave later passes without its output).
        let translated = if (vertex || set != 0) && buffers.is_empty() && crate::gpu::vulkan::async_pipe::is_async() {
            use crate::gpu::vulkan::async_pipe::{query_stage, AsyncStage, StageJob};
            let wait = !may_skip || !self.targets_recur();
            let dev = &self.dev;
            let job = || StageJob { dev: dev.clone(), code: code.to_vec(), prep, known, state, vertex, base, fragment_inputs, discard_depth };
            match query_stage(k, wait, job) {
                AsyncStage::Done(r) => r,
                AsyncStage::Pending => {
                    crate::gpu::pipeline_list::draw_skipped_compiling();
                    return false;
                }
            }
        } else {
            let state_for = |inputs: Option<&[u32]>| crate::gpu::vulkan::async_pipe::stage_state(&state, vertex, inputs);
            shader::get(&self.dev, code, prep, known, &state_for, 0, base, fragment_inputs, discard_depth, buffers)
        };
        match translated {
            Ok(s) => {
                if crate::coverage::on() {
                    crate::coverage::note(crate::coverage::Kind::Shader, &format!("s_{:016x}", s.known.full));
                }
                self.stages.insert(k, s);
                true
            }
            Err(e) => {
                self.warn(format!("stage {data:#x}: {e}"));
                self.failed_stages.insert(k);
                false
            }
        }
    }

    /// The stages, vertex layout and pipeline of a draw of `mode` with the bound program and state.
    unsafe fn draw_state(&mut self, mode: i32, vbuf: &[BufferTexture], fbuf: &[BufferTexture]) -> Option<DrawMemo> {
        let Some(topology) = state::topology(mode) else {
            self.warn(format!("draw mode {mode} is not implemented"));
            return None;
        };
        let Some(((vd, vc, vh), gs, fs)) = self.graphics_stages() else {
            // What the program bound for the vertex stage holds: no SetShaders seen for it, or its stages' header types
            // (SPH word 0 bits 10..13).
            let vp = self.st.stage_programs[0];
            let held = match self.programs.get(&vp) {
                None => "no stages set".to_string(),
                Some(stages) => format!(
                    "stage types {:?}",
                    stages
                        .iter()
                        .map(|&(d, _, _)| if d < 0x10000 { -1 } else { ((unsafe { std::ptr::read_unaligned((d + 0x30) as *const u32) } >> 10) & 0xF) as i32 })
                        .collect::<Vec<_>>()
                ),
            };
            self.warn(format!("program {vp:#x} bound for the vertex stage has no vertex shader ({held})"));
            return None;
        };
        let (vstate, vkey) = self.vertex_state(topology == vk::PrimitiveTopology::POINT_LIST);
        let mut vkey = hash(&(vkey, vh));
        if !vbuf.is_empty() {
            vkey = hash(&(vkey, vbuf));
        }
        if !self.stage(vd, vc, 0, vstate, vkey, 0, None, true, true, vbuf) {
            return None;
        }
        let gkey = match gs {
            Some((gd, gc, gh)) => {
                // The stage's input primitive is the draw's.
                let input = match topology {
                    vk::PrimitiveTopology::POINT_LIST => InputTopology::Points,
                    vk::PrimitiveTopology::LINE_LIST | vk::PrimitiveTopology::LINE_STRIP => InputTopology::Lines,
                    vk::PrimitiveTopology::LINE_LIST_WITH_ADJACENCY | vk::PrimitiveTopology::LINE_STRIP_WITH_ADJACENCY => InputTopology::LinesAdjacency,
                    vk::PrimitiveTopology::TRIANGLE_LIST_WITH_ADJACENCY | vk::PrimitiveTopology::TRIANGLE_STRIP_WITH_ADJACENCY => InputTopology::TrianglesAdjacency,
                    _ => InputTopology::Triangles,
                };
                let gkey = hash(&(gh, self.stages[&(vd, vkey)].outputs, input as u32));
                if !self.stage(gd, gc, 4, GraphicsState { topology: input, ..GraphicsState::engine() }, gkey, 4, None, false, true, &[]) {
                    return None;
                }
                Some((gd, gkey))
            }
            None => None,
        };
        // Metal links a fragment function's inputs to the preceding stage's outputs (MoltenVK).
        let varyings = self.dev.link_varyings.then(|| {
            if let Some((gd, gk)) = gkey {
                self.stages[&(gd, gk)].outputs
            } else {
                self.stages[&(vd, vkey)].outputs
            }
        });
        let fkey = match fs {
            Some((fd, fc, fh)) => {
                let (mut fstate, fkey) = self.fragment_state();
                let ds = self.st.depth_stencil.unwrap_or_else(state::default_depth_stencil);
                fstate.early_z_force = shader::prep(shader::guest_code(fd, fc), shader::guest_ctrl(fc), 1).tests_early(&self.dev, ds);
                let mut fkey = hash(&(fkey, fh, varyings, fstate.early_z_force));
                if !fbuf.is_empty() {
                    fkey = hash(&(fkey, fbuf));
                }
                if !self.stage(fd, fc, 1, fstate, fkey, 1, varyings, false, true, fbuf) {
                    return None;
                }
                Some((fd, fkey))
            }
            None => None,
        };
        // Rebuilt only after the attribute or stream state or the vertex stage's inputs changed.
        let vfull = self.stages[&(vd, vkey)].known.clone();
        let (vl, vl_hash) = match &self.vl_cache {
            Some((vl, h, f)) if *f == vfull.full => (vl.clone(), *h),
            _ => {
                let vl: std::sync::Arc<[VStream]> = self.vertex_layout(&vfull.inputs).into();
                let h = hash(&vl);
                self.vl_cache = Some((vl.clone(), h, vfull.full));
                (vl, h)
            }
        };
        let (pipe, layout) = self.pipeline(mode, topology, (vd, vkey), gkey, fkey, &vl, vl_hash)?;
        let (set_layout, _, push) = self.graphics_layout((vd, vkey), gkey, fkey)?;
        Some(DrawMemo {
            key: Default::default(),
            vs: (vd, vc, vkey),
            gs: gs.zip(gkey).map(|((gd, gc, _), (_, k))| (gd, gc, k)),
            fs: fs.zip(fkey).map(|((fd, fc, _), (_, k))| (fd, fc, k)),
            vl,
            pipe,
            layout,
            set_layout,
            push,
        })
    }

    /// `m` with the stages translated for the buffer textures this draw binds (None: they cannot be made).
    unsafe fn buffer_variant(&mut self, m: DrawMemo, mode: i32) -> Option<DrawMemo> {
        let (vspec, vok) = self.buffer_spec((m.vs.0, m.vs.2), m.vs.1, 0);
        let (fspec, fok) = match m.fs {
            Some((d, c, k)) => self.buffer_spec((d, k), c, 1),
            None => (Vec::new(), true),
        };
        if vok && fok {
            return Some(m);
        }
        let content = (mode, self.pipe_state_hash(), self.pass_state_hash(), crate::nvn::api::window_origin_mode(), crate::nvn::api::depth_mode());
        let key = hash(&(content, &vspec, &fspec));
        if let Some(v) = self.buffer_memos.get(&key) {
            return v.clone();
        }
        let v = self.draw_state(mode, &vspec, &fspec);
        if self.buffer_memos.len() >= DRAW_MEMOS {
            self.buffer_memos.clear();
        }
        self.buffer_memos.insert(key, v.clone());
        v
    }

    /// The buffer textures bound at the sampled bindings of stage `key` (its code at key.0, control section `control`):
    /// what the stage must be translated for, and whether the stage as it is already declares them so.
    unsafe fn buffer_spec(&self, key: (u64, u64), control: u64, stage: i32) -> (Vec<BufferTexture>, bool) {
        use crate::nvn::layout::{self, TexelClass};
        let Some(st) = self.stages.get(&key) else { return (Vec::new(), true) };
        let mut cbufs: smallvec::SmallVec<[(i32, Option<(*const u8, usize)>); 4]> = Default::default();
        let mut cbuf = |slot: i32| -> Option<&'static [u8]> {
            let as_slice = |c: Option<(*const u8, usize)>| c.map(|(p, n)| unsafe { std::slice::from_raw_parts(p, n) });
            if let Some((_, c)) = cbufs.iter().find(|(s, _)| *s == slot) {
                return as_slice(*c);
            }
            let c = self.cbuf_bytes(stage, slot, &[], (key.0, control));
            cbufs.push((slot, c));
            as_slice(c)
        };
        let mut spec = Vec::new();
        let mut declared = true;
        for b in st.bindings.iter() {
            let Feed::Texture { cbuf_slot, handle_index, buffer, count: 1, .. } = &b.feed else { continue };
            let Some(h) = texture_handle(&|k| self.st.textures.get(stage, k), &mut cbuf, *cbuf_slot, *handle_index, 0) else { continue };
            let Some((obj, _)) = crate::nvn::api::lookup_pool_texture((h & 0xFFFFF) as i32) else { continue };
            let Some((_, t)) = crate::nvn::api::texture_snapshot(obj) else { continue };
            if t.target != layout::NVN_TARGET_BUFFER {
                continue;
            }
            let (class, triple) = (layout::texel_class(t.format), layout::is_triple32(t.format));
            // A stage declares its buffer bindings as float texels, one to a texel, unless translated otherwise.
            if !*buffer || class != TexelClass::Float || triple {
                declared = false;
            }
            let element = match class {
                TexelClass::Float => BufferElement::Float,
                TexelClass::Uint => BufferElement::Uint,
                TexelClass::Sint => BufferElement::Sint,
            };
            spec.push(BufferTexture { handle: *handle_index, cbuf_slot: *cbuf_slot, element, triple });
        }
        (spec, declared)
    }

    /// The view of the buffer texture `handle` names over its guest memory, in place (a null view when it names no buffer
    /// texture, which reads zero). Three-component 32-bit formats are single components, three to a texel. Views live until
    /// their submit completed.
    unsafe fn texel_buffer_view(&mut self, handle: Option<u64>, write: bool) -> vk::BufferView {
        use crate::nvn::layout;
        let null = vk::BufferView::null();
        let Some(h) = handle else { return null };
        let Some((obj, _)) = crate::nvn::api::lookup_pool_texture((h & 0xFFFFF) as i32) else { return null };
        let Some((_, t)) = crate::nvn::api::texture_snapshot(obj) else { return null };
        if t.target != layout::NVN_TARGET_BUFFER {
            return null;
        }
        let triple = layout::is_triple32(t.format);
        let Some(format) = format::texture(if triple { layout::triple32_component(t.format) } else { t.format }) else { return null };
        let texels = t.width.max(0) as u64 * if triple { 3 } else { 1 };
        let Some(info) = layout::format_info(if triple { layout::triple32_component(t.format) } else { t.format }) else { return null };
        let bytes = texels * info.bytes as u64;
        if bytes == 0 {
            return null;
        }
        // Memory this submit's GPU work writes is read where it wrote it (its shadow), as vertex data is.
        let address = crate::nvn::api::translate_virtual(t.storage);
        if write {
            self.gpu_write_added(address, address + bytes as usize);
            crate::guest::dirty_track::release_for_gpu(address, bytes as usize);
            crate::gpu::vulkan::guard::note_write(address, bytes as usize);
        }
        let shadow = self.shadow(address, bytes as usize, write);
        let align = self.dev.limits.min_texel_buffer_offset_alignment.max(1);
        // Memory a view cannot start at is bound through a slot (offsets of slots are aligned for every binding kind).
        let found = shadow.or_else(|| self.imports.find(&self.dev, address, bytes as usize)).filter(|(_, o)| o % align == 0);
        let Some((buffer, offset)) = found.or_else(|| self.shadow_slot(address, bytes as usize, write).filter(|(_, o)| o % align == 0)) else {
            self.warn("a buffer texture is in memory that cannot be imported or copied for a texel buffer view: its bindings read zero");
            return null;
        };
        crate::gpu::vulkan::guard::note_read(crate::nvn::api::translate_virtual(t.storage), bytes as usize);
        let key = (buffer, offset, bytes, format);
        if let Some(&v) = self.texel_views.get(&key) {
            return v;
        }
        let info = vk::BufferViewCreateInfo::default().buffer(buffer).format(format).offset(offset).range(bytes);
        match self.dev.device.create_buffer_view(&info, None) {
            Ok(v) => {
                self.texel_views.insert(key, v);
                v
            }
            Err(_) => null,
        }
    }

    /// A hash of the bound state draw_state depends on (what Ctx::pipe_gen tracks), worked out once per generation.
    fn pipe_state_hash(&mut self) -> u64 {
        if self.memo_hashes.0 != self.pipe_gen {
            let st = &self.st;
            let h = hash(&(
                (st.stage_programs, st.attribs, &st.streams, st.blend),
                (st.color_state, st.channel_mask, st.depth_stencil, st.polygon, st.multisample, st.depth_clamp, st.prim_restart, st.first_provokes),
                (st.sample_mask, st.depth_bounds.is_some(), st.colors.is_empty(), crate::nvn::viewports::several(&st.viewports).is_some()),
            ));
            self.memo_hashes.0 = self.pipe_gen;
            self.memo_hashes.1 = h;
        }
        self.memo_hashes.1
    }

    /// A hash of the current pass's target formats (what draw_state reads of it), worked out once per pass.
    fn pass_state_hash(&mut self) -> u64 {
        if self.memo_hashes.2 != self.pass_gen {
            let h = self.pass.as_ref().map(|p| {
                let colors: smallvec::SmallVec<[Option<(i32, i32)>; 8]> = p.colors.iter().map(|c| c.map(|c| (c.1.as_raw(), c.2))).collect();
                hash(&(colors, p.depth.map(|d| d.1.as_raw()), p.samples.as_raw()))
            });
            self.memo_hashes.2 = self.pass_gen;
            self.memo_hashes.3 = h.unwrap_or(0);
        }
        self.memo_hashes.3
    }

    /// Bound vertex data GPU work writes (a buffer copy earlier in this submit, or in one still running) that has no
    /// shadow: copied on the GPU after those writes, outside the pass, into a buffer of this submit, which
    /// bind_vertex_buffers then binds (vb_memo). Copied on the CPU now, it would hold the bytes from before those writes
    /// (Cuphead uploads its sprite vertices with nvnCommandBufferCopyBufferToBuffer just before drawing them), and the
    /// imported memory is not bound as vertex data in place (bind_vertex_buffers).
    unsafe fn gpu_written_vertices(&mut self) {
        let mut copies: Vec<(usize, usize, vk::Buffer, u64, vk::Buffer, u64)> = Vec::new();
        for i in 0..self.st.vertex_buffers.len() {
            let (addr, size) = self.st.vertex_buffers[i];
            if addr == 0 || size == 0 {
                continue;
            }
            let a = crate::nvn::api::translate_virtual(addr as usize);
            if a <= 0x10000 || self.vb_memo.contains_key(&(a, size)) || !self.gpu_writes(a, a + size) {
                continue;
            }
            if copies.iter().any(|c| c.0 == a && c.1 == size) || self.shadows.shadowed(a, size, super::super::inflight::completed()) {
                continue;
            }
            let Some((src, src_off)) = self.imports.find(&self.dev, a, size) else { continue };
            let Some((dst, dst_off, _)) = self.arena.alloc(&self.dev, size) else { continue };
            copies.push((a, size, src, src_off, dst, dst_off));
        }
        if copies.is_empty() {
            return;
        }
        self.end_pass();
        self.barrier();
        for (a, size, src, src_off, dst, dst_off) in copies {
            let region = vk::BufferCopy { src_offset: src_off, dst_offset: dst_off, size: size as u64 };
            self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer(cb, src, dst, &[region]));
            self.vb_memo.insert((a, size), (dst, dst_off));
        }
        self.barrier();
    }

    pub(super) unsafe fn draw(&mut self, mode: i32, call: Draw, base_instance: i32, instances: i32) {
        // Pipelines listed by earlier sessions, made on worker threads from the first draw.
        if self.pipeline_cache.is_none() {
            let cache = self.pipeline_cache();
            crate::gpu::vulkan::listed::start(self.dev.clone(), cache);
        }
        if self.st.render_disabled || instances <= 0 {
            return;
        }
        if self.st.rasterizer_discard {
            self.vertex_only_draw(mode, call, base_instance, instances);
            return;
        }
        self.gpu_written_vertices();
        if !self.begin_pass() {
            return;
        }
        let memo_key = (mode, self.pipe_gen, self.pass_gen, crate::nvn::api::window_origin_mode(), crate::nvn::api::depth_mode());
        let m = match &self.draw_memo {
            Some(m) if m.key == memo_key => m.clone(),
            _ => {
                // Games switch back and forth between a few programs and state blocks, and passes follow each other with
                // the same targets: earlier draws with the same state, by its contents, in this submit or earlier ones
                let content_key = (mode, self.pipe_state_hash(), self.pass_state_hash(), memo_key.3, memo_key.4);
                let m = match self.draw_memos.get(&content_key) {
                    Some(m) => m.clone(),
                    None => {
                        let Some(m) = self.draw_state(mode, &[], &[]) else { return };
                        if self.draw_memos.len() >= DRAW_MEMOS {
                            self.draw_memos.clear();
                        }
                        self.draw_memos.insert(content_key, m.clone());
                        m
                    }
                };
                self.draw_memo = Some(DrawMemo { key: memo_key, ..m.clone() });
                m
            }
        };
        // A draw that binds a buffer texture runs stages translated for it.
        let m = if crate::nvn::api::buffer_textures_exist() {
            match self.buffer_variant(m, mode) {
                Some(m) => m,
                None => return,
            }
        } else {
            m
        };
        let DrawMemo { vs: (vd, vc, vkey), gs, fs, vl, pipe, layout, set_layout, push, .. } = m;
        let fkey = fs.map(|(fd, _, k)| (fd, k));
        // Another program after a draw that rendered to an attachment copied in this feedback epoch: the epoch ends, so
        // what it samples of that attachment is copied again. Draws of one program in a row share the copy (deferred
        // decals: dozens a frame, each sampling the targets it renders to).
        let program = (vd, fs.map_or(0, |f| f.0));
        if self.fb_dirty.is_some_and(|w| w != program) {
            self.fb_epoch += 1;
            let epoch = self.fb_epoch;
            crate::gpu::history::journal_fmt(format_args!("  feedback epoch {epoch}: another program after a write"));
            self.fb_taken.clear();
            self.fb_dirty = None;
        }
        let mut j = self.rec.job();
        let w = &mut j.w;
        self.resolve_stable(w, |me, w| {
            me.stage_writes((vd, vkey), vd, vc, 0, &call, base_instance, w);
            if let Some((gd, gc, k)) = gs {
                me.stage_writes((gd, k), gd, gc, 4, &call, base_instance, w);
            }
            if let Some((fd, fc, k)) = fs {
                me.stage_writes((fd, k), fd, fc, 1, &call, base_instance, w);
            }
        });
        let storage = j.w.buffers.iter().filter(|b| b.1 == vk::DescriptorType::STORAGE_BUFFER).count() as u64;
        // A feedback copy ended the pass: it resumes (loading what was rendered).
        if self.pass.is_none() && !self.begin_pass() {
            return;
        }
        self.ensure_begun();
        if self.bound.pipeline != pipe {
            self.rec.op(record::Op::Pipeline(vk::PipelineBindPoint::GRAPHICS, pipe));
            self.bound.pipeline = pipe;
        }
        self.bind_writes(j, vk::PipelineBindPoint::GRAPHICS, layout, set_layout, push);
        self.bind_bindless(layout);
        self.bind_vertex_buffers(&vl, &call, base_instance, instances);
        self.dynamic_state();
        // Rendering to an attachment copied in this feedback epoch.
        if !self.fb_taken.is_empty() && self.fb_dirty.is_none() {
            if let Some(p) = self.pass.as_ref() {
                let bits = self.st.depth_stencil.unwrap_or_else(state::default_depth_stencil);
                // Depth or stencil writes (state::depth_stencil); the depth target is attached last.
                let depth_written = bits & 0b10 != 0 || bits & 1 << 6 != 0;
                let colors = p.images.len() - p.depth.is_some() as usize;
                let written = |i: &vk::Image| p.images[..colors].contains(i) || (depth_written && p.depth.is_some() && p.images.last() == Some(i));
                if self.fb_taken.iter().any(written) {
                    self.fb_dirty = Some(program);
                }
            }
        }
        if let Some(p) = self.pass.as_mut() {
            p.draws += 1;
            if crate::gpu::history::journal_on() {
                let pair = (self.stages[&(vd, vkey)].known.full, fkey.map_or(0, |k| self.stages[&k].known.full));
                match p.pairs.iter_mut().find(|e| (e.0, e.1) == pair) {
                    Some(e) => e.2 += 1,
                    None => p.pairs.push((pair.0, pair.1, 1)),
                }
            }
        }
        // The stages, the target size and how many storage buffers it binds (writes there are the usual cause of a lost device).
        let extent = self.pass.as_ref().map_or(0, |p| (p.extent.0 as u64) << 32 | p.extent.1 as u64);
        self.checkpoint_each("draw (vertex, fragment, target WxH, storage buffers)", [vd, fs.map_or(0, |f| f.0), extent, storage]);
        if let Draw::Indirect { index, args, count, max, stride } = call {
            self.draw_indirect(mode, index, args, count, max, stride);
            return;
        }
        if let Some(op) = self.draw_command(mode, call, base_instance, instances) {
            self.draw_op(op);
        }
    }

    /// The command that draws `call`, its index buffer bound (None: nothing to draw).
    unsafe fn draw_command(&mut self, mode: i32, call: Draw, base_instance: i32, instances: i32) -> Option<record::Op> {
        // Modes Vulkan lacks (line loops, quads, quad strips) are drawn as lists (state::topology) through generated
        // 32-bit indices, the vertex numbers (base vertex included) in them.
        if matches!(mode, 2 | 7 | 8) {
            let mut v = match call {
                Draw::Indirect { .. } => unreachable!("indirect draws are recorded above"),
                Draw::Arrays { first, count } => {
                    crate::gpu::restart::emulated_indices(mode, first.max(0) as u32..(first.max(0) + count.max(0)) as u32, None)
                }
                Draw::Elements { index_type, count, addr, base_vertex } => {
                    let a = crate::nvn::api::translate_virtual(addr as usize);
                    crate::gpu::restart::emulated_elements(mode, index_type, a as u64, count, self.st.prim_restart, base_vertex, false)
                }
            };
            if v.is_empty() {
                return None;
            }
            if self.st.first_provokes {
                crate::gpu::restart::first_vertex_leads(mode, &mut v);
            }
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 4);
            let (buf, off) = self.arena.copy(&self.dev, bytes)?;
            self.index_buffer_bind(buf, off, vk::IndexType::UINT32);
            return Some(record::Op::DrawIndexed(v.len() as u32, instances as u32, 0, 0, base_instance.max(0) as u32));
        }
        match call {
            Draw::Indirect { .. } => unreachable!("indirect draws are recorded above"),
            Draw::Arrays { first, count } => {
                Some(record::Op::Draw(count.max(0) as u32, instances as u32, first.max(0) as u32, base_instance.max(0) as u32))
            }
            Draw::Elements { index_type, count, addr, base_vertex } => {
                // Restart indices present: Metal-based hosts restart only strips and compare after adding the base
                // vertex, so such ranges become 32-bit indices with the base vertex folded in (gpu::restart).
                if let Some(r) = self.st.prim_restart.filter(|_| self.dev.metal_restart) {
                    let a = crate::nvn::api::translate_virtual(addr as usize);
                    let key = (mode, index_type, a, count, r, base_vertex);
                    let rewritten = match self.restart_memo.get(&key) {
                        Some(&x) => x,
                        None => {
                            let x = crate::gpu::restart::restart_rewrite(mode, index_type, a as u64, count, r, base_vertex).and_then(|v| {
                                let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 4);
                                self.arena.copy(&self.dev, bytes).map(|(b, o)| (b, o, v.len() as u32))
                            });
                            self.restart_memo.insert(key, x);
                            x
                        }
                    };
                    if let Some((buf, off, n)) = rewritten {
                        self.index_buffer_bind(buf, off, vk::IndexType::UINT32);
                        return Some(record::Op::DrawIndexed(n, instances as u32, 0, 0, base_instance.max(0) as u32));
                    }
                }
                let (buf, off, ty) = self.index_buffer(index_type, count, addr)?;
                self.index_buffer_bind(buf, off, ty);
                Some(record::Op::DrawIndexed(count.max(0) as u32, instances as u32, 0, base_vertex, base_instance.max(0) as u32))
            }
        }
    }

    /// A draw with rasterizer discard on: only its vertex stage runs, for the storage buffers it writes (Mario Party
    /// Jamboree blends its characters' face shapes this way). One whose vertex stage writes none has no effect. It draws
    /// in a rendering scope of its own without targets: its writes are ordered against what reads them by the barriers
    /// around it, which a pass cannot hold.
    unsafe fn vertex_only_draw(&mut self, mode: i32, call: Draw, base_instance: i32, instances: i32) {
        if matches!(call, Draw::Indirect { .. }) {
            self.warn("indirect draw with rasterizer discard: skipped");
            return;
        }
        let Some(topology) = state::topology(mode) else { return };
        let Some(((vd, vc, vh), gs, _)) = self.graphics_stages() else { return };
        if gs.is_some() {
            self.warn("a geometry stage's draw with rasterizer discard is not run".to_string());
            return;
        }
        let (vstate, vkey) = self.vertex_state(topology == vk::PrimitiveTopology::POINT_LIST);
        let vkey = hash(&(vkey, vh));
        // Waited for where the async workers translate it: a skipped draw would leave its buffer unwritten.
        if !self.stage(vd, vc, 0, vstate, vkey, 0, None, true, false, &[]) {
            return;
        }
        let vstage = self.stages[&(vd, vkey)].clone();
        if !vstage.bindings.iter().any(|b| matches!(b.feed, Feed::Sbuf { write: true, .. })) {
            return;
        }
        self.gpu_written_vertices();
        self.end_pass();
        let Some((set_layout, layout, push)) = self.graphics_layout((vd, vkey), None, None) else { return };
        let vl = self.vertex_layout(&vstage.known.inputs);
        let restart = self.st.prim_restart.is_some()
            && matches!(topology, vk::PrimitiveTopology::LINE_STRIP | vk::PrimitiveTopology::TRIANGLE_STRIP | vk::PrimitiveTopology::TRIANGLE_FAN);
        let (_, color_state, channel_mask, depth_stencil) = pipelines::normalize(&[0; 8], 0, None, None, &[], vk::Format::UNDEFINED);
        let desc = pipelines::Desc {
            vs: vstage.id,
            gs: None,
            fs: None,
            topology: topology.as_raw(),
            restart,
            streams: desc_streams(&vl),
            blend: [0; 8],
            color_state,
            channel_mask,
            depth_stencil,
            polygon: 0,
            multisample: 0,
            depth_clamp: false,
            first_provokes: false,
            colors: Vec::new(),
            depth: vk::Format::UNDEFINED.as_raw(),
            samples: vk::SampleCountFlags::TYPE_1.as_raw(),
            upper_left: crate::nvn::api::window_origin_mode() == 1,
            gl_depth: crate::nvn::api::depth_mode() == 0,
            rasterizer_discard: true,
            sample_mask: u32::MAX,
            logic_op: 3,
            depth_bounds: false,
            several_viewports: self.several_viewports(),
        };
        let key = hash(&desc);
        let pipe = match self.pipelines.get(&key) {
            Some(&(p, _)) => p,
            None => {
                let cache = self.pipeline_cache();
                crate::gpu::vulkan::PIPELINES_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                crate::gpu::vulkan::hitch_add(crate::gpu::vulkan::HITCH_PIPELINES, 1);
                match pipelines::create(&self.dev, &desc, &vstage, None, None, layout, cache) {
                    Ok(p) => {
                        self.pipelines.insert(key, (p, layout));
                        p
                    }
                    Err(e) => {
                        self.warn(format!("pipeline for {vd:#x} with rasterizer discard: {e}"));
                        return;
                    }
                }
            }
        };
        if crate::gpu::history::journal_on() {
            let count = match call {
                Draw::Arrays { count, .. } | Draw::Elements { count, .. } => count,
                Draw::Indirect { .. } => 0,
            };
            crate::gpu::history::journal_fmt(format_args!("vertex-only draw s_{:016x} {count} x{instances}", vstage.known.full));
        }
        let mut j = self.rec.job();
        let w = &mut j.w;
        self.resolve_stable(w, |me, w| me.stage_writes((vd, vkey), vd, vc, 0, &call, base_instance, w));
        self.barrier();
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: 1, height: 1 } };
        self.rec.cmd(move |d, cb| {
            d.device.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1));
            let viewport = vk::Viewport { x: 0.0, y: 0.0, width: 1.0, height: 1.0, min_depth: 0.0, max_depth: 1.0 };
            d.device.cmd_set_viewport(cb, 0, &[viewport]);
            d.device.cmd_set_scissor(cb, 0, &[area]);
        });
        self.rec.op(record::Op::Pipeline(vk::PipelineBindPoint::GRAPHICS, pipe));
        self.bound.pipeline = pipe;
        self.bind_writes(j, vk::PipelineBindPoint::GRAPHICS, layout, set_layout, push);
        self.bind_bindless(layout);
        self.bind_vertex_buffers(&vl, &call, base_instance, instances);
        if let Some(op) = self.draw_command(mode, call, base_instance, instances) {
            self.rec.op(op);
        }
        self.rec.cmd(|d, cb| d.device.cmd_end_rendering(cb));
        self.barrier();
    }

    /// An indirect draw or multi-draw, after its state is bound (draw).
    unsafe fn draw_indirect(&mut self, mode: i32, index: Option<(i32, u64)>, args: u64, count: u64, max: i32, stride: i64) {
        let words = if index.is_some() { 5u64 } else { 4 };
        let multi = count != 0;
        if multi && max <= 0 {
            return;
        }
        let stride = if multi { stride.max(0) as u64 } else { words * 4 };
        if stride % 4 != 0 || stride < words * 4 && max > 1 {
            self.warn(format!("indirect draw: record stride {stride} is not a multiple of 4 holding a record: skipped"));
            return;
        }
        if multi && !self.dev.draw_indirect_count {
            self.warn("multi-draw with a count in GPU memory needs drawIndirectCount, which this device lacks: skipped");
            return;
        }
        // Lists made from the vertices or indices are generated on the CPU: their indices are not known here.
        let restart = self.st.prim_restart;
        let native_restart = match (index, restart) {
            (_, None) | (None, _) => true,
            (Some((1, _)), Some(r)) => r == 0xFFFF && (!self.dev.metal_restart || matches!(mode, 3 | 5)),
            (Some(_), Some(r)) => r == u32::MAX && (!self.dev.metal_restart || matches!(mode, 3 | 5)),
        };
        if matches!(mode, 2 | 7 | 8) || !native_restart {
            self.warn(format!("indirect draw of primitive mode {mode} (restart {restart:?}) needs its indices generated on the CPU: skipped"));
            return;
        }
        let ib = match index {
            None => None,
            Some((0, _)) => {
                self.warn("indirect draw: 8-bit indices cannot be widened without their count: skipped");
                return;
            }
            Some((ty, addr)) => {
                let a = crate::nvn::api::translate_virtual(addr as usize);
                let len = crate::nvn::api::find_memory_pool(a).map_or(0, |(base, size)| base + size - a);
                let it = if ty == 1 { vk::IndexType::UINT16 } else { vk::IndexType::UINT32 };
                let found = self.shadow(a, len, false).filter(|(_, o)| o % 4 == 0).or_else(|| self.imports.find(&self.dev, a, len).filter(|(_, o)| o % 4 == 0));
                let Some((b, o)) = found else {
                    self.warn(format!("indirect draw: the index buffer {addr:#x} is not in memory the GPU reads in place: skipped"));
                    return;
                };
                Some((b, o, it))
            }
        };
        let draws = if multi { max as u64 } else { 1 };
        let span = ((draws - 1) * stride + words * 4) as usize;
        let Some(a) = self.storage_buffer(args as usize, span, false) else {
            self.warn(format!("indirect draw: {args:#x} is not in memory the GPU reads: skipped"));
            return;
        };
        let c = if multi {
            let Some(c) = self.storage_buffer(count as usize, 4, false) else {
                self.warn(format!("multi-draw: the count at {count:#x} is not in memory the GPU reads: skipped"));
                return;
            };
            Some(c)
        } else {
            None
        };
        if let Some((b, o, it)) = ib {
            self.index_buffer_bind(b, o, it);
        }
        let indexed = ib.is_some();
        self.rec.cmd(move |d, cb| {
            let d = &d.device;
            crate::gpu::vulkan::count_for_overlay(&crate::gpu::vulkan::OVERLAY_DRAWS);
            match (indexed, c) {
                (false, None) => d.cmd_draw_indirect(cb, a.buffer, a.offset, 1, 0),
                (true, None) => d.cmd_draw_indexed_indirect(cb, a.buffer, a.offset, 1, 0),
                (false, Some(c)) => d.cmd_draw_indirect_count(cb, a.buffer, a.offset, c.buffer, c.offset, draws as u32, stride as u32),
                (true, Some(c)) => d.cmd_draw_indexed_indirect_count(cb, a.buffer, a.offset, c.buffer, c.offset, draws as u32, stride as u32),
            }
        });
    }

    pub(super) unsafe fn dispatch(&mut self, x: i32, y: i32, z: i32, indirect: Option<u64>) {
        if indirect.is_none() && (x <= 0 || y <= 0 || z <= 0) {
            return;
        }
        self.end_pass();
        let Some(&(data, control, content)) = self.programs.get(&self.st.compute_program).and_then(|s| s.first()) else {
            self.warn(format!("compute program {:#x} has no stage", self.st.compute_program));
            return;
        };
        if !self.stage(data, control, 0, GraphicsState::zeroed(), content, 0, None, false, false, &[]) {
            return;
        }
        if crate::gpu::history::journal_on() {
            let full = self.stages[&(data, content)].known.full;
            crate::gpu::history::journal_fmt(format_args!("dispatch s_{full:016x} {x}x{y}x{z}"));
        }
        let key = hash(&("compute", data, content));
        let (pipe, layout) = match self.pipelines.get(&key) {
            Some(&p) => p,
            None => {
                let s = &self.stages[&(data, content)];
                let lk = (s.set_layout, self.empty_layout);
                let layout = match self.layouts.get(&lk) {
                    Some(&l) => l,
                    None => {
                        let sl = [s.set_layout];
                        let Ok(l) = self.dev.device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sl), None) else { return };
                        self.layouts.insert(lk, l);
                        l
                    }
                };
                let dev = self.dev.clone();
                let module = match s.module(&dev) {
                    Ok(m) => m,
                    Err(e) => {
                        self.warn(format!("compute shader module for {data:#x}: {e}"));
                        return;
                    }
                };
                let mut req = Default::default();
                let info = vk::ComputePipelineCreateInfo::default().stage(module.stage(vk::ShaderStageFlags::COMPUTE, &mut req)).layout(layout);
                let cache = self.pipeline_cache();
                crate::gpu::vulkan::PIPELINES_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                crate::gpu::vulkan::hitch_add(crate::gpu::vulkan::HITCH_PIPELINES, 1);
                crate::gpu::pipeline_list::runtime_pipeline_started();
                let made = self.dev.device.create_compute_pipelines(cache, &[info], None);
                crate::gpu::pipeline_list::runtime_pipeline_done();
                let pipe = match made {
                    Ok(p) => p[0],
                    Err((_, e)) => {
                        self.warn(format!("compute pipeline for {data:#x}: {e}"));
                        return;
                    }
                };
                self.pipelines.insert(key, (pipe, layout));
                (pipe, layout)
            }
        };
        let mut counts = None;
        if let Some(addr) = indirect {
            let Some(i) = self.storage_buffer(addr as usize, 12, false) else {
                self.warn(format!("indirect dispatch: {addr:#x} is not in memory the GPU reads: skipped"));
                return;
            };
            counts = Some(i);
        }
        let mut j = self.rec.job();
        self.dispatch_size = [x, y, z];
        self.dispatch_counts = counts.map(|i| (i.buffer, i.offset));
        let w = &mut j.w;
        self.resolve_stable(w, |me, w| me.stage_writes((data, content), data, control, 5, &Draw::Arrays { first: 0, count: 0 }, 0, w));
        let s = &self.stages[&(data, content)];
        let (set_layout, full) = (s.set_layout, s.known.full);
        self.rec.op(record::Op::Pipeline(vk::PipelineBindPoint::COMPUTE, pipe));
        self.bind_writes(j, vk::PipelineBindPoint::COMPUTE, layout, set_layout, false);
        // Always marked, not only with --gpu-checkpoints-each: dispatches run between passes, where the coarse checkpoints
        // (pass begin and end) cannot tell a compute shader that never finishes from idle.
        self.checkpoint("dispatch (X, Y, Z, shader)", [x as u64, y as u64, z as u64, full]);
        match counts {
            Some(i) => self.rec.cmd(move |d, cb| d.device.cmd_dispatch_indirect(cb, i.buffer, i.offset)),
            None => self.rec.cmd(move |d, cb| d.device.cmd_dispatch(cb, x as u32, y as u32, z as u32)),
        }
        self.dispatch_counts = None;
        self.barrier();
        self.profile_mark(|| format!("dispatch {x}x{y}x{z} s_{full:016x}"));
    }

    /// The descriptor set layout and pipeline layout of graphics stages,
    /// and whether its descriptors are pushed: when each stage stays within the push limits.
    unsafe fn graphics_layout(
        &mut self,
        vs: (u64, u64),
        gs: Option<(u64, u64)>,
        fs: Option<(u64, u64)>,
    ) -> Option<(vk::DescriptorSetLayout, vk::PipelineLayout, bool)> {
        if let Some(&l) = self.graphics_layouts.get(&(vs, gs, fs)) {
            return Some(l);
        }
        let vstage = self.stages.get(&vs)?;
        let gstage = gs.and_then(|k| self.stages.get(&k));
        let fstage = fs.and_then(|k| self.stages.get(&k));
        // The one the pipeline workers made for these stages, if any (their pipelines were made with it).
        let l = match pipelines::made_layout(vstage.id, gstage.map(|g| g.id), fstage.map(|f| f.id)) {
            Some(l) => l,
            None => pipelines::layout(&self.dev, vstage, gstage, fstage)?,
        };
        self.graphics_layouts.insert((vs, gs, fs), l);
        Some(l)
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn pipeline(
        &mut self,
        mode: i32,
        topology: vk::PrimitiveTopology,
        vs: (u64, u64),
        gs: Option<(u64, u64)>,
        fs: Option<(u64, u64)>,
        vl: &[VStream],
        vl_hash: u64,
    ) -> Option<(vk::Pipeline, vk::PipelineLayout)> {
        let (_, layout, _) = self.graphics_layout(vs, gs, fs)?;
        let cache = self.pipeline_cache();
        let pass = self.pass.as_ref()?;
        let upper_left = crate::nvn::api::window_origin_mode() == 1;
        let gl_depth = crate::nvn::api::depth_mode() == 0;
        let color_fmts: smallvec::SmallVec<[vk::Format; 8]> = pass.colors.iter().map(|c| c.map_or(vk::Format::UNDEFINED, |c| c.1)).collect();
        let depth_fmt = pass.depth.map_or(vk::Format::UNDEFINED, |d| d.1);
        let restart = self.st.prim_restart.is_some()
            && matches!(topology, vk::PrimitiveTopology::LINE_STRIP | vk::PrimitiveTopology::TRIANGLE_STRIP | vk::PrimitiveTopology::TRIANGLE_FAN);
        // Only the state the pipeline is made from (pipelines::normalize): the game leaves other bits set at random.
        let (blend, color_state, channel_mask, depth_stencil) = pipelines::normalize(
            &self.st.blend,
            self.st.color_state,
            self.st.channel_mask,
            self.st.depth_stencil,
            &color_fmts,
            depth_fmt,
        );
        let key = hash(&(
            (vs, gs, fs, vl_hash, &blend),
            (color_state, channel_mask, depth_stencil, self.st.polygon, self.st.multisample),
            (color_fmts.iter().map(|f| f.as_raw()).collect::<smallvec::SmallVec<[i32; 8]>>(), depth_fmt.as_raw(), pass.samples.as_raw()),
            (topology.as_raw(), restart, self.st.depth_clamp, self.st.first_provokes, upper_left, gl_depth),
            (self.st.sample_mask, (self.st.color_state >> 8) & 0x1F, self.st.depth_bounds.is_some()),
        ));
        if let Some(&p) = self.pipelines.get(&key) {
            return Some(p);
        }
        let vstage = self.stages.get(&vs)?;
        let gstage = gs.and_then(|k| self.stages.get(&k));
        let fstage = fs.and_then(|k| self.stages.get(&k));
        let desc = pipelines::Desc {
            vs: vstage.id,
            gs: gstage.map(|g| g.id),
            fs: fstage.map(|f| f.id),
            topology: topology.as_raw(),
            restart,
            streams: desc_streams(vl),
            blend,
            color_state,
            channel_mask,
            depth_stencil,
            polygon: self.st.polygon,
            multisample: self.st.multisample,
            depth_clamp: self.st.depth_clamp,
            first_provokes: self.st.first_provokes,
            colors: color_fmts.iter().map(|f| f.as_raw()).collect(),
            depth: depth_fmt.as_raw(),
            samples: pass.samples.as_raw(),
            upper_left,
            gl_depth,
            rasterizer_discard: false,
            sample_mask: self.st.sample_mask,
            logic_op: if self.dev.logic_op { (self.st.color_state >> 8) & 0x1F } else { 3 },
            depth_bounds: self.dev.depth_bounds && self.st.depth_bounds.is_some(),
            several_viewports: self.several_viewports(),
        };
        let made = pipelines::take(hash(&desc)).filter(|&(_, l)| l == layout);
        let pipe = match made {
            Some((p, _)) => p,
            None => {
                if crate::gpu::vulkan::async_pipe::is_async() {
                    let job = crate::gpu::vulkan::async_pipe::PipeJob {
                        dev: self.dev.clone(),
                        desc: desc.clone(),
                        vstage: vstage.clone(),
                        gstage: gstage.cloned(),
                        fstage: fstage.cloned(),
                        layout,
                        cache,
                    };
                    let key = hash(&desc);
                    let mut r = crate::gpu::vulkan::async_pipe::query_async_pipeline(key, job);
                    // Still compiling: skipped only where its pass's targets are drawn every frame (the next frame draws
                    // it); a target drawn now and then may never be drawn again, so its draw waits.
                    if matches!(r, crate::gpu::vulkan::async_pipe::AsyncPipe::Pending) && !self.targets_recur() {
                        r = crate::gpu::vulkan::async_pipe::wait_async_pipeline(key);
                    }
                    match r {
                        crate::gpu::vulkan::async_pipe::AsyncPipe::Ready(p) => {
                            crate::gpu::vulkan::PIPELINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            crate::gpu::vulkan::PIPELINES_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                crate::gpu::vulkan::hitch_add(crate::gpu::vulkan::HITCH_PIPELINES, 1);
                            self.record_pipeline(mode, vstage, gstage, fstage, &desc);
                            p
                        }
                        crate::gpu::vulkan::async_pipe::AsyncPipe::Pending => {
                            crate::gpu::pipeline_list::draw_skipped_compiling();
                            return None;
                        }
                        crate::gpu::vulkan::async_pipe::AsyncPipe::Failed => {
                            let targets: Vec<String> = pass.colors.iter().map(|c| c.map_or("-".into(), |c| format!("{:?}/nvn {}", c.1, c.2))).collect();
                            self.warn(format!("pipeline for {:#x}/{:?}/{:?} (targets {targets:?}): async compile failed", vs.0, gs.map(|g| g.0), fs.map(|f| f.0)));
                            return None;
                        }
                    }
                } else {
                    crate::gpu::vulkan::PIPELINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    crate::gpu::vulkan::PIPELINES_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                crate::gpu::vulkan::hitch_add(crate::gpu::vulkan::HITCH_PIPELINES, 1);
                    crate::gpu::pipeline_list::runtime_pipeline_started();
                    let made = pipelines::create(&self.dev, &desc, vstage, gstage, fstage, layout, cache);
                    crate::gpu::pipeline_list::runtime_pipeline_done();
                    match made {
                        Ok(p) => {
                            self.record_pipeline(mode, vstage, gstage, fstage, &desc);
                            p
                        }
                        Err(e) => {
                            let targets: Vec<String> = pass.colors.iter().map(|c| c.map_or("-".into(), |c| format!("{:?}/nvn {}", c.1, c.2))).collect();
                            self.warn(format!("pipeline for {:#x}/{:?}/{:?} (targets {targets:?}): {e}", vs.0, gs.map(|g| g.0), fs.map(|f| f.0)));
                            return None;
                        }
                    }
                }
            }
        };
        self.pipelines.insert(key, (pipe, layout));
        Some((pipe, layout))
    }

    /// The driver's constant buffer 0 for NVN stage `stage`: draw parameters and the bound storage buffers' descriptors.
    /// Fills `c` (DRIVER_CBUF_SIZE bytes) with the driver constant buffer of `stage` for this draw.
    fn driver_cbuf(&self, stage: i32, call: &Draw, base_instance: i32, c: &mut Vec<u8>) {
        c.clear();
        c.resize(DRIVER_CBUF_SIZE, 0);
        let base_vertex = match call {
            Draw::Arrays { first, .. } => *first,
            Draw::Elements { base_vertex, .. } => *base_vertex,
            Draw::Indirect { .. } => 0,
        };
        c[0x640..0x644].copy_from_slice(&base_vertex.to_le_bytes());
        c[0x644..0x648].copy_from_slice(&base_instance.to_le_bytes());
        // Blocks in hardware stage order (vertex, tessellation control, tessellation evaluation, geometry, fragment),
        // not NVN's stage numbers (vertex 0, fragment 1, geometry 2, tessellation control 3 and evaluation 4).
        let base = match stage {
            5 => 0x310,
            0 => 0x110,
            1 => 0x510,
            2 => 0x410,
            3 => 0x210,
            _ => 0x310,
        };
        // Compute stages also find the dispatch's thread group counts here (TotK's depth-cell passes index cells by them) and
        // their uniform buffers' descriptors.
        if stage == 5 {
            for (k, n) in self.dispatch_size.iter().enumerate() {
                c[0x200 + 4 * k..0x204 + 4 * k].copy_from_slice(&n.to_le_bytes());
            }
            // 16 uniform descriptors (0x210..0x310), then the storage ones.
            for i in 0..16 {
                if let Some((addr, size)) = self.st.uniforms.get(5, i) {
                    let o = 0x210 + 0x10 * i as usize;
                    c[o..o + 8].copy_from_slice(&addr.to_le_bytes());
                    c[o + 8..o + 12].copy_from_slice(&(size as u32).to_le_bytes());
                }
            }
        }
        for i in 0..16 {
            if let Some((addr, size)) = self.st.storage.get(stage, i) {
                let o = base + 0x10 * i as usize;
                c[o..o + 8].copy_from_slice(&addr.to_le_bytes());
                c[o + 8..o + 12].copy_from_slice(&(size as u32).to_le_bytes());
            }
        }
    }

    /// Guest constant buffer `slot` of NVN stage `stage` as the shader sees it (None: nothing bound).
    /// A constant buffer's bytes where they are (the driver buffer being built, the shader's constant bank, guest
    /// memory): (start, length).
    unsafe fn cbuf_bytes(&self, stage: i32, slot: i32, driver: &[u8], code: (u64, u64)) -> Option<(*const u8, usize)> {
        match slot {
            0 => Some((driver.as_ptr(), driver.len())),
            1 => {
                let (data, control) = code;
                if control < 0x1_0000_0000 || *(control as *const u32) != 0x9876_1234 || *((control + 0x20) as *const u32) < 0x708 {
                    return None;
                }
                let off = *((control + 0x700) as *const u32) as u64;
                let size = (*((control + 0x6fc) as *const u32) as usize).min(0x10000);
                (size > 0).then(|| ((data + off) as *const u8, size))
            }
            n if n >= 3 => {
                let (addr, size) = self.st.uniforms.get(stage, n - 3)?;
                let a = crate::nvn::api::translate_virtual(addr as usize);
                (a > 0x10000 && size > 0).then(|| (a as *const u8, size.min(0x10000)))
            }
            _ => None,
        }
    }

    /// Runs `resolve` (which fills `w` with a draw's or dispatch's bindings) again while it merged shadow slots: a binding that
    /// covers part of an earlier one's slot folds the slots together (shadow.rs), and the earlier binding was resolved to
    /// the slot folded away. Every range is inside one slot after a run without a merge.
    unsafe fn resolve_stable(&mut self, w: &mut DescWrites, mut resolve: impl FnMut(&mut Self, &mut DescWrites)) {
        loop {
            let merges = self.shadows.merges;
            w.buffers.clear();
            w.images.clear();
            w.texels.clear();
            resolve(self, w);
            if self.shadows.merges == merges {
                break;
            }
        }
    }

    /// The descriptors of stage `key`'s bindings for this draw, added to `out`.
    unsafe fn stage_writes(&mut self, key: (u64, u64), data: u64, control: u64, stage: i32, call: &Draw, base_instance: i32, out: &mut DescWrites) {
        let Some((bindings, base, reads_driver)) = self.stages.get(&key).map(|s| (s.bindings.clone(), s.base, s.reads_driver)) else { return };
        if bindings.is_empty() {
            return;
        }
        // Only for stages that read it (most do not), and again only when what it holds changed.
        let mut driver = std::mem::take(&mut self.driver_scratch);
        if reads_driver {
            let base_vertex = match call {
                Draw::Arrays { first, .. } => *first,
                Draw::Elements { base_vertex, .. } => *base_vertex,
                Draw::Indirect { .. } => 0,
            };
            let k = (
                stage,
                base_vertex,
                base_instance,
                self.storage_gen,
                if stage == 5 { self.uniform_gen } else { 0 },
                if stage == 5 { self.dispatch_size } else { [0; 3] },
            );
            if self.driver_key != Some(k) {
                self.driver_cbuf(stage, call, base_instance, &mut driver);
                self.driver_key = Some(k);
                self.driver_hash = None;
            }
        }
        let (vw, vh) = (self.st.viewport.2.max(1) as f32, self.st.viewport.3.max(1) as f32);
        let DescWrites { buffers, images, texels } = out;
        let zero = Some((self.zeros.buffer, 0u64));
        // Constant buffer contents by slot, read once per draw (storage descriptors and bindless handles read them).
        let mut cbufs: smallvec::SmallVec<[(i32, Option<(*const u8, usize)>); 8]> = Default::default();
        let mut cbuf = |me: &Self, slot: i32| -> Option<&'static [u8]> {
            // Only used within this call, while `driver` and the guest memory are alive.
            let as_slice = |c: Option<(*const u8, usize)>| c.map(|(p, n)| unsafe { std::slice::from_raw_parts(p, n) });
            if let Some((_, c)) = cbufs.iter().find(|(s, _)| *s == slot) {
                return as_slice(*c);
            }
            let c = me.cbuf_bytes(stage, slot, &driver, (data, control));
            cbufs.push((slot, c));
            as_slice(c)
        };
        // Constant buffers first: the support buffer records their bound sizes.
        let mut limits: smallvec::SmallVec<[(u32, usize); 16]> = Default::default();
        // Then the sampler table (filled by the textures), then the support buffer (holding the bound sizes and the
        // textures' table indices): the stage's bindings are in that order (shader.rs).
        // Sampler table: the distinct samplers, and each texture slot's index in it.
        let mut table: smallvec::SmallVec<[vk::Sampler; 16]> = Default::default();
        let mut slots: smallvec::SmallVec<[(u32, u32); 32]> = Default::default();
        let table_size = bindings.iter().rev().find(|b| matches!(b.feed, Feed::SamplerTable)).map_or(0, |b| b.count as usize);
        for b in bindings.iter() {
            match &b.feed {
                Feed::Support => {
                    // Its contents depend on the viewport and the bound sizes only: one copy per submit each.
                    let key = super::hash_of(&(vw.to_bits(), vh.to_bits(), &limits[..], &slots[..]));
                    if let Some(&(buf, off)) = self.supports.get(&key) {
                        buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: SUPPORT_SIZE as u64 }));
                        continue;
                    }
                    let mut sup = *support_template();
                    let put = |s: &mut [u8; SUPPORT_SIZE], off: usize, v: [f32; 4]| {
                        for (i, x) in v.iter().enumerate() {
                            s[off + i * 4..off + i * 4 + 4].copy_from_slice(&x.to_le_bytes());
                        }
                    };
                    put(&mut sup, 144, [2.0 / vw, 2.0 / vh, 1.0, 0.0]);
                    put(&mut sup, 160, [vw, vh, 1.0, 0.0]);
                    for &(slot, index) in &slots {
                        let o = sass2spv::translation::properties::SUPPORT_SAMPLER_SLOTS_OFFSET + 16 * slot as usize;
                        if o + 4 <= sup.len() {
                            sup[o..o + 4].copy_from_slice(&index.to_le_bytes());
                        }
                    }
                    // Bound sizes of the constant buffers (vec4 units), for the shader's checks.
                    for &(binding, len) in &limits {
                        let o = sass2spv::translation::properties::SUPPORT_CBUF_LIMITS_OFFSET + 16 * binding as usize;
                        if o + 4 <= sup.len() {
                            sup[o..o + 4].copy_from_slice(&(len.div_ceil(16) as u32).to_le_bytes());
                        }
                    }
                    if let Some((buf, off)) = self.arena.copy(&self.dev, &sup) {
                        self.supports.insert(key, (buf, off));
                        buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: sup.len() as u64 }));
                    }
                }
                Feed::Cbuf(slot) => {
                    // Written by GPU work earlier in this submit or by earlier submits still running: in place (the
                    // GPU reads it after those writes, in queue order; a copy now could catch them half done).
                    let mut memo_key = None;
                    if *slot >= 3 {
                        if let Some((addr, size)) = self.st.uniforms.get(stage, slot - 3) {
                            // Good until this submit's commands write its range (Ctx::ubo_unchanged).
                            let k = (addr, size, b.extent);
                            // The slot's last binding first (most draws read a buffer an earlier draw bound there).
                            let at = usize::try_from(stage).ok().filter(|&s| s < 6).zip(usize::try_from(slot - 3).ok().filter(|&i| i < UBO_MEMO));
                            let memo = at
                                .map(|(s, i)| self.ubo_slot_memo[s][i])
                                .filter(|m| m.0 == self.ubo_memo_gen && m.1 == k && self.ubo_unchanged(m.2 .1, m.2 .2, m.2 .0));
                            if let Some(m) = memo {
                                if let Some((buf, off, len, bound)) = m.2 .3 {
                                    limits.push((b.binding - base, bound));
                                    buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: len.max(1) }));
                                }
                                continue;
                            }
                            if let Some(x) = self.ubo_memo.get(&k).copied().filter(|x| self.ubo_unchanged(x.1, x.2, x.0)) {
                                if let Some((s, i)) = at {
                                    self.ubo_slot_memo[s][i] = (self.ubo_memo_gen, k, x);
                                }
                                if let Some((buf, off, len, bound)) = x.3 {
                                    limits.push((b.binding - base, bound));
                                    buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: len.max(1) }));
                                }
                                continue;
                            }
                            let a = crate::nvn::api::translate_virtual(addr as usize);
                            let len = size.min(0x10000);
                            memo_key = Some((k, a, len));
                            if a > 0x10000 && self.gpu_writes(a, a + len) {
                                let x = match self.shadow(a, len, false) {
                                    Some(x) => Some(x),
                                    None => self.imports.find(&self.dev, a, len),
                                };
                                if let Some((buf, off)) = x {
                                    if off % self.dev.limits.min_uniform_buffer_offset_alignment.max(1) == 0 {
                                        limits.push((b.binding - base, len));
                                        buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: len as u64 }));
                                        continue;
                                    }
                                }
                                self.warn("a uniform buffer the GPU writes in the same submit could not be bound in place");
                            }
                            // A binding not seen before in this submit (most misses: TotK's per-object constants):
                            // copied straight from the address found here, without the content memo (it would miss for
                            // these too, at the cost of its lookups and inserts).
                            if a > 0x10000 && len > 0 {
                                let (n, padded) = uniform_copy(b.extent, len);
                                let x = self.arena.reserve(&self.dev, padded).map(|(buf, off, p)| {
                                    std::ptr::write_bytes(p.add(n), 0, padded - n);
                                    self.rec.fill(a, p, n, self.ubo_epoch);
                                    (buf, off, padded as u64, len)
                                });
                                let m = (self.ubo_epoch, a, len, x);
                                self.ubo_memo.insert(k, m);
                                if let Some((s, i)) = at {
                                    self.ubo_slot_memo[s][i] = (self.ubo_memo_gen, k, m);
                                }
                                if let Some((buf, off, len, bound)) = x {
                                    limits.push((b.binding - base, bound));
                                    buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: len.max(1) }));
                                }
                                continue;
                            }
                        }
                    }
                    // Others are copied (only the extent the stage reads), as on Metal: in place, the game's writes to their
                    // pages for the next frame would wait for the GPU (the write guard), milliseconds per frame.
                    let bytes = cbuf(self, *slot);
                    let x = match &bytes {
                        // The driver buffer changes per draw; others are copied once per contents (the same memory
                        // with no write by this submit's commands in between).
                        // Only what the stage reads at literal offsets (all of it when it indexes at run time); the bound
                        // size still goes to the shader's check.
                        Some(v) if *slot != 0 => {
                            let (n, padded) = uniform_copy(b.extent, v.len());
                            let key = (v.as_ptr() as usize, n, padded);
                            match self.ubo_copies.get(&key).copied().filter(|c| self.ubo_unchanged(key.0, n, c.0)) {
                                Some((_, b, o)) => Some((b, o, padded as u64, v.len())),
                                // Copied on vk-record, before the commands after this one.
                                None => {
                                    let c = self.arena.reserve(&self.dev, padded).map(|(b, o, p)| {
                                        std::ptr::write_bytes(p.add(n), 0, padded - n);
                                        self.rec.fill(v.as_ptr() as usize, p, n, self.ubo_epoch);
                                        (b, o)
                                    });
                                    if let Some((b, o)) = c {
                                        self.ubo_copies.insert(key, (self.ubo_epoch, b, o));
                                    }
                                    c.map(|(b, o)| (b, o, padded as u64, v.len()))
                                }
                            }
                        }
                        // The driver buffer (4 KiB, mostly zeros): the extent the stage reads too, one copy per contents in
                        // a submit (most draws differ in nothing it holds, and the same copy lets their sets be shared).
                        Some(v) => {
                            let n = if b.extent >= 0 { (b.extent as usize).max(16).min(v.len()) } else { v.len() };
                            let h = match self.driver_hash {
                                Some((m, h)) if m == n => h,
                                _ => super::texture::hash_bytes(&v[..n]),
                            };
                            self.driver_hash = Some((n, h));
                            let key = (h, n);
                            // An indirect dispatch's group counts are copied in from GPU memory when it runs: its own copy.
                            if let (Some((src, src_off)), true) = (self.dispatch_counts, n >= 0x20c) {
                                let c = self.arena.copy(&self.dev, &v[..n]);
                                if let Some((dst, dst_off)) = c {
                                    self.rec.op(record::Op::Barrier);
                                    self.rec.cmd(move |d, cb| {
                                        let r = vk::BufferCopy { src_offset: src_off, dst_offset: dst_off + 0x200, size: 12 };
                                        d.device.cmd_copy_buffer(cb, src, dst, &[r]);
                                    });
                                    self.rec.op(record::Op::Barrier);
                                }
                                c.map(|(b, o)| (b, o, n as u64, v.len()))
                            } else {
                            match self.driver_copies.get(&key) {
                                Some(&(b, o)) => Some((b, o, n as u64, v.len())),
                                None => {
                                    let c = self.arena.copy(&self.dev, &v[..n]);
                                    if let Some(c) = c {
                                        self.driver_copies.insert(key, c);
                                    }
                                    c.map(|(b, o)| (b, o, n as u64, v.len()))
                                }
                            }
                            }
                        }
                        None => zero.map(|(b, o)| (b, o, 256, 256)),
                    };
                    if let Some((k, a, len)) = memo_key {
                        let m = (self.ubo_epoch, a, len, x);
                        self.ubo_memo.insert(k, m);
                        if let (Ok(s), Ok(i)) = (usize::try_from(stage), usize::try_from(slot - 3)) {
                            if s < 6 && i < UBO_MEMO {
                                self.ubo_slot_memo[s][i] = (self.ubo_memo_gen, k, m);
                            }
                        }
                    }
                    if let Some((buf, off, len, bound)) = x {
                        limits.push((b.binding - base, bound));
                        buffers.push((b.binding, b.ty, vk::DescriptorBufferInfo { buffer: buf, offset: off, range: len.max(1) }));
                    }
                }
                Feed::Sbuf { cb_slot, cb_offset, write } => {
                    let desc = cbuf(self, *cb_slot).and_then(|c| {
                        // In 32-bit words.
                        let o = *cb_offset as usize * 4;
                        (o + 12 <= c.len()).then(|| {
                            (u64::from_le_bytes(c[o..o + 8].try_into().unwrap()), u32::from_le_bytes(c[o + 8..o + 12].try_into().unwrap()) as usize)
                        })
                    });
                    // Only the driver's descriptors (constant buffer 0) carry a size; in the game's own buffers the
                    // word after the address is whatever the game keeps there (TotK's Depths terrain keeps a texture
                    // handle there). Those are sized by the memory mapped from the address, at most 1 MiB, as
                    // Ryujinx does (StateUpdater: GetMappedSize, MaxUnknownStorageSize).
                    let desc = desc.and_then(|(addr, size)| {
                        if *cb_slot == 0 {
                            return Some((addr, size));
                        }
                        let a = crate::nvn::api::translate_virtual(addr as usize);
                        let (base, len) = crate::nvn::api::find_memory_pool(a)?;
                        Some((addr, (base + len - a).min(1 << 20)))
                    });
                    let info = match desc {
                        Some((addr, size)) if addr > 0x10000 && size > 0 => self.storage_buffer(addr as usize, size, *write),
                        _ => None,
                    };
                    match info.or_else(|| zero.map(|(b, o)| vk::DescriptorBufferInfo { buffer: b, offset: o, range: 256 })) {
                        Some(i) => buffers.push((b.binding, b.ty, i)),
                        None => {}
                    }
                }
                Feed::Texture { cbuf_slot, handle_index, buffer: true, count: 1, .. } => {
                    let me = &*self;
                    let handle = texture_handle(&|k| me.st.textures.get(stage, k), &mut |s| cbuf(me, s), *cbuf_slot, *handle_index, 0);
                    let view = self.texel_buffer_view(handle, false);
                    texels.push((b.binding, b.ty, view));
                }
                Feed::Texture { cbuf_slot, handle_index, view, count, buffer, slot, shadow } => {
                    let mut infos: smallvec::SmallVec<[vk::DescriptorImageInfo; 1]> = Default::default();
                    for j in 0..*count {
                        // Array elements are 8-byte handles (Ryujinx TextureHandleSizeInBytes).
                        let in_table = *cbuf_slot < 0 || *cbuf_slot & 0xffff == TEXTURE_TABLE_CBUF;
                        let at = in_table.then(|| (stage, ((handle_index & 0x3fff) - 8) / 2 + j as i32));
                        let me = &*self;
                        let handle = texture_handle(&|k| me.st.textures.get(stage, k), &mut |s| cbuf(me, s), *cbuf_slot, *handle_index, j as i32);
                        let (v, s) = if *buffer {
                            self.warn("arrays of buffer textures are not implemented");
                            (vk::ImageView::null(), self.default_sampler)
                        } else {
                            self.texture_binding(handle, *view, *shadow, self.st.color_state & 0xff != 0, at)
                        };
                        if crate::gpu::history::journal_on() {
                            self.journal_texture(handle);
                        }
                        let s = match slot {
                            Some(first) => {
                                let index = match table.iter().position(|&t| t == s) {
                                    Some(i) => i,
                                    None if table.len() < table_size => {
                                        table.push(s);
                                        table.len() - 1
                                    }
                                    None => {
                                        self.warn("a draw uses more distinct samplers than its sampler table holds");
                                        table_size.saturating_sub(1)
                                    }
                                };
                                slots.push((first + j, index as u32));
                                vk::Sampler::null()
                            }
                            None => s,
                        };
                        infos.push(vk::DescriptorImageInfo { sampler: s, image_view: v, image_layout: vk::ImageLayout::GENERAL });
                    }
                    images.push((b.binding, b.ty, infos));
                }
                Feed::Bindless { cbuf_slot, handle_index, view, word } => {
                    let me = &*self;
                    let handle = texture_handle(&|k| me.st.textures.get(stage, k), &mut |s| cbuf(me, s), *cbuf_slot, *handle_index, 0);
                    if crate::gpu::history::journal_on() {
                        self.journal_texture(handle);
                    }
                    let i = (*word as usize).min(self.bl_memo.len() - 1);
                    // The word's last resolution in this submit first (most draws bind what the draw before bound).
                    let m = self.bl_memo[i];
                    let hit = handle.is_some_and(|h| {
                        m.handle == h && m.declared == *view && m.serial == self.tex.serial && {
                            let in_pass = self.renders_to(&m.image);
                            if in_pass { m.fb == self.fb_epoch } else { m.fb == 0 }
                        }
                    });
                    self.bl_words[i] = if hit {
                        m.word
                    } else {
                        let (w, image, fb) = self.bindless_word(handle, *view);
                        let (handle, serial) = (handle.unwrap_or(u64::MAX), self.tex.serial);
                        self.bl_memo[i] = BlMemo { handle, declared: *view, serial, fb, image, word: w };
                        w
                    };
                }
                Feed::SamplerTable => {
                    let infos = (0..b.count)
                        .map(|i| vk::DescriptorImageInfo {
                            sampler: table.get(i as usize).copied().unwrap_or(self.default_sampler),
                            image_view: vk::ImageView::null(),
                            image_layout: vk::ImageLayout::GENERAL,
                        })
                        .collect();
                    images.push((b.binding, b.ty, infos));
                }
                Feed::Image { cbuf_slot, handle_index, view, buffer } => {
                    let handle = if *cbuf_slot < 0 || *cbuf_slot == TEXTURE_TABLE_CBUF {
                        // Image unit i's handle is entry 32 + i of the cbuf 2 table (word 72 + 2i, after the 32 texture
                        // entries), as Metal reads it: without the offset every storage image bound null and its stores
                        // were dropped (Kirby FL's fog volumes stayed uninitialised: NaN lighting, a white screen).
                        let k = (handle_index - 8) / 2 - 32;
                        self.st.images.get(stage, k)
                    } else {
                        None
                    };
                    if *buffer {
                        let view = self.texel_buffer_view(handle, true);
                        texels.push((b.binding, b.ty, view));
                        continue;
                    }
                    let v = self.image_binding(handle, *view);
                    images.push((b.binding, b.ty, smallvec::smallvec![vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: v, image_layout: vk::ImageLayout::GENERAL }]));
                }
            }
        }
        self.driver_scratch = driver;
    }

    /// Binds `j`'s descriptors for the next draw or dispatch, on vk-record (record::bind): pushed into the command buffer,
    /// or in a set of `set_layout`.
    unsafe fn bind_writes(&mut self, mut j: Box<record::BindJob>, point: vk::PipelineBindPoint, layout: vk::PipelineLayout, set_layout: vk::DescriptorSetLayout, push: bool) {
        if j.w.buffers.is_empty() && j.w.images.is_empty() && j.w.texels.is_empty() {
            return;
        }
        (j.point, j.layout, j.set_layout, j.push) = (point, layout, set_layout, push);
        pipelines::demoted_uniform_buffers(set_layout, &mut j.w.buffers);
        j.first_set = (point == vk::PipelineBindPoint::GRAPHICS && self.dev.bindless.is_some()) as u32;
        self.rec.op(record::Op::Bind(j));
    }

    /// Bindless textures: the global set (once per command buffer: every graphics layout has it first, with the same
    /// push constant range, so it stays bound) and the draw's words where they differ from the last pushed.
    unsafe fn bind_bindless(&mut self, layout: vk::PipelineLayout) {
        let Some(g) = &self.dev.bindless else { return };
        if !self.bound.global {
            let set = g.set;
            self.rec.cmd(move |d, cb| d.device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, layout, 0, &[set], &[]));
            self.bound.global = true;
        }
        if self.bound.words != Some(self.bl_words) {
            self.rec.words(layout, &self.bl_words);
            self.bound.words = Some(self.bl_words);
        }
    }

    /// A storage buffer over guest memory: in place when its pool is imported and the offset aligned, else a copy that is
    /// written back after the submit.
    /// `write`: the stage writes it; read-only ones leave the write tracking and the write guard as they are (bindings
    /// from the game's own buffers are sized up to 1 MiB past their address and cover unrelated textures).
    unsafe fn storage_buffer(&mut self, addr: usize, size: usize, write: bool) -> Option<vk::DescriptorBufferInfo> {
        let a = crate::nvn::api::translate_virtual(addr);
        if crate::nvn::api::virtual_hole(a, size) {
            // Unmapped pages of a virtual pool: zeros that nothing reads back.
            let (buf, off, p) = self.arena.alloc(&self.dev, size)?;
            std::ptr::write_bytes(p, 0, size);
            return Some(vk::DescriptorBufferInfo { buffer: buf, offset: off, range: size as u64 });
        }
        if write {
            self.gpu_write_added(a, a + size);
            // GPU writes cannot fault: pages the write tracking protected would lose them.
            crate::guest::dirty_track::release_for_gpu(a, size);
            crate::gpu::vulkan::guard::note_write(a, size);
        }
        // Read-only ones are not held by the write guard either: their bound sizes overstate what the GPU reads (up to
        // 1 MiB for bindings from the game's own buffers), and holding all of it would make the game fault on every
        // neighbouring write.
        let align = self.dev.limits.min_storage_buffer_offset_alignment.max(1);
        let rw = if write { "write" } else { "read" };
        if let Some((buf, off)) = self.shadow(a, size, write).filter(|(_, o)| o % align == 0) {
            crate::gpu::history::journal_fmt(format_args!("    storage {addr:#x}+{size:#x} {rw} shadow"));
            return Some(vk::DescriptorBufferInfo { buffer: buf, offset: off, range: size as u64 });
        }
        // What the stage only reads, read in place, would see the game's next writes with the early fence (ram_snapshot);
        // a copy taken now holds what a full frame wait guarantees. Memory still-running GPU work writes stays in place,
        // where queue order puts this read after those writes.
        let snapshot = !write && self.ram_snapshot(a, size);
        // Not imported for a copy: textures in imported memory lose their write tracking.
        let imported = if snapshot { None } else { self.imports.find(&self.dev, a, size) };
        if let Some((buf, off)) = imported {
            if off % align == 0 {
                crate::gpu::history::journal_fmt(format_args!("    storage {addr:#x}+{size:#x} {rw} imported"));
                return Some(vk::DescriptorBufferInfo { buffer: buf, offset: off, range: size as u64 });
            }
        }
        crate::gpu::history::journal_fmt(format_args!("    storage {addr:#x}+{size:#x} {rw} copy"));
        // A read-only copy serves every binding of the range in this submit (guest memory does not change during one).
        let key = super::hash_of(&(a, size, u32::MAX - 2));
        if !write {
            if let Some(&(buf, off)) = self.repacked.get(&key).filter(|(_, o)| o % align == 0) {
                return Some(vk::DescriptorBufferInfo { buffer: buf, offset: off, range: size as u64 });
            }
        }
        // Ones the stage writes are read back by the watcher: on discrete GPUs host-cached memory (the other arena is
        // write-combined, slow to read).
        let (buf, off, p) = if write && self.dev.discrete { self.readback.alloc(&self.dev, size)? } else { self.arena.alloc(&self.dev, size)? };
        crate::gpu::report_guard::engine_copy(std::slice::from_raw_parts_mut(p, size), a as *const u8);
        crate::gpu::vulkan::guard::patch(a, p, size);
        if write {
            self.writebacks.push((a, p, size));
        } else {
            self.repacked.insert(key, (buf, off));
        }
        Some(vk::DescriptorBufferInfo { buffer: buf, offset: off, range: size as u64 })
    }

    /// `at`: the bound texture slot (stage, index) it was read from, whose last resolution (Ctx::tex_memo) is tried first.
    /// `shadow`: the shader samples it with depth comparison, which only depth formats allow (the console compares a
    /// colour texture's red channel): a colour texture then binds nothing, as on Metal (gpu/metal).
    pub(super) unsafe fn texture_binding(&mut self, handle: Option<u64>, declared: vk::ImageViewType, shadow: bool, blended: bool, at: Option<(i32, i32)>) -> (vk::ImageView, vk::Sampler) {
        let Some(h) = handle else { return (vk::ImageView::null(), self.default_sampler) };
        // The handle with the pools it resolves in: the same handle in another pool is another texture.
        let hq = h | crate::nvn::api::active_pools_bits();
        let in_pass = |me: &Self, img: vk::Image| me.renders_to(&img);
        let memo = at.and_then(|(s, k)| Some((usize::try_from(s).ok().filter(|&s| s < 6)?, usize::try_from(k).ok().filter(|&k| k < TEX_MEMO)?)));
        if let Some((s, k)) = memo {
            let m = self.tex_memo[s][k];
            if m.gen == self.bindings_gen && m.handle == hq && m.declared == declared && m.shadow == shadow && m.blended == blended && !in_pass(self, m.image) {
                return (m.view, m.sampler);
            }
        }
        // Pools change between submits only (registration is CPU work): a handle resolves the same way within one,
        // except where its image is an attachment of the current pass (render-target feedback).
        let key = (hq, declared, shadow, blended);
        if let Some(&(img, v, s)) = self.bindings.get(&key) {
            if !in_pass(self, img) {
                if let Some((ms, mk)) = memo {
                    self.tex_memo[ms][mk] = TexMemo { gen: self.bindings_gen, handle: hq, declared, shadow, blended, image: img, view: v, sampler: s };
                }
                return (v, s);
            }
        }
        let (tex_id, sampler_id) = ((h & 0xFFFFF) as i32, ((h >> 20) & 0xFFF) as i32);
        let mut image = vk::Image::null();
        let mut one_level = false;
        let mut rect = false;
        let mut feedback = false;
        let mut twin = false;
        let view = crate::nvn::api::lookup_pool_texture(tex_id).and_then(|(obj, view)| {
            let (_, mut t) = crate::nvn::api::texture_snapshot(obj)?;
            one_level = t.levels <= 1;
            rect = t.target == crate::nvn::layout::NVN_TARGET_RECTANGLE;
            // Depth comparison of a colour texture: its memory read as depth (layout::depth_twin), which is what the
            // console compares; a depth texture over the same memory is that image.
            let mut colour = None;
            if shadow {
                if let Some(f) = crate::nvn::layout::depth_twin(t.format) {
                    colour = Some(t);
                    t.format = f;
                    let (d, _, _) = self.tex.locate(&t);
                    self.tex.depth_twins.insert(d);
                }
            }
            self.tex.get(&self.dev, &t)?;
            if let Some(c) = colour {
                twin = true;
                self.twin_from_colour(&c, &t);
            }
            let img = &self.tex.get(&self.dev, &t)?.0;
            if shadow && !super::format::aspects(img.format).contains(vk::ImageAspectFlags::DEPTH) {
                return None;
            }
            image = img.image;
            // Every barrier ends the pass, so the current pass began after the last one.
            if self.renders_to(&image) {
                feedback = true;
                if !self.dev.feedback_in_place {
                    return self.feedback_view(&t, view.as_ref(), declared);
                }
            }
            self.tex.sampled_view(&self.dev, &t, view.as_ref(), declared)
        });
        // Textures with one mip level and blended draws keep the game's anisotropy (gpu::sampler_anisotropy).
        let sampler = crate::nvn::api::lookup_pool_sampler(sampler_id).and_then(|d| self.tex.sampler(&self.dev, &d, blended || one_level, rect));
        let r = (view.unwrap_or(vk::ImageView::null()), sampler.unwrap_or(self.default_sampler));
        // A depth twin is checked at each binding: its colour image may be drawn again between two draws.
        if !feedback && !twin {
            self.bindings.insert(key, (image, r.0, r.1));
            if let Some((ms, mk)) = memo {
                self.tex_memo[ms][mk] = TexMemo { gen: self.bindings_gen, handle: hq, declared, shadow, blended, image, view: r.0, sampler: r.1 };
            }
        }
        r
    }

    /// Bindless textures, when a submit begins: drops the resolutions of pool slots registered again since the last
    /// (all of them when the samplers changed or the change log lost some).
    pub(super) fn bindless_submit(&mut self) {
        if self.dev.bindless.is_none() {
            return;
        }
        let mut changed = Vec::new();
        let (seq, complete) = crate::nvn::api::pool_changes_since(self.bl_pool_seq, &mut changed);
        self.bl_pool_seq = seq;
        let samplers = crate::nvn::api::samplers_gen();
        if !complete || samplers != self.bl_epoch || changed.contains(&-1) {
            self.bl_cache.clear();
            self.bl_by_slot.clear();
            self.bl_epoch = samplers;
        } else {
            // By the slots' own resolutions (bl_by_slot): a pass over the whole cache every submit would be too slow.
            for id in changed {
                for k in self.bl_by_slot.remove(&id).unwrap_or_default() {
                    self.bl_cache.remove(&k);
                }
            }
        }
    }

    /// Images leave the texture cache: what names them goes with them.
    pub(super) fn forget_images(&mut self, gone: &[super::texture::Image]) {
        if gone.is_empty() {
            return;
        }
        let gone: rustc_hash::FxHashSet<vk::Image> = gone.iter().map(|i| i.image).collect();
        // By handle, which a new image may get again.
        self.rendered_at.retain(|i, _| !gone.contains(i));
        let cache = &mut self.bl_cache;
        self.bl_by_slot.retain(|_, keys| {
            keys.retain(|k| {
                let stays = cache.get(k).is_some_and(|e| !gone.contains(&e.image));
                if !stays {
                    cache.remove(k);
                }
                stays
            });
            !keys.is_empty()
        });
    }

    /// Bindless textures: the packed word (bindless::Slots::word) for sampling handle `handle` as `declared`. Resolved
    /// once and kept across submits (texture_binding resolves every handle again in each) until the game registers the
    /// pool slot again (bindless_submit): a slot resolves to the state it was registered with (nvn::api::PoolSlot). Once
    /// per submit the texture's place (alias roots change as textures come and go) is checked and its image against guest
    /// memory. A texture the current pass renders to is sampled through its feedback copy (feedback_view), whose word is
    /// kept while the copy is that barrier epoch's (the depth buffer many passes read while testing against it).
    /// Returns the word, the image and the barrier epoch of the feedback copy the word names (0: none).
    unsafe fn bindless_word(&mut self, handle: Option<u64>, declared: vk::ImageViewType) -> (u32, vk::Image, u64) {
        let Some(h) = handle else { return (0, vk::Image::null(), 0) };
        let in_pass = |me: &Self, img: vk::Image| me.renders_to(&img);
        let key = (h | crate::nvn::api::active_pools_bits(), declared);
        let serial = self.tex.serial;
        if let Some(e) = self.bl_cache.get(&key).copied().filter(|e| e.resolved || e.serial == serial) {
            if in_pass(self, e.image) {
                if e.fb.0 == self.fb_epoch && e.serial == serial {
                    return (e.fb.1, e.image, e.fb.0);
                }
            } else {
                let mut ok = true;
                if e.serial != serial {
                    if let Some((own, root)) = e.place {
                        ok = self.tex.locate_desc(&own) == root;
                        if ok {
                            self.tex.get_desc(&self.dev, &root.0);
                        }
                    }
                    if let Some(e) = self.bl_cache.get_mut(&key).filter(|_| ok) {
                        e.serial = serial;
                    }
                }
                if ok {
                    return (e.word, e.image, 0);
                }
            }
        }
        let (tex_id, sampler_id) = ((h & 0xFFFFF) as i32, ((h >> 20) & 0xFFF) as i32);
        let mut image = vk::Image::null();
        let mut place = None;
        let mut fb_view = None;
        let mut rect = false;
        let view = crate::nvn::api::lookup_pool_texture(tex_id).and_then(|(obj, view)| {
            let (_, t) = crate::nvn::api::texture_snapshot(obj)?;
            rect = t.target == crate::nvn::layout::NVN_TARGET_RECTANGLE;
            let own = super::texture::Desc::of(&t);
            place = Some((own, self.tex.locate_desc(&own)));
            image = self.tex.get(&self.dev, &t)?.0.image;
            if in_pass(self, image) && !self.dev.feedback_in_place {
                fb_view = Some(self.feedback_view(&t, view.as_ref(), declared));
            }
            self.tex.sampled_view(&self.dev, &t, view.as_ref(), declared)
        });
        // The game's anisotropy: a pool slot's word serves every draw, blended or not (gpu::sampler_anisotropy).
        let sampler = crate::nvn::api::lookup_pool_sampler(sampler_id).and_then(|d| self.tex.sampler(&self.dev, &d, true, rect)).unwrap_or(self.default_sampler);
        let mut slots = match self.bl.take() {
            Some(s) => s,
            None => crate::gpu::vulkan::bindless::Slots::new(&self.dev, self.default_sampler),
        };
        let word = slots.word(&self.dev, view.unwrap_or(vk::ImageView::null()), declared, sampler);
        // The feedback copy is current for this barrier epoch (feedback_view took it if it was not).
        let fb = fb_view.map(|v| (self.fb_epoch, slots.word(&self.dev, v.unwrap_or(vk::ImageView::null()), declared, sampler)));
        if std::mem::take(&mut slots.warned) {
            self.warn("bindless textures: more views or samplers than the global arrays hold");
        }
        self.bl = Some(slots);
        let resolved = view.is_some();
        if !resolved && image != vk::Image::null() && matches!(declared, vk::ImageViewType::CUBE | vk::ImageViewType::CUBE_ARRAY) {
            self.warn("a shader samples a texture as a cube that cannot be viewed as one (it reads zero)");
        }
        if self.bl_cache.insert(key, BlEntry { word, image, place, serial, resolved, fb: fb.unwrap_or((0, 0)) }).is_none() {
            self.bl_by_slot.entry(crate::nvn::api::active_texture_slot(tex_id)).or_default().push(key);
        }
        fb.map_or((word, image, 0), |f| (f.1, image, f.0))
    }

    /// The frame history's journal: the image a draw samples through texture handle `handle`, its NVN format and size,
    /// and whether the current pass renders to it (sampled through its feedback copy).
    unsafe fn journal_texture(&mut self, handle: Option<u64>) {
        let Some(h) = handle else { return };
        let Some((obj, _)) = crate::nvn::api::lookup_pool_texture((h & 0xFFFFF) as i32) else { return };
        let Some((_, t)) = crate::nvn::api::texture_snapshot(obj) else { return };
        // Looked up, not refreshed: the journal records what the draw binds and must not change it (a refresh here
        // would hash guest memory and could upload or rebuild textures the draw itself skipped).
        let (d, level, layer) = self.tex.locate(&t);
        let Some(image) = self.tex.images.get(&d).map(|i| i.image) else { return };
        let fb = self.renders_to(&image);
        let (w, hgt, fmt) = (t.width, t.height, t.format);
        crate::gpu::history::journal_fmt(format_args!(
            "    sample {:x}:{fmt} {w}x{hgt} at {level}/{layer}{} @{:#x}",
            vk::Handle::as_raw(image),
            if fb { " feedback" } else { "" },
            t.storage,
        ));
    }

    /// Whether the draw being prepared renders to `image`: an attachment of the current pass, or of the pass a feedback
    /// copy ended (the draw resumes it).
    fn renders_to(&self, image: &vk::Image) -> bool {
        match &self.pass {
            Some(p) => p.images.contains(image),
            None => self.fb_paused.contains(image),
        }
    }

    /// A view of the feedback copy of texture `t` (an attachment of the current pass), taken now if this barrier epoch
    /// has none: the pass ends for the copy and resumes at the next draw.
    unsafe fn feedback_view(&mut self, t: &NvnTexture, view: Option<&crate::nvn::api::NvnTextureView>, declared: vk::ImageViewType) -> Option<vk::ImageView> {
        let (d, level, layer) = self.tex.locate(t);
        let fresh = self.fb_snaps.get(&d).is_some_and(|(e, _)| *e == self.fb_epoch);
        if !fresh {
            if !self.fb_snaps.contains_key(&d) {
                let snap = self.tex.create(&self.dev, &d)?;
                self.fb_snaps.insert(d, (0, snap));
            }
            let paused = self.pass.as_ref().map_or_else(|| std::mem::take(&mut self.fb_paused), |p| p.images.clone());
            self.end_pass();
            self.fb_paused = paused;
            let src = self.tex.images.get(&d)?;
            let (_, snap) = self.fb_snaps.get(&d)?;
            let aspect = format::aspects(src.format);
            let regions: Vec<vk::ImageCopy> = (0..src.levels)
                .map(|l| {
                    let sub = vk::ImageSubresourceLayers::default().aspect_mask(aspect).mip_level(l).layer_count(src.layers);
                    vk::ImageCopy::default().src_subresource(sub).dst_subresource(sub).extent(vk::Extent3D {
                        width: (src.extent.width >> l).max(1),
                        height: (src.extent.height >> l).max(1),
                        depth: (src.extent.depth >> l).max(1),
                    })
                })
                .collect();
            let args = [src.extent.width as u64, src.extent.height as u64, src.levels as u64, src.layers as u64];
            let (si, di) = (src.image, snap.image);
            self.checkpoint("feedback snapshot (W, H, levels, layers)", args);
            let epoch = self.fb_epoch;
            crate::gpu::history::journal_fmt(format_args!("  snapshot {:x} {}x{} epoch {epoch}", vk::Handle::as_raw(si), args[0], args[1]));
            self.fb_taken.push(si);
            self.rec.cmd(move |d, cb| d.device.cmd_copy_image(cb, si, vk::ImageLayout::GENERAL, di, vk::ImageLayout::GENERAL, &regions));
            self.barrier();
            self.fb_snaps.get_mut(&d)?.0 = self.fb_epoch;
        }
        let (_, snap) = self.fb_snaps.get_mut(&d)?;
        Textures::sampled_view_of(&self.dev, snap, (level, layer), t, view, declared)
    }

    /// Depth comparison of a colour texture the GPU drew (BotW's 448x448 R16 shadow array, drawn and compared every
    /// frame): the depth twin (layout::depth_twin) is made from guest memory, which a block-linear target the GPU drew
    /// does not hold. When the colour image was rendered since the twin last took it, its texels are copied into the twin
    /// (colour -> buffer -> depth: the same bytes, D16 / D32F read as the console's comparison does).
    unsafe fn twin_from_colour(&mut self, colour: &NvnTexture, twin: &NvnTexture) {
        let (cd, _, _) = self.tex.locate(colour);
        let (td, _, _) = self.tex.locate(twin);
        let Some(src) = self.tex.images.get(&cd) else { return };
        let Some(&drawn) = self.rendered_at.get(&src.image) else { return };
        if self.twin_copied.get(&td).is_some_and(|&c| c >= drawn) {
            return;
        }
        let Some(dst) = self.tex.images.get(&td) else { return };
        let (Some(ci), Some(ti)) = (crate::nvn::layout::format_info(colour.format), crate::nvn::layout::format_info(twin.format)) else { return };
        if ci.bytes != ti.bytes || ci.block_w != 1 || src.samples != vk::SampleCountFlags::TYPE_1 || (src.extent.width, src.extent.height, src.extent.depth) != (dst.extent.width, dst.extent.height, dst.extent.depth) {
            return;
        }
        let (levels, layers) = (src.levels.min(dst.levels), src.layers.min(dst.layers));
        let (mut colour_regions, mut depth_regions) = (Vec::new(), Vec::new());
        let mut offset = 0u64;
        for l in 0..levels {
            let extent = vk::Extent3D { width: (src.extent.width >> l).max(1), height: (src.extent.height >> l).max(1), depth: (src.extent.depth >> l).max(1) };
            let region = |aspect| {
                vk::BufferImageCopy::default()
                    .buffer_offset(offset)
                    .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(aspect).mip_level(l).layer_count(layers))
                    .image_extent(extent)
            };
            colour_regions.push(region(vk::ImageAspectFlags::COLOR));
            depth_regions.push(region(vk::ImageAspectFlags::DEPTH));
            offset += extent.width as u64 * extent.height as u64 * extent.depth as u64 * layers as u64 * ci.bytes as u64;
            offset = (offset + 15) & !15;
        }
        if self.twin_buf.as_ref().is_none_or(|b| b.size < offset) {
            if let Some(old) = self.twin_buf.take() {
                // Earlier submits may still copy through it.
                let _ = self.dev.device.device_wait_idle();
                self.dev.free_host_buffer(&old);
            }
            let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
            let Ok(b) = self.dev.mapped_device_buffer(offset.next_power_of_two(), usage) else { return };
            self.twin_buf = Some(b);
        }
        let buf = self.twin_buf.as_ref().unwrap().buffer;
        let (si, di) = (src.image, dst.image);
        let paused = self.pass.as_ref().map_or_else(|| std::mem::take(&mut self.fb_paused), |p| p.images.clone());
        self.end_pass();
        self.fb_paused = paused;
        self.barrier();
        crate::gpu::history::journal_fmt(format_args!("  depth twin {:x} from colour {:x}", vk::Handle::as_raw(di), vk::Handle::as_raw(si)));
        self.rec.cmd(move |d, cb| {
            d.device.cmd_copy_image_to_buffer(cb, si, vk::ImageLayout::GENERAL, buf, &colour_regions);
            let mb = vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags::TRANSFER_READ);
            d.device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[mb], &[], &[]);
            d.device.cmd_copy_buffer_to_image(cb, buf, di, vk::ImageLayout::GENERAL, &depth_regions);
        });
        self.barrier();
        self.twin_copied.insert(td, drawn);
        if self.rendered_at.len() > 1 << 16 {
            let keep = self.pass_serial.saturating_sub(1 << 16);
            self.rendered_at.retain(|_, s| *s > keep);
        }
    }

    unsafe fn image_binding(&mut self, handle: Option<u64>, declared: vk::ImageViewType) -> vk::ImageView {
        let Some(h) = handle else { return vk::ImageView::null() };
        let Some((obj, view)) = crate::nvn::api::lookup_pool_texture((h & 0xFFFFF) as i32) else { return vk::ImageView::null() };
        let Some((_, t)) = crate::nvn::api::texture_snapshot(obj) else { return vk::ImageView::null() };
        let Some((img, at_level, at_layer)) = self.tex.get(&self.dev, &t) else { return vk::ImageView::null() };
        img.mark_gpu_write();
        let (level, layer) = view.map_or((0, 0), |v| (v.min_level as u32, v.min_layer as u32));
        let (level, layer) = (level + at_level, layer + at_layer);
        let fmt = img.format;
        crate::gpu::history::journal_fmt(format_args!(
            "    image {:x}:{} {}x{}x{} at {level}/{layer} {declared:?} {fmt:?}",
            vk::Handle::as_raw(img.image),
            t.format,
            t.width,
            t.height,
            t.depth
        ));
        let layers = if declared == vk::ImageViewType::TYPE_2D || declared == vk::ImageViewType::TYPE_3D { 1 } else { img.layers - layer };
        Textures::view(&self.dev, img, declared, fmt, level, 1, layer, layers, [2, 3, 4, 5], None).unwrap_or(vk::ImageView::null())
    }

    /// The bound vertex streams as the pipeline reads them: in place, or repacked where the device needs aligned strides
    /// and offsets (or cannot read past a stride), and expanded where a stream steps per several instances.
    /// The vertex streams and attributes for the attribute locations `inputs` (the vertex stage's).
    fn vertex_layout(&self, inputs: &[u32]) -> Vec<VStream> {
        let attribs = self.enabled_attribs().filter(|(i, _)| inputs.contains(i));
        vertex_streams(&self.dev, attribs, &self.st.streams)
    }

    /// The enabled vertex attributes: location and bits.
    fn enabled_attribs(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let (attribs, streams) = (&self.st.attribs, self.st.streams.len());
        (0..attribs.as_slice().len()).filter_map(move |i| Some((i as u32, attribs.enabled(i, streams)?)))
    }
}

/// A pipeline description's vertex streams.
pub(in crate::gpu::vulkan) fn desc_streams(vl: &[VStream]) -> Vec<pipelines::Stream> {
    vl.iter().map(|v| (v.stream, v.stride, v.per_instance, v.attrs.iter().map(|a| (a.location, a.format, a.offset)).collect())).collect()
}

/// A vertex stage's translation state: attribute types from NVN attribute bits by location (unbound attributes read
/// (0, 0, 0, 1) from ZERO_STREAM), and the depth mode.
pub(in crate::gpu::vulkan) fn vertex_graphics_state(attribs: impl Iterator<Item = (usize, u32)>, depth_gl: bool) -> GraphicsState {
    let mut s = GraphicsState::engine();
    s.attribute_types = [AttributeType::Float; 32];
    for (i, bits) in attribs {
        if let (true, Some((_, t))) = (i < 32, format::vertex((bits >> 5) & 0x1FF)) {
            s.attribute_types[i] = t;
        }
    }
    s.origin_upper_left = true;
    s.depth_mode = depth_gl;
    s
}

/// A fragment stage's translation state: output types from the NVN formats its targets render in, by slot.
pub(in crate::gpu::vulkan) fn fragment_graphics_state(rendered: impl Iterator<Item = (usize, i32)>) -> GraphicsState {
    let mut s = GraphicsState::engine();
    for (i, nvn) in rendered {
        if i < 8 {
            s.fragment_output_types[i] = match format::kind(nvn) {
                format::Kind::Float => AttributeType::Float,
                format::Kind::Uint => AttributeType::Uint,
                format::Kind::Sint => AttributeType::Sint,
            };
        }
    }
    s.origin_upper_left = true;
    s
}

/// The vertex streams for NVN attribute bits by location (the vertex stage's inputs) and stream bits.
pub(in crate::gpu::vulkan) fn vertex_streams(dev: &Dev, attribs: impl Iterator<Item = (u32, u32)>, streams: &[u64]) -> Vec<VStream> {
    {
        let mut out: Vec<VStream> = Vec::new();
        for (i, b) in attribs {
            let Some((f, _)) = format::vertex((b >> 5) & 0x1FF) else { continue };
            let stream = b & 31;
            let bits = streams.get(stream as usize).copied().unwrap_or(0);
            let v = match out.iter_mut().position(|v| v.stream == stream) {
                Some(k) => &mut out[k],
                None => {
                    out.push(VStream {
                        stream,
                        stride: bits as u32,
                        src_stride: bits as u32,
                        divisor: (bits >> 32) as u32,
                        per_instance: bits >> 32 != 0,
                        repack: false,
                        attrs: Vec::new(),
                    });
                    out.last_mut().unwrap()
                }
            };
            let src_size = format::vertex_size(f);
            let unpack = crate::gpu::packed_vertex::packed_integers((b >> 5) & 0x1FF).filter(|&signed| !dev.packed_vertex_integers[signed as usize]);
            let (f, size) = match unpack {
                Some(false) => (vk::Format::R16G16B16A16_UINT, 8),
                Some(true) => (vk::Format::R16G16B16A16_SINT, 8),
                None => (f, src_size),
            };
            v.attrs.push(VAttr { location: i, format: f.as_raw(), offset: b >> 14, src_offset: b >> 14, size, src_size, unpack });
        }
        let align = dev.vertex_align.max(1);
        for v in out.iter_mut() {
            let misaligned = v.stride % align != 0 || v.attrs.iter().any(|a| a.offset % align != 0);
            let beyond = !dev.beyond_stride && v.attrs.iter().any(|a| a.offset + a.src_size > v.stride);
            let unpacks = v.attrs.iter().any(|a| a.unpack.is_some());
            if misaligned || beyond || unpacks || v.divisor > 1 {
                v.repack = true;
                let mut off = 0;
                for a in v.attrs.iter_mut() {
                    a.offset = off;
                    off += a.size.next_multiple_of(align.max(4));
                }
                v.stride = off.max(align);
            }
        }
        out
    }
}

impl Ctx {
    /// Adds a new pipeline to the pipeline list, and checks that the entry gives back this pipeline (listed.rs). Entries
    /// have NVN's default provoking vertex: pipelines with the other are made when drawn.
    unsafe fn record_pipeline(&self, mode: i32, vstage: &Stage, _gstage: Option<&Stage>, fstage: Option<&Stage>, desc: &pipelines::Desc) {
        let Some(pass) = self.pass.as_ref().filter(|_| !desc.first_provokes) else { return };
        // Entries carry the alpha test function but not its reference: a stage translated with one is not listed.
        if crate::nvn::state::alpha_test(self.st.color_state, self.st.colors.len()).is_some() {
            return;
        }
        // A stage translated for a buffer texture is not what the entry names: entries do not carry the textures' targets.
        let buffers = |s: &Stage| s.bindings.iter().any(|b| matches!(b.feed, Feed::Texture { buffer: true, .. }));
        if buffers(vstage) || fstage.is_some_and(buffers) {
            return;
        }
        // Nor are the sample mask, depth bounds and a count of viewports.
        if desc.several_viewports || self.st.sample_mask != u32::MAX || (self.dev.depth_bounds && self.st.depth_bounds.is_some()) {
            return;
        }
        let (attribs, streams) = (&self.st.attribs, self.st.streams.len());
        let e = nxport_pipelines::Entry {
            vs: crate::gpu::vulkan::listed::name(vstage.known.full),
            fs: fstage.map(|f| crate::gpu::vulkan::listed::name(f.known.full)),
            point_size: self.st.point_size.to_bits(),
            depth_gl: desc.gl_depth,
            y_negate: !desc.upper_left,
            color_state: self.st.color_state,
            channel_mask: self.st.channel_mask.unwrap_or(u32::MAX),
            depth_pf: 0,
            color_pfs: [0; 8],
            blends: self.st.blend,
            attr_bits: vstage.known.inputs.iter().map(|&l| attribs.enabled(l as usize, streams)).collect(),
            streams: self.st.streams.clone(),
            nvn: Some(nxport_pipelines::Nvn {
                colors: pass.nvn_colors,
                depth: pass.nvn_depth,
                samples: pass.samples.as_raw(),
                mode: mode as u32,
                restart: self.st.prim_restart.is_some(),
                polygon: self.st.polygon,
                depth_stencil: self.st.depth_stencil.unwrap_or_else(state::default_depth_stencil),
                multisample: self.st.multisample,
                depth_clamp: self.st.depth_clamp,
            }),
            tiny: false,
        }
        .normalized();
        let back = crate::gpu::vulkan::listed::desc(&self.dev, &e, vstage, fstage);
        let keys = crate::gpu::vulkan::listed::stage_keys(&self.dev, &e, vstage, fstage);
        if back.as_ref() != Some(desc) || keys != Some((vstage.id.key, fstage.map(|f| f.id.key))) {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                println!("[vulkan] pipeline list entry does not give back its pipeline: {}\n  drawn  {desc:?}\n  listed {back:?}\n  stage keys {keys:?}", e.line());
            }
        }
        crate::gpu::pipeline_list::record(e);
    }

    /// Binds vertex buffer `binding` unless the command buffer has it bound already (Bound).
    fn vertex_buffer(&mut self, binding: u32, buf: vk::Buffer, off: u64, size: usize) {
        let size = size as u64;
        match self.bound.vertex.get_mut(binding as usize) {
            Some(b) if *b == (buf, off, size) => {}
            b => {
                if let Some(b) = b {
                    *b = (buf, off, size);
                }
                self.rec.op(record::Op::VertexBuffer(binding, buf, off, size));
            }
        }
    }

    /// Binds the index buffer unless the command buffer has it bound already (Bound).
    fn index_buffer_bind(&mut self, buf: vk::Buffer, off: u64, ty: vk::IndexType) {
        if self.bound.index != Some((buf, off, ty)) {
            self.bound.index = Some((buf, off, ty));
            self.rec.op(record::Op::IndexBuffer(buf, off, ty));
        }
    }

    unsafe fn bind_vertex_buffers(&mut self, vl: &[VStream], call: &Draw, base_instance: i32, instances: i32) {
        self.vertex_buffer(pipelines::ZERO_STREAM, self.zeros.buffer, 0, self.zeros.size as usize);
        for v in vl {
            let (addr, size) = self.st.vertex_buffers.get(v.stream as usize).copied().unwrap_or((0, 0));
            let a = crate::nvn::api::translate_virtual(addr as usize);
            let bound = if a <= 0x10000 || size == 0 {
                Some((self.zeros.buffer, 0, self.zeros.size as usize))
            } else if !v.repack {
                if let Some(&b) = self.vb_memo.get(&(a, size)) {
                    self.vertex_buffer(v.stream, b.0, b.1, size);
                    continue;
                }
                // What GPU work wrote: its shadow.
                if let Some(b) = self.shadow(a, size, false) {
                    self.vertex_buffer(v.stream, b.0, b.1, size);
                    continue;
                }
                if let Some(b) = self.cached(a, size) {
                    self.vertex_buffer(v.stream, b.0, b.1, size);
                    continue;
                }
                // A copy, once per submit; never the imported pool in place. Vertex data read in place loses the device on
                // NVIDIA (the first draw from a pool the game has just filled), and copies cost nothing measurable here.
                let key = super::hash_of(&(a, size, u32::MAX));
                let b = match self.repacked.get(&key) {
                    Some(&b) => Some(b),
                    None => {
                        let b = self.arena.copy(&self.dev, std::slice::from_raw_parts(a as *const u8, size));
                        if let Some(b) = b {
                            self.repacked.insert(key, b);
                        }
                        b
                    }
                };
                if let Some(b) = b {
                    self.vb_memo.insert((a, size), b);
                }
                b.map(|(b, o)| (b, o, size))
            } else {
                // Elements to write: every vertex the draw can fetch, or every instance it draws.
                let n = if v.per_instance && matches!(call, Draw::Indirect { .. }) {
                    size / (v.src_stride as usize).max(1) * (v.divisor as usize).max(1)
                } else if v.per_instance {
                    base_instance.max(0) as usize + instances.max(0) as usize
                } else {
                    match *call {
                        Draw::Arrays { first, count } => first.max(0) as usize + count.max(0) as usize,
                        Draw::Elements { index_type, count, addr, base_vertex } => {
                            (self.max_index(index_type, count, addr) as i64 + base_vertex as i64 + 1).max(0) as usize
                        }
                        // Not known without reading GPU memory: every element the bound stream holds.
                        Draw::Indirect { .. } => size / (v.src_stride as usize).max(1),
                    }
                };
                let max = usize::try_from(self.dev.max_allocation).unwrap_or(usize::MAX);
                let n = repacked_elements(v, size, n, base_instance.max(0) as usize, self.dev.zero_past_vertices, max);
                let bytes = n * v.stride as usize;
                // Per-vertex streams: repacked once for all their elements and kept across submits while the write
                // tracking shows their guest bytes unchanged (most are static meshes).
                if !v.per_instance && size <= REPACK_CACHE_MAX {
                    // Checked once per submit (guest memory does not change during one).
                    let skey = super::hash_of(&(a, size, v, n, u32::MAX - 1));
                    if let Some(&b) = self.repacked.get(&skey) {
                        self.vertex_buffer(v.stream, b.0, b.1, bytes);
                        continue;
                    }
                    if let Some(b) = self.cached_repack(a, size, v, n) {
                        self.repacked.insert(skey, (b, 0));
                        self.vertex_buffer(v.stream, b, 0, bytes);
                        continue;
                    }
                }
                // The same stream repacked the same way earlier in this submit (guest memory does not change during
                // one).
                let key = super::hash_of(&(a, size, v, n, base_instance));
                if let Some(&b) = self.repacked.get(&key) {
                    self.vertex_buffer(v.stream, b.0, b.1, bytes);
                    continue;
                }
                let src = std::slice::from_raw_parts(a as *const u8, size);
                let mut data = vec![0u8; bytes];
                for e in 0..n {
                    // A stream stepping per `divisor` instances: element base + i reads source element base + i / d.
                    let from = if v.per_instance && v.divisor > 1 {
                        let b = base_instance.max(0) as usize;
                        if e < b { e } else { b + (e - b) / v.divisor as usize }
                    } else {
                        e
                    };
                    for at in &v.attrs {
                        at.copy(src, from * v.src_stride as usize, &mut data, e * v.stride as usize);
                    }
                }
                let b = self.arena.copy(&self.dev, &data);
                if let Some(b) = b {
                    self.repacked.insert(key, b);
                }
                b.map(|(b, o)| (b, o, bytes))
            };
            if let Some((buf, off, size)) = bound {
                self.vertex_buffer(v.stream, buf, off, size);
            }
        }
    }

    /// Warns once per kind when a CPU transform (vertex repack, index widening or restart rewrite, max index) reads guest
    /// memory that GPU work in this submit, or one still running, writes: the CPU sees the bytes from before those
    /// writes, unlike the in-place and GPU-copied paths (gpu_written_vertices).
    fn note_cpu_read_of_gpu_write(&self, what: &'static str, a: usize, len: usize) {
        if !self.gpu_writes(a, a + len) {
            return;
        }
        static SEEN: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
        let mut seen = SEEN.lock().unwrap();
        if !seen.contains(&what) {
            seen.push(what);
            println!("[!] Gfx: {what} reads GPU-written memory on the CPU ({a:#x}, {len:#x} bytes): it may use the bytes from before the GPU writes");
        }
    }

    /// Stream `v` at host `a` (`size` bytes) repacked for all its elements (at least `n`), from the cache when its
    /// guest bytes still hash the same, else made now.
    unsafe fn cached_repack(&mut self, a: usize, size: usize, v: &VStream, n: usize) -> Option<vk::Buffer> {
        let key = super::hash_of(&(a, size, v));
        let frame = crate::gpu::vulkan::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed);
        let token = super::texture::hash_bytes(std::slice::from_raw_parts(a as *const u8, size));
        if let Some(e) = self.repack_cache.get_mut(&key) {
            if e.elems >= n && e.token == token {
                e.used = frame;
                return Some(e.buf.buffer);
            }
        }
        self.note_cpu_read_of_gpu_write("vertex repack", a, size);
        let stride = v.stride as usize;
        // The whole stream, for the draws after this one (a stream with no stride has one element, repeated).
        let elems = if v.src_stride == 0 { n } else { n.max(size.div_ceil(v.src_stride as usize)) };
        let buf = self.dev.host_buffer((elems * stride).max(16) as u64, vk::BufferUsageFlags::VERTEX_BUFFER).ok()?;
        let dst = std::slice::from_raw_parts_mut(buf.ptr, elems * stride);
        dst.fill(0);
        let src = std::slice::from_raw_parts(a as *const u8, size);
        for e in 0..elems {
            for at in &v.attrs {
                at.copy(src, e * v.src_stride as usize, dst, e * stride);
            }
        }
        crate::gpu::vulkan::note_copied(elems * stride);
        let b = buf.buffer;
        if let Some(old) = self.repack_cache.insert(key, RepackedStream { buf, elems, token, used: frame }) {
            // Submits in flight may still read it.
            self.staging.push(old.buf);
        }
        Some(b)
    }

    /// The largest index an indexed draw uses (restart indices excluded).
    /// (Guest memory does not change during a submit: each range is scanned once per submit.)
    unsafe fn max_index(&mut self, index_type: i32, count: i32, addr: u64) -> u32 {
        let a = crate::nvn::api::translate_virtual(addr as usize);
        if a < 0x10000 || count <= 0 {
            return 0;
        }
        let n = count as usize;
        let r = self.st.prim_restart;
        let key = (a, count, index_type, r);
        if let Some(&m) = self.max_indices.get(&key) {
            return m;
        }
        self.note_cpu_read_of_gpu_write("max index", a, n << index_type.clamp(0, 2));
        let keep = |i: u32| r != Some(i);
        let m = match index_type {
            0 => std::slice::from_raw_parts(a as *const u8, n).iter().map(|&i| i as u32).filter(|&i| keep(i)).max().unwrap_or(0),
            1 => guest_values::<u16>(a, n).map(|i| i as u32).filter(|&i| keep(i)).max().unwrap_or(0),
            _ => guest_values::<u32>(a, n).filter(|&i| keep(i)).max().unwrap_or(0),
        };
        self.max_indices.insert(key, m);
        m
    }

    unsafe fn index_buffer(&mut self, index_type: i32, count: i32, addr: u64) -> Option<(vk::Buffer, u64, vk::IndexType)> {
        let a = crate::nvn::api::translate_virtual(addr as usize);
        if a < 0x10000 || count <= 0 {
            return None;
        }
        let n = count as usize;
        let restart = self.st.prim_restart;
        match index_type {
            // 8-bit indices: widened to 16 bits (vectorized fast expansion).
            0 => {
                self.note_cpu_read_of_gpu_write("8-bit index widening", a, n);
                let src = std::slice::from_raw_parts(a as *const u8, n);
                let mut wide = vec![0u16; n];
                if let Some(r) = restart {
                    let r = r as u8;
                    for (dst, &i) in wide.iter_mut().zip(src) {
                        *dst = if i == r { 0xFFFF } else { i as u16 };
                    }
                } else {
                    for (dst, &i) in wide.iter_mut().zip(src) {
                        *dst = i as u16;
                    }
                }
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, n * 2);
                self.arena.copy(&self.dev, bytes).map(|(b, o)| (b, o, vk::IndexType::UINT16))
            }
            1 if restart.is_some_and(|r| r != 0xFFFF) => {
                let r = restart.unwrap();
                self.note_cpu_read_of_gpu_write("16-bit restart rewrite", a, n * 2);
                let v: Vec<u8> = guest_values::<u16>(a, n).flat_map(|i| if i as u32 == r { 0xFFFF } else { i }.to_le_bytes()).collect();
                self.arena.copy(&self.dev, &v).map(|(b, o)| (b, o, vk::IndexType::UINT16))
            }
            1 => {
                // In place only at 4-byte aligned offsets: Metal (under MoltenVK) needs them for 16-bit indices too, and
                // would pass 2-mod-4 offsets through (garbage indices).
                if let Some((b, o)) = self.shadow(a, n * 2, false).filter(|(_, o)| o % 4 == 0) {
                    return Some((b, o, vk::IndexType::UINT16));
                }
                if let Some((b, o)) = self.cached(a, n * 2) {
                    return Some((b, o, vk::IndexType::UINT16));
                }
                let x = if self.ram_snapshot(a, n * 2) { None } else { self.imports.find(&self.dev, a, n * 2).filter(|(_, o)| o % 4 == 0) };
                if x.is_some() {
                    crate::gpu::vulkan::guard::note_read(a, n * 2);
                }
                x.or_else(|| self.arena.copy(&self.dev, std::slice::from_raw_parts(a as *const u8, n * 2)))
                    .map(|(b, o)| (b, o, vk::IndexType::UINT16))
            }
            _ if restart.is_some_and(|r| r != u32::MAX) => {
                let r = restart.unwrap();
                self.note_cpu_read_of_gpu_write("32-bit restart rewrite", a, n * 4);
                let v: Vec<u8> = guest_values::<u32>(a, n).flat_map(|i| if i == r { u32::MAX } else { i }.to_le_bytes()).collect();
                self.arena.copy(&self.dev, &v).map(|(b, o)| (b, o, vk::IndexType::UINT32))
            }
            _ => {
                if let Some((b, o)) = self.shadow(a, n * 4, false).filter(|(_, o)| o % 4 == 0) {
                    return Some((b, o, vk::IndexType::UINT32));
                }
                if let Some((b, o)) = self.cached(a, n * 4) {
                    return Some((b, o, vk::IndexType::UINT32));
                }
                let x = if self.ram_snapshot(a, n * 4) { None } else { self.imports.find(&self.dev, a, n * 4).filter(|(_, o)| o % 4 == 0) };
                if x.is_some() {
                    crate::gpu::vulkan::guard::note_read(a, n * 4);
                }
                x.or_else(|| self.arena.copy(&self.dev, std::slice::from_raw_parts(a as *const u8, n * 4)))
                    .map(|(b, o)| (b, o, vk::IndexType::UINT32))
            }
        }
    }

    /// Whether pipelines have all 16 viewports: a stage writing gl_ViewportIndex picks one.
    fn several_viewports(&self) -> bool {
        self.dev.multi_viewport && crate::nvn::viewports::several(&self.st.viewports).is_some()
    }

    unsafe fn dynamic_state(&mut self) {
        let Some(p) = &self.pass else { return };
        // No command setting it since the previous draw of this pass.
        let gen = (self.dynamic_gen, self.pass_gen, crate::nvn::api::window_origin_mode());
        if self.dynamic_seen == Some(gen) {
            return;
        }
        self.dynamic_seen = Some(gen);
        let (pw, ph) = p.extent;
        let (x, y, mut w, mut h) = self.st.viewport;
        if w <= 0 || h <= 0 {
            (w, h) = (pw as i32, ph as i32);
        }
        let (near, far) = self.st.depth_range;
        // Window y = 0 is memory row 0 in both NVN origin modes; upper-left flips NDC y (Vulkan's points down).
        let upper_left = crate::nvn::api::window_origin_mode() == 1;
        let viewport = |[x, y, w, h]: [f32; 4], [near, far]: [f32; 2]| {
            let (y, h) = if upper_left { (y + h, -h) } else { (y, h) };
            vk::Viewport { x, y, width: w, height: h, min_depth: near, max_depth: far }
        };
        let rect = crate::nvn::viewports::exact(&self.st.viewports).filter(|r| r[2] > 0.0 && r[3] > 0.0);
        let vp = viewport(rect.unwrap_or([x as f32, y as f32, w as f32, h as f32]), [near, far]);
        let scissor = |(sx, sy, sw, sh): (i32, i32, i32, i32)| {
            let (x0, y0) = (sx.clamp(0, pw as i32), sy.clamp(0, ph as i32));
            let (x1, y1) = (sx.saturating_add(sw).clamp(0, pw as i32), sy.saturating_add(sh).clamp(0, ph as i32));
            vk::Rect2D {
                offset: vk::Offset2D { x: x0, y: y0 },
                extent: vk::Extent2D { width: (x1 - x0).max(0) as u32, height: (y1 - y0).max(0) as u32 },
            }
        };
        let sc = scissor(self.st.scissor.unwrap_or((0, 0, pw as i32, ph as i32)));
        let several = crate::nvn::viewports::several(&self.st.viewports).filter(|_| self.dev.multi_viewport).map(|v| {
            let (mut vps, mut scs) = ([vp; 16], [sc; 16]);
            for i in 1..16 {
                scs[i] = scissor(v.scissors[i].into());
                // A viewport never set has no size, which Vulkan does not take: nothing shows through it.
                if v.rects[i][2] > 0.0 && v.rects[i][3] > 0.0 {
                    vps[i] = viewport(v.rects[i], v.depth[i]);
                } else {
                    scs[i].extent = vk::Extent2D { width: 0, height: 0 };
                }
            }
            Box::new((vps, scs))
        });
        // The viewport and scissor in effect, which a pick's repeated draw puts back (pick.rs).
        self.cur_viewport = vp;
        self.cur_scissor = sc;
        // Unchanged since the previous draw of this pass: nothing to set.
        let key = {
            use std::hash::Hasher;
            let mut hs = rustc_hash::FxHasher::default();
            for f in [vp.x, vp.y, vp.width, vp.height, vp.min_depth, vp.max_depth] {
                hs.write_u32(f.to_bits());
            }
            hs.write_i32(sc.offset.x);
            hs.write_i32(sc.offset.y);
            hs.write_u32(sc.extent.width);
            hs.write_u32(sc.extent.height);
            for v in self.st.stencil.iter().flatten() {
                hs.write_u32(*v);
            }
            for f in self.st.blend_color {
                hs.write_u32(f.to_bits());
            }
            let (factor, units, clamp) = self.st.polygon_offset;
            for f in [factor, units, clamp] {
                hs.write_u32(f.to_bits());
            }
            hs.write_u32(self.st.line_width.to_bits());
            for (v, s) in several.iter().flat_map(|a| a.0.iter().zip(&a.1)) {
                for f in [v.x, v.y, v.width, v.height, v.min_depth, v.max_depth] {
                    hs.write_u32(f.to_bits());
                }
                for n in [s.offset.x as u32, s.offset.y as u32, s.extent.width, s.extent.height] {
                    hs.write_u32(n);
                }
            }
            if let Some((lo, hi)) = self.st.depth_bounds {
                hs.write_u32(lo.to_bits());
                hs.write_u32(hi.to_bits());
            }
            hs.finish()
        };
        if self.dynamic_memo == Some(key) {
            return;
        }
        self.dynamic_memo = Some(key);
        let [r, vm, wm] = self.st.stencil;
        let blend = self.st.blend_color;
        let (factor, units, clamp) = self.st.polygon_offset;
        // Widths the device does not support are clamped to its range; without wideLines every line is one pixel wide.
        let line_width = self.dev.wide_lines.then(|| {
            let [lo, hi] = self.dev.limits.line_width_range;
            self.st.line_width.clamp(lo, hi.max(lo))
        });
        let bounds = self.st.depth_bounds.filter(|_| self.dev.depth_bounds);
        self.rec.cmd(move |d, cb| {
            let d = &d.device;
            match &several {
                Some(a) => {
                    d.cmd_set_viewport(cb, 0, &a.0);
                    d.cmd_set_scissor(cb, 0, &a.1);
                }
                None => {
                    d.cmd_set_viewport(cb, 0, &[vp]);
                    d.cmd_set_scissor(cb, 0, &[sc]);
                }
            }
            for (face, i) in [(vk::StencilFaceFlags::FRONT, 0), (vk::StencilFaceFlags::BACK, 1)] {
                d.cmd_set_stencil_reference(cb, face, r[i]);
                d.cmd_set_stencil_compare_mask(cb, face, vm[i]);
                d.cmd_set_stencil_write_mask(cb, face, wm[i]);
            }
            d.cmd_set_blend_constants(cb, &blend);
            d.cmd_set_depth_bias(cb, units, clamp, factor);
            if let Some(w) = line_width {
                d.cmd_set_line_width(cb, w);
            }
            if let Some((lo, hi)) = bounds {
                d.cmd_set_depth_bounds(cb, lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
            }
        });
    }
}

