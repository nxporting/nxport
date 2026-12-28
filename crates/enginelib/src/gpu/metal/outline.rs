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
                             constant float4& color [[buffer(2)]], constant float& width [[buffer(3)]], depth2d<float> depth [[texture(0)]]) {
    float2 scale = k.xy / k.zw;
    int2 size = int2(k.xy);
    int2 c = int2(in.at.xy * scale);
    if (c.x >= size.x || c.y >= size.y || drawn(mask, c)) discard_fragment();
    // gpu::outline_width() pixels of the picture, in marks.
    int r = max(1, int(ceil(width * max(scale.x, scale.y))));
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
    /// The last draw into the world's depth memory: its depth target and viewport.
    last: Option<Drawn>,
    /// The world's view this frame, once the game has drawn it (Cmd::MainViewDepth): `last` as it was then.
    world: Option<Drawn>,
}

/// What a draw is made into: the depth target, its level and layer, and the viewport.
type Drawn = (Tex, usize, usize, Viewport);
type Viewport = (i32, i32, i32, i32);

impl Outline {
    pub(super) fn new(objects: Vec<u64>, blocks: Vec<u64>, color: [f32; 4]) -> Self {
        Outline { objects, blocks, color, ..Default::default() }
    }
}

/// The marks of the views the selected one is drawn in, each with a buffer of its own (which of them is the world's is
/// known only once they are drawn: other views, smaller ones, are drawn into the same depth memory every few frames).
#[derive(Default)]
pub(super) struct Masks {
    /// The buffers and the rows each has; the first `views.len()` are this frame's views'.
    buffers: Vec<(Retained<ProtocolObject<dyn MTLBuffer>>, usize)>,
    views: Vec<View>,
}

struct View {
    drawn: Drawn,
    /// How far the marks go.
    size: [usize; 2],
}

