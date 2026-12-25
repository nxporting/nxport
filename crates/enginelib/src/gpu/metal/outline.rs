// The outline of what the editor has selected: each draw the recorded commands name it in (Cmd::Object) is made once more
// after its own, with a fragment stage of ours that marks the nearest depth it is drawn at in each pixel, whatever is in
// front; at the present a pass paints the pixels it is not drawn in at all next to those where the depth the frame left
// is its own (seen). What stands in front of it gets no line, and from inside a building there is little to outline.

use objc2_metal::{
    MTLBlitCommandEncoder, MTLCommandEncoder, MTLLoadAction, MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLStoreAction, MTLTexture, MTLTextureType,
};

use super::*;

/// Our fragment stage for the draws, and where it marks: after a header word (the rows it may write, 0 for none), the
/// nearest depth it is drawn at in each pixel (rows of a fixed length; none: all bits set).
pub(super) const ENTRY: &str = "nx_outline";
const MASK_BUFFER: usize = 27;
const HEADER: usize = 16;
const ROW: usize = 4096;
const ROWS: usize = 2304;
const SOURCE: &str = "#include <metal_stdlib>
using namespace metal;
fragment void nx_outline(float4 at [[position]], device atomic_uint* mask [[buffer(27)]]) {
    uint rows = atomic_load_explicit(&mask[0], memory_order_relaxed);
    uint2 p = uint2(at.xy);
    if (p.x < 4096 && p.y < rows) atomic_fetch_min_explicit(&mask[4 + p.y * 4096 + p.x], as_type<uint>(at.z), memory_order_relaxed);
}
";
/// The pass over the picture: k = the marks' size (xy) and the picture's (zw). A mark counts where the depth the frame
/// left there is its own, within a little: polygon offset moves depths by a fixed amount, which the depth a fragment stage is
/// given leaves out; up close a share of 1 - depth (about near / distance in OpenGL's depths: a share of the distance) is more.
const PAINT: &str = "#include <metal_stdlib>
using namespace metal;
struct V { float4 at [[position]]; };
vertex V nx_outline_v(uint i [[vertex_id]]) {
    float2 p = float2((i << 1) & 2, i & 2);
    V v; v.at = float4(p * 2.0 - 1.0, 0.0, 1.0); return v;
}
static bool drawn(device const uint* mask, int2 q) {
    return mask[4 + q.y * 4096 + q.x] != 0xffffffffu;
}
static bool seen(device const uint* mask, depth2d<float> depth, int2 q) {
    uint v = mask[4 + q.y * 4096 + q.x];
    if (v == 0xffffffffu) return false;
    float left = depth.read(uint2(q));
    return abs(as_type<float>(v) - left) <= max(1e-4, 0.003 * (1.0 - left));
}
fragment float4 nx_outline_f(V in [[stage_in]], device const uint* mask [[buffer(0)]], constant float4& k [[buffer(1)]],
                             constant float4& color [[buffer(2)]], depth2d<float> depth [[texture(0)]]) {
    float2 scale = k.xy / k.zw;
    int2 size = int2(k.xy);
    int2 c = int2(in.at.xy * scale);
    if (c.x >= size.x || c.y >= size.y || drawn(mask, c)) discard_fragment();
    // About OUTLINE_WIDTH (2.5) pixels of the picture, in marks.
    int r = max(1, int(ceil(2.5 * max(scale.x, scale.y))));
    for (int y = -r; y <= r; y++) {
        for (int x = -r; x <= r; x++) {
            int2 q = c + int2(x, y);
            if (x * x + y * y > r * r || q.x < 0 || q.y < 0 || q.x >= size.x || q.y >= size.y) continue;
            if (seen(mask, depth, q)) return color;
        }
    }
    discard_fragment();
    return float4(0.0);
}
";
/// NVN depth state: the test on, always passing, writing nothing; no stencil test.
const DEPTH_ALWAYS: u64 = 1 | 8 << 2;

/// How wide the outline is, in pixels of the picture shown (the radius its stage paints in).
pub const OUTLINE_WIDTH: f32 = 2.5;
/// The width of the picture last shown, in pixels.
static PICTURE_WIDTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The width of the picture last shown with an outline pass, in pixels.
pub fn picture_width() -> Option<u32> {
    Some(PICTURE_WIDTH.load(std::sync::atomic::Ordering::Relaxed)).filter(|&w| w != 0)
}

/// A depth target the draws were made against: its key (translated::root_id), the texture, level and layer, its size, and
/// the storage of the game's texture it is.
type Target = (u64, Tex, usize, usize, usize, u64);

#[derive(Default)]
pub(super) struct Outline {
    /// What is drawn of the one selected (the objects Cmd::Object names), and where its own uniform blocks are if it is
    /// one copy of a model drawn many times at once: those draws are of every copy, each binding its own block.
    pub(super) objects: Vec<u64>,
    pub(super) blocks: Vec<u64>,
    /// The colour it is outlined in.
    pub(super) color: [f32; 4],
    /// The view of the world it is marked in: the depth target the game names as that view's, else the largest its draws
    /// were made against in the frame before (its reflections and the like have smaller ones). The ones of this frame so far.
    main: Option<Target>,
    targets: Vec<Target>,
    /// The size of the picture the marks are of, once something is marked this frame.
    marked: Option<[usize; 2]>,
}

impl Outline {
    pub(super) fn new(objects: Vec<u64>, blocks: Vec<u64>, color: [f32; 4]) -> Self {
        Outline { objects, blocks, color, ..Default::default() }
    }
}

/// Where the marks go, and where those of other views go (nowhere: a header of 0 rows).
pub(super) struct Masks {
    marks: Retained<ProtocolObject<dyn MTLBuffer>>,
    none: Retained<ProtocolObject<dyn MTLBuffer>>,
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
    /// After a draw: if it is of the one selected, draws it again with our fragment stage (see plan_draw), marking where
    /// it is seen.
    pub(super) fn outline_draw(&self, st: &mut State, draw: impl FnOnce(&Self, &mut State)) {
        let Some(o) = st.outline.as_ref() else { return };
        // The views of the world, drawn with a depth test; not shadows (no colours).
        if !o.objects.contains(&st.object) || st.colors.is_empty() || st.depth.is_none() || st.depth_stencil & 1 == 0 {
            return;
        }
        if !o.blocks.is_empty() && !st.uniform_buffers.iter().any(|(_, &(at, _))| o.blocks.contains(&at)) {
            return;
        }
        let depth_stencil = st.depth_stencil;
        st.depth_stencil = depth_stencil & !0x7f | DEPTH_ALWAYS;
        st.outline_probes = true;
        draw(self, st);
        st.outline_probes = false;
        st.depth_stencil = depth_stencil;
    }

    /// The draw being made again, in the open encoder: where it marks.
    pub(super) fn outline_record(&self, st: &mut State) {
        let (Some(enc), Some((target, level, layer))) = (st.enc.clone(), st.enc_depth.clone()) else { return };
        let scale = st.cached_rts.as_ref().map_or(1, |c| c.scale) as usize;
        let (x, y, w, h) = st.viewport.unwrap_or_default();
        if st.outline_mask.is_none() {
            st.outline_mask = self.outline_masks();
        }
        let storage = super::pick::depth_storage(st);
        let (Some(masks), Some(o)) = (st.outline_mask.as_ref(), st.outline.as_mut()) else { return };
        let key = translated::root_id(&target);
        if !o.targets.iter().any(|t| t.0 == key) {
            let size = (target.width() >> level).max(1) * (target.height() >> level).max(1);
            o.targets.push((key, target, level, layer, size, storage));
        }
        // Another view drawn into the same target (a smaller one, every few frames) is not the picture's.
        let main_view = st.main_viewport.is_none_or(|m| m == (x, y, w, h));
        if main_view && o.main.as_ref().is_some_and(|m| m.0 == key) {
            let size = [((x + w).max(0) as usize * scale).min(ROW), ((y + h).max(0) as usize * scale).min(ROWS)];
            o.marked = Some(o.marked.map_or(size, |m| [m[0].max(size[0]), m[1].max(size[1])]));
            enc.push(issuer::Op::FBuf(masks.marks.clone(), 0, MASK_BUFFER));
        } else {
            enc.push(issuer::Op::FBuf(masks.none.clone(), 0, MASK_BUFFER));
        }
    }

    fn outline_masks(&self) -> Option<Masks> {
        let marks = self.device.newBufferWithLength_options(HEADER + 4 * ROW * ROWS, MTLResourceOptions::StorageModeShared)?;
        let none = self.device.newBufferWithLength_options(HEADER, MTLResourceOptions::StorageModeShared)?;
        // SAFETY: new buffers of those lengths, not yet used by the GPU.
        unsafe {
            std::ptr::write_bytes(marks.contents().as_ptr() as *mut u8, 0xff, HEADER + 4 * ROW * ROWS);
            (marks.contents().as_ptr() as *mut u32).write(ROWS as u32);
            std::ptr::write_bytes(none.contents().as_ptr() as *mut u8, 0, HEADER);
        }
        Some(Masks { marks, none })
    }