fn same(a: &Drawn, b: &Drawn) -> bool {
    a.3 == b.3 && a.1 == b.1 && a.2 == b.2 && translated::root_id(&a.0) == translated::root_id(&b.0)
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
        if st.outline.is_none() {
            return;
        }
        self.outline_drawn(st);
        let Some(o) = st.outline.as_ref() else { return };
        // The views of the world, drawn with a depth test; not shadows (no colours).
        if !o.objects.contains(&st.object) || st.colors.is_empty() || st.depth.is_none() || st.depth_stencil & 1 == 0 || st.rasterizer_discard {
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

    /// Keeps what the last draw into the world's depth memory was made into.
    fn outline_drawn(&self, st: &mut State) {
        let (Some((target, level, layer)), Some(viewport)) = (st.enc_depth.as_ref(), st.viewport) else { return };
        let known = st.outline.as_ref().and_then(|o| o.last.as_ref());
        if known.is_some_and(|l| std::ptr::eq(&*l.0, &**target) && (l.1, l.2, l.3) == (*level, *layer, viewport)) {
            return;
        }
        if st.main_depth == 0 || super::pick::depth_storage(st) != st.main_depth {
            return;
        }
        let drawn = (target.clone(), *level, *layer, viewport);
        if let Some(o) = st.outline.as_mut() {
            o.last = Some(drawn);
        }
    }

    /// Cmd::MainViewDepth: the world's view is what was last drawn into its depth memory.
    pub(super) fn outline_main_view_depth(&self, st: &mut State) {
        if let Some(o) = st.outline.as_mut().filter(|o| o.world.is_none()) {
            o.world = o.last.clone();
        }
    }

    /// The draw being made again, in the open encoder: where it marks.
    pub(super) fn outline_record(&self, st: &mut State) {
        let (Some(enc), Some((target, level, layer))) = (st.enc.clone(), st.enc_depth.clone()) else { return };
        let scale = st.cached_rts.as_ref().map_or(1, |c| c.scale) as usize;
        let viewport = st.viewport.unwrap_or_default();
        let (x, y, w, h) = viewport;
        // Not the world's: a buffer that takes no marks.
        let elsewhere = st.main_depth != 0 && super::pick::depth_storage(st) != st.main_depth;
        let size = if elsewhere { [0, 0] } else { [((x + w).max(0) as usize * scale).min(ROW), ((y + h).max(0) as usize * scale).min(ROWS)] };
        let drawn = (target, level, layer, viewport);
        let masks = st.outline_mask.get_or_insert_default();
        let i = masks.views.iter().position(|v| same(&v.drawn, &drawn)).unwrap_or_else(|| {
            masks.views.push(View { drawn, size });
            masks.views.len() - 1
        });
        if masks.buffers.get(i).is_none_or(|b| b.1 < size[1]) {
            let Some(buffer) = self.outline_marks(size[1]) else {
                masks.views.truncate(i);
                return;
            };
            masks.buffers.truncate(i);
            masks.buffers.push((buffer, size[1]));
        }
        enc.push(issuer::Op::FBuf(masks.buffers[i].0.clone(), 0, MASK_BUFFER));
    }

    fn outline_marks(&self, rows: usize) -> Option<Retained<ProtocolObject<dyn MTLBuffer>>> {
        let marks = self.device.newBufferWithLength_options(HEADER + 4 * ROW * rows, MTLResourceOptions::StorageModeShared)?;
        // SAFETY: a new buffer of that length, not yet used by the GPU.
        unsafe {
            std::ptr::write_bytes(marks.contents().as_ptr() as *mut u8, 0xff, HEADER + 4 * ROW * rows);
            (marks.contents().as_ptr() as *mut u32).write(rows as u32);
        }
        Some(marks)
    }

    /// At the present: paints the outline of the world's view into the picture shown, and clears the marks for the next
    /// frame.
    pub(super) fn outline_paint(&self, st: &mut State, picture: &Tex) {
        let views = st.outline_mask.as_mut().map(|m| std::mem::take(&mut m.views)).unwrap_or_default();
        let (world, color) = match st.outline.as_mut() {
            Some(o) => {
                crate::gpu::set_picture_width(picture.width() as u32);
                o.last = None;
                (o.world.take(), o.color)
            }
            None => (None, [0.0; 4]),
        };
        if views.is_empty() {
            return;
        }
        // Where the game does not say which view the world's is once it is drawn: the one in the rectangle it gives, else the
        // largest.
        let shown = match world {
            Some(w) => views.iter().position(|v| same(&v.drawn, &w)),
            None => (0..views.len()).max_by_key(|&i| (Some(views[i].drawn.3) == st.main_viewport, views[i].size[0] * views[i].size[1])),
        };
        self.end_encoder_keep_clears(st);
        st.issuer.sync(); // other command-buffer use: queued encoder ops first (metal/issuer.rs)
        let own = st.cur_cb.is_none();
        let Some(cb) = st.cur_cb.clone().or_else(|| self.queue.commandBuffer()) else { return };
        let Some(masks) = st.outline_mask.as_ref() else { return };
        if let Some(i) = shown.filter(|&i| st.outline.is_some() && views[i].size[1] != 0) {
            self.outline_paint_view(&cb, &views[i], &masks.buffers[i].0, color, picture);
        }
        if let Some(blit) = cb.blitCommandEncoder() {
            for (_, (marks, rows)) in views.iter().zip(&masks.buffers).filter(|(v, _)| v.size[1] != 0) {
                blit.fillBuffer_range_value(marks, objc2_foundation::NSRange::new(HEADER, 4 * ROW * rows), 0xff);
            }
            blit.endEncoding();
        }
        if own {
            cb.commit();
        }
    }

    fn outline_paint_view(&self, cb: &ProtocolObject<dyn MTLCommandBuffer>, view: &View, marks: &ProtocolObject<dyn MTLBuffer>, color: [f32; 4], picture: &Tex) {
        let ((depth, level, layer, _), size) = (view.drawn.clone(), view.size);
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
            enc.setFragmentBuffer_offset_atIndex(Some(marks), 0, 0);
            enc.setFragmentBytes_length_atIndex(std::ptr::NonNull::from(&k).cast(), 16, 1);
            enc.setFragmentBytes_length_atIndex(std::ptr::NonNull::from(&color).cast(), 16, 2);
            let width = crate::gpu::outline_width();
            enc.setFragmentBytes_length_atIndex(std::ptr::NonNull::from(&width).cast(), 4, 3);
            enc.setFragmentTexture_atIndex(Some(&depth), 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        enc.endEncoding();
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