    /// At the present: paints the outline into the picture shown, clears the marks for the next frame, and takes the
    /// view to mark in then.
    pub(super) fn outline_paint(&self, st: &mut State, picture: &Tex) {
        let Some(o) = st.outline.as_mut() else { return };
        PICTURE_WIDTH.store(picture.width() as u32, std::sync::atomic::Ordering::Relaxed);
        let (main, marked, color) = (o.main.take(), o.marked.take(), o.color);
        let targets = std::mem::take(&mut o.targets);
        // (Smaller targets made over the same memory at other times of the frame share its storage: the largest is it.)
        let named = (0..targets.len()).filter(|&i| st.main_depth != 0 && targets[i].5 == st.main_depth).max_by_key(|&i| targets[i].4);
        o.main = match named {
            Some(i) => targets.into_iter().nth(i),
            None => targets.into_iter().max_by_key(|t| t.4),
        };
        let (Some((_, depth, level, layer, _, _)), Some(size)) = (main, marked) else { return };
        let Some(marks) = st.outline_mask.as_ref().map(|m| m.marks.clone()) else { return };
        let Some(pipeline) = self.outline_pipeline(picture.pixelFormat()) else { return };
        let depth = if level == 0 && layer == 0 {
            depth
        } else {
            let Some(v) = (unsafe {
                depth.newTextureViewWithPixelFormat_textureType_levels_slices(
                    depth.pixelFormat(),
                    MTLTextureType::Type2D,
                    objc2_foundation::NSRange::new(level, 1),
                    objc2_foundation::NSRange::new(layer, 1),
                )
            }) else {
                return;
            };
            v
        };
        self.end_encoder_keep_clears(st);
        st.issuer.sync(); // other command-buffer use: queued encoder ops first (metal/issuer.rs)
        let own = st.cur_cb.is_none();
        let Some(cb) = st.cur_cb.clone().or_else(|| self.queue.commandBuffer()) else { return };
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: attachment 0 always exists.
        unsafe {
            let att = pass.colorAttachments().objectAtIndexedSubscript(0);
            att.setTexture(Some(picture));
            att.setLoadAction(MTLLoadAction::Load);
            att.setStoreAction(MTLStoreAction::Store);
        }
        let Some(enc) = cb.renderCommandEncoderWithDescriptor(&pass) else { return };
        enc.setLabel(Some(&NSString::from_str("editor outline")));
        enc.setRenderPipelineState(&pipeline);
        let k = [size[0] as f32, size[1] as f32, picture.width() as f32, picture.height() as f32];
        // SAFETY: what the stage takes: the marks after the header, 16 bytes of constants, the depth target.
        unsafe {
            enc.setFragmentBuffer_offset_atIndex(Some(&marks), 0, 0);
            enc.setFragmentBytes_length_atIndex(std::ptr::NonNull::from(&k).cast(), 16, 1);
            enc.setFragmentBytes_length_atIndex(std::ptr::NonNull::from(&color).cast(), 16, 2);
            enc.setFragmentTexture_atIndex(Some(&depth), 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        enc.endEncoding();
        if let Some(blit) = cb.blitCommandEncoder() {
            blit.fillBuffer_range_value(&marks, objc2_foundation::NSRange::new(HEADER, 4 * ROW * size[1]), 0xff);
            blit.endEncoding();
        }
        if own {
            cb.commit();
        }
    }

    fn outline_pipeline(&self, format: MTLPixelFormat) -> Option<Retained<ProtocolObject<dyn MTLRenderPipelineState>>> {
        static PIPELINES: Mutex<Vec<(MTLPixelFormat, Retained<ProtocolObject<dyn MTLRenderPipelineState>>)>> = Mutex::new(Vec::new());
        let mut all = PIPELINES.lock().unwrap();
        if let Some(p) = all.iter().find(|p| p.0 == format) {
            return Some(p.1.clone());
        }
        let lib = self.device.newLibraryWithSource_options_error(&NSString::from_str(PAINT), None).ok()?;
        let desc = MTLRenderPipelineDescriptor::new();
        desc.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("nx_outline_v")).as_deref());
        desc.setFragmentFunction(lib.newFunctionWithName(&NSString::from_str("nx_outline_f")).as_deref());
        // SAFETY: attachment 0 always exists.
        unsafe { desc.colorAttachments().objectAtIndexedSubscript(0).setPixelFormat(format) };
        let p = self.device.newRenderPipelineStateWithDescriptor_error(&desc).ok()?;
        all.push((format, p.clone()));
        Some(p)
    }
}
