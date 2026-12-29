// Decoded NVN command-buffer commands.
//
// NVN command-buffer methods are recorded when the game calls them but executed only when a
// command handle is submitted, possibly much later and from another thread. Pointer arguments
// (render target lists, clear colours, state objects, inline uniform data, ...) are only valid
// during the call, and float arguments arrive in vector
// registers, so each command the executor understands is decoded here at record time into an
// owned `Cmd`. Everything else is still recorded uninterpreted by the generic recorder.
//
// GPU addresses (NVNbufferAddress) are host pointers in this implementation (see
// nvnMemoryPoolGetBufferAddress), so buffers are addressed by plain usize.

use std::os::raw::c_int;

use crate::nvn::api::record_typed;

/// A render target reference: NVNtexture address plus the view's level/layer (0 if no view).
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RtRef {
    pub texture: usize,
    /// The object's snapshot generation when the command was recorded, low 32 bits (nvn::api::resolve_texture_ref).
    pub gen: u32,
    pub level: u16,
    pub layer: u16,
    /// The view's format (0 = the texture's own) and target (NVNtextureTarget; 0 = the texture's).
    pub view_format: u16,
    pub view_target: u8,
}

/// A texture subresource reference for copies: NVNtexture address plus the view's first level / layer.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TexRef {
    pub texture: usize,
    /// The object's snapshot generation when the command was recorded, low 32 bits (nvn::api::resolve_texture_ref).
    pub gen: u32,
    pub level: u16,
    pub layer: u16,
}

/// NVNcopyRegion: offsets and sizes in texels (layers for array targets via z / depth).
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub w: i32,
    pub h: i32,
    pub d: i32,
}

/// Bound vertex attribute states, inline (Cmd stays 72 bytes): no separate heap allocation (a cache miss) per bind.
#[derive(Clone, Copy, Default, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AttribState {
    pub n: u8,
    pub v: [u32; 16],
}

impl AttribState {
    pub const MAX: usize = 16;
    pub fn as_slice(&self) -> &[u32] {
        &self.v[..self.n as usize]
    }
    pub fn get(&self, i: usize) -> Option<&u32> {
        self.as_slice().get(i)
    }
    /// Attribute `i`'s bits where it is enabled: it was given, and its stream is one of the `streams` given.
    pub fn enabled(&self, i: usize, streams: usize) -> Option<u32> {
        self.get(i).copied().filter(|&b| crate::nvn::state::vertex_attrib_decode(b).0 < streams)
    }
}

impl std::fmt::Debug for AttribState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:08x?}", self.as_slice())
    }
}

/// A multi-draw: min(the int at `count_addr`, `max`) records `stride` bytes apart at `addr`; `index`: the index type and
/// the address of the index buffer of an indexed one.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MultiDraw {
    pub mode: i32,
    pub index: Option<(i32, u64)>,
    pub addr: u64,
    pub count_addr: u64,
    pub max: i32,
    pub stride: i64,
    pub caller: u32,
}

/// (Saved frame captures number these by their order: new ones go at the end.)
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Cmd {
    /// The object drawn from here on (the engine's own; 0: none).
    Object(u64),
    /// The world view's depth is drawn: the game's pass that reads it for the main view begins (the engine's own).
    MainViewDepth,
    SetRenderTargets {
        colors: Vec<RtRef>,
        depth: Option<Box<RtRef>>,
    },
    /// Clear of colour target `index`. `rgba` holds the four clear-colour words as the hardware registers do: float
    /// values from nvnCommandBufferClearColor, the integers' bits (f32::from_bits) from ClearColori / ClearColorui; the
    /// target's format decides how they are read (integer targets read the bits).
    ClearColor {
        index: i32,
        rgba: [f32; 4],
        mask: i32,
    },
    ClearDepthStencil {
        depth: f32,
        depth_mask: bool,
        stencil: i32,
        stencil_mask: i32,
    },
    SetViewport {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    SetScissor {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    SetDepthRange {
        near: f32,
        far: f32,
    },
    /// nvnCommandBufferSetStencilRef / SetStencilValueMask / SetStencilMask: kind 0 ref, 1 read mask, 2 write mask.
    SetStencilValue {
        kind: u8,
        faces: i32,
        value: i32,
    },
    /// nvnCommandBufferSetDepthBounds: discard fragments whose stored depth is outside [min, max].
    SetDepthBounds {
        enable: bool,
        min: f32,
        max: f32,
    },
    /// Clamp depth instead of clipping at the near/far planes (shadow passes keep casters in front of the near plane).
    SetDepthClamp(bool),
    /// Draws make no fragments: only their vertex work runs (nvnCommandBufferSetRasterizerDiscard).
    SetRasterizerDiscard(bool),
    /// nvnCommandBufferSetPrimitiveRestart(enable, index).
    SetPrimitiveRestart {
        enable: bool,
        index: u32,
    },
    /// nvnCommandBufferSetPolygonOffsetClamp (applied where the polygon state enables offset).
    SetPolygonOffset {
        factor: f32,
        units: f32,
        clamp: f32,
    },
    SetBlendColor([f32; 4]),
    BindProgram {
        program: usize,
        stages: i32,
    },
    BindVertexBuffer {
        index: i32,
        addr: u64,
        size: usize,
    },
    BindVertexAttribState(Box<AttribState>),
    BindVertexStreamState(Vec<u64>),
    BindBlendState(u64),
    BindColorState(u32),
    BindChannelMaskState(u32),
    BindDepthStencilState(u64),
    BindPolygonState(u32),
    /// NVNmultisampleState bits (nvn/state.rs: enable[0] alpha-to-coverage[1] a2c dither[2] samples[3..8) ...).
    BindMultisampleState(u64),
    /// nvnCommandBufferBarrier: NVNbarrierBits (ORDER_* 0x1/0x2/0x4/0x8, INVALIDATE_TEXTURE 0x10, ...).
    Barrier(u32),
    BindTexture {
        stage: i32,
        index: i32,
        handle: u64,
    },
    /// nvnCommandBufferBindImage(s): storage image for (stage, image unit).
    BindImage {
        stage: i32,
        index: i32,
        handle: u64,
    },
    /// nvnCommandBufferBindTexturesDeferred: the handle array (guest address) is read when the list executes.
    BindTexturesDeferred {
        stage: i32,
        first: i32,
        count: i32,
        handles: u64,
    },
    /// nvnCommandBufferSetRenderEnable.
    SetRenderEnable(bool),
    /// nvnCommandBufferSetRenderEnableConditional: render iff the u64s at `counters` and `counters + 16` are equal
    /// (mode 0) or differ (mode 1), evaluated when the list executes.
    SetRenderEnableConditional {
        mode: i32,
        counters: u64,
    },
    /// nvnCommandBufferSetPointSize: rasterized point size when the vertex shader does not write one.
    SetPointSize(f32),
    /// nvnCommandBufferDispatchCompute with the bound compute program.
    DispatchCompute {
        x: i32,
        y: i32,
        z: i32,
    },
    BindUniformBuffer {
        stage: i32,
        index: i32,
        addr: u64,
        size: usize,
    },
    /// nvnCommandBufferBindStorageBuffer(s): shader storage buffer `index` of `stage`.
    BindStorageBuffer {
        stage: i32,
        index: i32,
        addr: u64,
        size: usize,
    },
    UpdateUniformBuffer {
        addr: u64,
        offset: isize,
        data: Vec<u8>,
    },
    DrawArrays {
        mode: i32,
        first: i32,
        count: i32,
        caller: u32,
    },
    DrawElements {
        mode: i32,
        index_type: i32,
        count: i32,
        index_addr: u64,
        base_vertex: i32,
        caller: u32,
    },
    CallCommands(smallvec::SmallVec<[u64; 2]>),
    DrawArraysInstanced {
        mode: i32,
        first: i32,
        count: i32,
        base_instance: i32,
        instances: i32,
        caller: u32,
    },
    DrawElementsInstanced {
        mode: i32,
        index_type: i32,
        count: i32,
        index_addr: u64,
        base_vertex: i32,
        base_instance: i32,
        instances: i32,
        caller: u32,
    },
    /// nvnCommandBufferReportCounter: writes an NVNcounterData {counter, timestamp} to `addr`.
    ReportCounter {
        counter: i32,
        addr: u64,
    },
    /// nvnCommandBufferReportValue: same, with an application-provided counter value.
    ReportValue {
        value: u32,
        addr: u64,
    },
    /// nvnCommandBufferResetCounter: zero a counter (only SAMPLES_PASSED is tracked, see metal::Occlusion).
    ResetCounter {
        counter: i32,
    },
    /// Row / image strides are the command buffer's copy strides at record time (0 = densely packed); likewise for
    /// CopyTextureToBuffer.
    CopyBufferToTexture {
        src: u64,
        dst: Box<TexRef>,
        region: Box<Region>,
        row_stride: isize,
        image_stride: isize,
    },
    CopyTextureToBuffer {
        src: Box<TexRef>,
        region: Box<Region>,
        dst: u64,
        row_stride: isize,
        image_stride: isize,
    },
    CopyTextureToTexture(Box<CopyTextureToTextureParams>),
    Downsample(Box<DownsampleParams>),
    CopyBufferToBuffer {
        src: u64,
        dst: u64,
        size: usize,
    },
    ClearBuffer {
        dst: u64,
        size: usize,
        value: u32,
    },
    /// `color` holds the raw 32-bit words of the float / int / uint clear value.
    ClearTexture(Box<ClearTextureParams>),
    /// What TotK's renderer port (--native-model-draws) records on a command buffer between the game's own commands:
    /// render units, bindings, draws and render states, in order, built from the game's objects.
    ModelDraw(Box<ModelDraw>),
    /// A whole render state from TotK's graphics context in one command (the port, --native-model-draws), in place of
    /// the state object binds sead::GraphicsContext::apply records.
    RenderState(Box<RenderState>),
    /// A TotK model's vertex input (the port, --native-model-draws): attribute and stream states and vertex buffers.
    VertexInput(Box<VertexInput>),
    /// nvnCommandBufferSetTexturePool: handles resolve in this pool (nvn::api::texture_pool_number) from here on.
    SetTexturePool(u32),
    /// nvnCommandBufferSetSamplerPool: likewise.
    SetSamplerPool(u32),
    /// nvnCommandBufferBind{UniformBuffers, StorageBuffers, Images, SeparateTextures, SeparateSamplers}Deferred: the array
    /// (guest address) is read when the command executes (`deferred_binds`).
    BindDeferred { kind: DeferredBind, stage: i32, first: i32, count: i32, array: u64 },
    /// nvnCommandBufferSignalEvent: the event's u32 at `addr` takes `value` (mode WRITE 0) or adds it (ADD 1).
    SignalEvent { addr: u64, mode: i32, value: u32 },
    /// nvnCommandBufferWaitEvent: the queue waits until the u32 at `addr` passes the test against `value` (EQUAL 0,
    /// GEQUAL_WRAP 1; nvn::api::event_wait).
    WaitEvent { addr: u64, mode: i32, value: u32 },
    /// nvnCommandBufferDrawTexture: `handle`'s texture, source rectangle `src` (x0, y0, x1, y1 in texels; mirrored when
    /// x0 > x1 or y0 > y1) drawn over `dst` (window pixels) into color target 0.
    DrawTexture { handle: u64, dst: [f32; 4], src: [f32; 4] },
    /// nvnCommandBufferSetProvokingVertexMode: whether flat inputs come from a primitive's last vertex (NVN's default,
    /// LAST = 1) or its first (FIRST = 0).
    SetProvokingVertexLast(bool),
    /// nvnCommandBufferSetLineWidth: width in pixels of line primitives (NVN's default is 1).
    SetLineWidth(f32),
    /// nvnCommandBufferSetAlphaRef: the reference of the colour state's alpha test.
    SetAlphaRef(f32),
    /// nvnCommandBufferSetSampleMask: the samples primitives may cover.
    SetSampleMask(u32),
    /// nvnCommandBufferDispatchComputeIndirect: the group counts are three ints at `addr` (GPU memory, read when the
    /// dispatch runs).
    DispatchComputeIndirect {
        addr: u64,
    },
    /// nvnCommandBufferDrawArraysIndirect: {count, instances, first, base instance} at `addr`.
    DrawArraysIndirect {
        mode: i32,
        addr: u64,
        caller: u32,
    },
    /// nvnCommandBufferDrawElementsIndirect: {count, instances, first index, base vertex, base instance} at `addr`.
    DrawElementsIndirect {
        mode: i32,
        index_type: i32,
        index_addr: u64,
        addr: u64,
        caller: u32,
    },
    /// nvnCommandBufferMultiDraw{Arrays,Elements}IndirectCount.
    MultiDrawIndirectCount(Box<MultiDraw>),
    /// Viewports, scissors and depth ranges `first`.. (viewports.rs), where SetViewport / SetScissor / SetDepthRange do
    /// not say it: more than viewport 0, or one not in whole pixels.
    SetViewports {
        first: u8,
        rects: Vec<[f32; 4]>,
    },
    SetScissors {
        first: u8,
        rects: Vec<[i32; 4]>,
    },
    SetDepthRanges {
        first: u8,
        ranges: Vec<[f32; 2]>,
    },
    /// The commands after this one belong to `queue` (the submit's nvnQueue address); `new` when the queue was initialized
    /// since it last submitted, so it starts from the state a queue begins with.
    Queue { queue: u64, new: bool },
}

/// What a Cmd::BindDeferred binds (BindTexturesDeferred has a command of its own).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DeferredBind {
    UniformBuffers,
    StorageBuffers,
    Images,
    SeparateTextures,
    SeparateSamplers,
}

impl DeferredBind {
    /// Bytes per array element: an NVNbufferRange (address, size) or a 64-bit handle.
    pub fn element_size(self) -> u64 {
        match self {
            DeferredBind::UniformBuffers | DeferredBind::StorageBuffers => 16,
            _ => 8,
        }
    }
}

/// The binds of a Cmd::BindDeferred as the immediate commands record them, from its array as memory holds it now.
pub unsafe fn deferred_binds(kind: DeferredBind, stage: i32, first: i32, count: i32, array: u64) -> Vec<Cmd> {
    let a = crate::nvn::api::translate_virtual(array as usize);
    let word = |i: usize| if a > 0x10000 { std::ptr::read_unaligned((a as *const u64).add(i)) } else { 0 };
    (0..count.clamp(0, 32))
        .map(|i| {
            let n = i as usize;
            match kind {
                DeferredBind::UniformBuffers => {
                    Cmd::BindUniformBuffer { stage, index: first + i, addr: word(2 * n), size: word(2 * n + 1) as usize }
                }
                DeferredBind::StorageBuffers => {
                    Cmd::BindStorageBuffer { stage, index: first + i, addr: word(2 * n), size: word(2 * n + 1) as usize }
                }
                DeferredBind::Images => Cmd::BindImage { stage, index: first + i, handle: word(n) },
                DeferredBind::SeparateTextures => {
                    Cmd::BindTexture { stage, index: SEPARATE_TEXTURE_INDEX + first + i, handle: word(n) }
                }
                DeferredBind::SeparateSamplers => {
                    Cmd::BindTexture { stage, index: SEPARATE_SAMPLER_INDEX + first + i, handle: word(n) }
                }
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VertexInput {
    pub attribs: AttribState,
    pub streams: Vec<u64>,
    /// (index, address, size)
    pub buffers: smallvec::SmallVec<[(i32, u64, usize); 4]>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RenderState {
    /// Blend states of the targets that blend (target index in bits 0..4).
    pub blend: smallvec::SmallVec<[u64; 4]>,
    pub color: u32,
    pub channel_mask: u32,
    pub blend_color: [f32; 4],
    pub depth_stencil: u64,
    /// Stencil value mask and reference for both faces (write mask 0xff), when the stencil test is on.
    pub stencil: Option<(u8, u8)>,
    pub polygon: u32,
    pub polygon_offset: (f32, f32, f32),
    pub depth_clamp: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ModelDraw {
    pub items: smallvec::SmallVec<[ModelItem; 4]>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum ModelItem {
    /// A render unit's material list. `material`: its description from the game's objects, in place of running the
    /// list (the model's vertex input and the material's bindings). Captures keep only the list.
    Unit {
        list: u64,
        #[serde(skip)]
        material: Option<std::sync::Arc<Vec<Cmd>>>,
    },
    Bind { stage: i32, index: i32, kind: ModelBindKind },
    Draw(ModelRange),
    RenderState(Box<RenderState>),
    Program { program: usize, stages: i32 },
    /// Fixed-function state words as nn::gfx's state objects bind them.
    Fixed(FixedState),
    /// Bytes written into a uniform buffer in stream order.
    UpdateUniform { addr: u64, offset: isize, data: Vec<u8> },
    RenderEnable(bool),
    PointSize(f32),
    PrimitiveRestart { enable: bool, index: u32 },
    Barrier(u32),
    RenderEnableConditional { mode: i32, counters: u64 },
    ResetCounter(i32),
    ReportCounter { counter: i32, addr: u64 },
    Clear { index: i32, rgba: [f32; 4], mask: i32 },
    ClearDepth { depth: f32, depth_mask: bool, stencil: i32, stencil_mask: i32 },
    /// Render targets (agl::RenderBuffer::bind).
    Targets { colors: Vec<RtRef>, depth: Option<RtRef> },
    /// sead::Viewport::apply: the same rectangle as scissor and viewport, then the depth range.
    Viewport { x: i32, y: i32, w: i32, h: i32, near: f32, far: f32 },
    VertexAttribs(AttribState),
    VertexStreams(Vec<u64>),
    DrawArrays { mode: i32, first: i32, count: i32, base_instance: i32, instances: i32 },
    /// Texture handles read from guest memory when the commands run (the game fills the table later).
    TexturesDeferred { stage: i32, first: i32, count: i32, handles: u64 },
    /// A compute dispatch with the bound compute program.
    Dispatch { x: i32, y: i32, z: i32 },
    LineWidth(f32),
}

impl Cmd {
    /// Adds the snapshot generations of the texture objects this names.
    pub(crate) fn texture_gens(&self, out: &mut Vec<u32>) {
        let mut add = |gen: u32| {
            if gen != 0 {
                out.push(gen);
            }
        };
        match self {
            Cmd::SetRenderTargets { colors, depth } => colors.iter().chain(depth.as_deref()).for_each(|r| add(r.gen)),
            Cmd::CopyBufferToTexture { dst: t, .. } | Cmd::CopyTextureToBuffer { src: t, .. } => add(t.gen),
            Cmd::CopyTextureToTexture(p) => [p.src.gen, p.dst.gen].into_iter().for_each(add),
            Cmd::Downsample(p) => [p.src.gen, p.dst.gen].into_iter().for_each(add),
            Cmd::ClearTexture(p) => add(p.dst.gen),
            Cmd::ModelDraw(m) => m.items.iter().for_each(|i| {
                if let ModelItem::Targets { colors, depth } = i {
                    colors.iter().chain(depth.as_ref()).for_each(|r| add(r.gen));
                }
            }),
            _ => {}
        }
    }
}

impl ModelItem {
    /// A binding or draw as the command it stands for (None for units and render states).
    pub fn cmd(&self) -> Option<Cmd> {
        Some(match *self {
            ModelItem::Bind { stage, index, kind } => match kind {
                ModelBindKind::Uniform { addr, size } => Cmd::BindUniformBuffer { stage, index, addr, size },
                ModelBindKind::Storage { addr, size } => Cmd::BindStorageBuffer { stage, index, addr, size },
                ModelBindKind::Texture(handle) => Cmd::BindTexture { stage, index, handle },
                ModelBindKind::Vertex { addr, size } => Cmd::BindVertexBuffer { index, addr, size },
            },
            ModelItem::VertexAttribs(a) => Cmd::BindVertexAttribState(Box::new(a)),
            ModelItem::VertexStreams(ref v) => Cmd::BindVertexStreamState(v.clone()),
            ModelItem::Program { program, stages } => Cmd::BindProgram { program, stages },
            ModelItem::Fixed(f) => f.cmd(),
            ModelItem::UpdateUniform { addr, offset, ref data } => Cmd::UpdateUniformBuffer { addr, offset, data: data.clone() },
            ModelItem::RenderEnable(e) => Cmd::SetRenderEnable(e),
            ModelItem::PointSize(s) => Cmd::SetPointSize(s),
            ModelItem::LineWidth(w) => Cmd::SetLineWidth(w),
            ModelItem::PrimitiveRestart { enable, index } => Cmd::SetPrimitiveRestart { enable, index },
            ModelItem::Barrier(bits) => Cmd::Barrier(bits),
            ModelItem::RenderEnableConditional { mode, counters } => Cmd::SetRenderEnableConditional { mode, counters },
            ModelItem::ResetCounter(counter) => Cmd::ResetCounter { counter },
            ModelItem::ReportCounter { counter, addr } => Cmd::ReportCounter { counter, addr },
            ModelItem::Clear { index, rgba, mask } => Cmd::ClearColor { index, rgba, mask },
            ModelItem::ClearDepth { depth, depth_mask, stencil, stencil_mask } => {
                Cmd::ClearDepthStencil { depth, depth_mask, stencil, stencil_mask }
            }
            ModelItem::Draw(r) => Cmd::DrawElementsInstanced {
                mode: r.mode,
                index_type: r.index_type,
                count: r.count,
                index_addr: r.index_addr,
                base_vertex: r.base_vertex,
                base_instance: r.base_instance,
                instances: r.instances,
                caller: 0,
            },
            ModelItem::DrawArrays { mode, first, count, base_instance, instances } => {
                Cmd::DrawArraysInstanced { mode, first, count, base_instance, instances, caller: 0 }
            }
            ModelItem::Dispatch { x, y, z } => Cmd::DispatchCompute { x, y, z },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum FixedState {
    Blend(u64),
    Color(u32),
    ChannelMask(u32),
    BlendColor([f32; 4]),
    DepthStencil(u64),
    /// kind 0 reference, 1 value mask, 2 write mask
    Stencil { kind: u8, faces: i32, value: i32 },
    DepthBounds { enable: bool, min: f32, max: f32 },
    Polygon(u32),
    PolygonOffset { factor: f32, units: f32, clamp: f32 },
    Multisample(u64),
    DepthClamp(bool),
    Scissor { x: i32, y: i32, w: i32, h: i32 },
    Viewport { x: i32, y: i32, w: i32, h: i32 },
    DepthRange { near: f32, far: f32 },
}

impl FixedState {
    pub fn cmd(self) -> Cmd {
        match self {
            FixedState::Blend(v) => Cmd::BindBlendState(v),
            FixedState::Color(v) => Cmd::BindColorState(v),
            FixedState::ChannelMask(v) => Cmd::BindChannelMaskState(v),
            FixedState::BlendColor(c) => Cmd::SetBlendColor(c),
            FixedState::DepthStencil(v) => Cmd::BindDepthStencilState(v),
            FixedState::Stencil { kind, faces, value } => Cmd::SetStencilValue { kind, faces, value },
            FixedState::DepthBounds { enable, min, max } => Cmd::SetDepthBounds { enable, min, max },
            FixedState::Polygon(v) => Cmd::BindPolygonState(v),
            FixedState::PolygonOffset { factor, units, clamp } => Cmd::SetPolygonOffset { factor, units, clamp },
            FixedState::Multisample(v) => Cmd::BindMultisampleState(v),
            FixedState::DepthClamp(v) => Cmd::SetDepthClamp(v),
            FixedState::Scissor { x, y, w, h } => Cmd::SetScissor { x, y, w, h },
            FixedState::Viewport { x, y, w, h } => Cmd::SetViewport { x, y, w, h },
            FixedState::DepthRange { near, far } => Cmd::SetDepthRange { near, far },
        }
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum ModelBindKind {
    Uniform { addr: u64, size: usize },
    Storage { addr: u64, size: usize },
    Texture(u64),
    /// A vertex buffer (`index` is the stream).
    Vertex { addr: u64, size: usize },
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ModelRange {
    pub mode: i32,
    pub index_type: i32,
    pub count: i32,
    pub index_addr: u64,
    pub base_vertex: i32,
    pub base_instance: i32,
    pub instances: i32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CopyTextureToTextureParams {
    pub src: TexRef,
    pub src_region: Region,
    pub dst: TexRef,
    pub dst_region: Region,
    /// NVNcopyFlags: LINEAR_FILTER 1 (when scaling), MIRROR_X / Y / Z 4 / 8 / 0x10.
    #[serde(default)]
    pub flags: i32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DownsampleParams {
    pub src: TexRef,
    pub dst: TexRef,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ClearTextureParams {
    pub dst: TexRef,
    pub region: Region,
    pub color: [u32; 4],
    pub mask: i32,
}

/// The view struct (our 0x10-byte NvnTextureView): min_level u16, num_levels u16, min_layer u16, ...
unsafe fn view_level_layer(view: *const u8) -> (u16, u16) {
    if view.is_null() {
        (0, 0)
    } else {
        (*(view as *const u16), *(view.add(4) as *const u16))
    }
}

/// NVNtextureView format (offset 8) and target (offset 10); 0 when there is no view.
unsafe fn view_format_target(view: *const u8) -> (u16, u8) {
    if view.is_null() {
        (0, 0)
    } else {
        (*(view.add(8) as *const u16), (*(view as *const crate::nvn::api::NvnTextureView)).target().unwrap_or(0))
    }
}

/// `n` words of guest memory at `p` (none if null), read as the engine reads guest memory: through the guards' second
/// mappings where a page is held (a game's render target list can share a page with a target being written back).
unsafe fn guest_words(p: *const usize, n: usize) -> Vec<usize> {
    let mut v = vec![0usize; if p.is_null() { 0 } else { n }];
    let bytes = std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, v.len() * 8);
    crate::gpu::report_guard::engine_copy(bytes, p as *const u8);
    v
}

unsafe fn rt_list(tex: *const usize, views: *const usize, n: usize) -> Vec<RtRef> {
    let (texs, views) = (guest_words(tex, n), guest_words(views, n));
    (0..n)
        .map(|i| {
            let t = texs.get(i).copied().unwrap_or(0);
            crate::nvn::api::capture_texture(t);
            // The view's level, layer, format and target (its first 11 bytes), read as above.
            let mut view = [0u8; 12];
            let v = views.get(i).copied().unwrap_or(0);
            if v != 0 {
                crate::gpu::report_guard::engine_copy(&mut view, v as *const u8);
            }
            let vp = if v == 0 { std::ptr::null() } else { view.as_ptr() };
            let (level, layer) = view_level_layer(vp);
            let (view_format, view_target) = view_format_target(vp);
            RtRef {
                texture: t,
                gen: crate::nvn::api::texture_ref_gen(t),
                level,
                layer,
                view_format,
                view_target,
            }
        })
        .collect()
}

macro_rules! rec {
    ($name:literal, $cmd:expr, $val:expr) => {{
        note_cmd_caller($name);
        record_typed($name, $cmd as usize, $val)
    }};
}

/// The guest return addresses into main (main+ offsets, innermost first) of the NVN call being recorded, up to `out.len()`.
unsafe fn guest_callers(out: &mut [u32]) -> usize {
    crate::guest::frames::main_callers(crate::guest_reg!(x29), out)
}

/// --log-draw-callers=N also counts every command the game records through the NVN entry points by its first two guest
/// return addresses, frames N..N+60 (the game code still recording through NVN, per call site).
unsafe fn note_cmd_caller(name: &'static str) {
    static NEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *NEW.get_or_init(|| crate::settings::get().log.log_new_nvn_callers) {
        note_new_cmd_caller(name);
    }
    static FROM: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let Some(from) = *FROM.get_or_init(|| crate::settings::get().log.log_draw_callers) else {
        return;
    };
    static MAP: std::sync::Mutex<Option<std::collections::HashMap<(&'static str, usize, usize), u64>>> = std::sync::Mutex::new(None);
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let frame = crate::gpu::backend().presented_frames();
    if frame < from {
        return;
    }
    if frame >= from + 60 {
        if !DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let g = MAP.lock().unwrap();
            let mut rows: Vec<_> = g.as_ref().map(|m| m.iter().map(|(k, v)| (*k, *v)).collect()).unwrap_or_default();
            rows.sort_by(|a, b| b.1.cmp(&a.1));
            for ((n, a, b), c) in rows.iter().take(300) {
                println!("[cmd-callers] {:7.1} per frame  main+ {:#x} <- {:#x}  {}", *c as f64 / 60.0, a, b, n);
            }
        }
        return;
    }
    let mut key = [0u32; 2];
    guest_callers(&mut key);
    *MAP.lock().unwrap().get_or_insert_with(Default::default).entry((name, key[0] as usize, key[1] as usize)).or_default() += 1;
}

/// --log-new-nvn-callers: each (command, guest call chain) the first time the game records it through the NVN entry
/// points, with the presented frame, over the whole session.
unsafe fn note_new_cmd_caller(name: &'static str) {
    let mut key = [0u32; 8];
    let n = guest_callers(&mut key);
    static SEEN: std::sync::Mutex<Option<std::collections::HashSet<(&'static str, [u32; 8])>>> = std::sync::Mutex::new(None);
    if SEEN.lock().unwrap().get_or_insert_with(Default::default).insert((name, key)) {
        let chain: Vec<String> = key[..n].iter().map(|a| format!("{a:#x}")).collect();
        println!("[nvn-callers] frame {}: {name}  main+ {}", crate::gpu::backend().presented_frames(), chain.join(" <- "));
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetRenderTargets(
    cmd: usize,
    num: c_int,
    colors: *const usize,
    color_views: *const usize,
    depth: usize,
    depth_view: *const u8,
) {
    crate::nvn::coverage::enter();
    let lr = crate::guest_reg!(x30);
    // --log-rt-callers: each distinct (caller, target count, which targets are null, depth null) once, with the
    // caller as a main-module offset (UltraCam diagnosis: it replaces the game's render targets).
    // --log-rt-caller-size=WxH: the guest call chain of the first 12 binds whose color target 0 has that size.
    if let (Some(size), false) = (
        crate::settings::get().log.log_rt_caller_size,
        colors.is_null() || num < 1,
    ) {
        let t0 = *colors;
        if t0 > 0x10000 {
            let t = &*(t0 as *const crate::nvn::api::NvnTexture);
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if size.is(t.width, t.height)
                && N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12
            {
                let base = crate::guest::loader::main_base();
                let mut fp = crate::guest_reg!(x29);
                let mut chain = vec![format!("{:#x}", lr.wrapping_sub(base))];
                for _ in 0..16 {
                    if fp < 0x1000 || fp & 7 != 0 {
                        break;
                    }
                    let next = *(fp as *const usize);
                    chain.push(format!(
                        "{:#x}",
                        (*((fp + 8) as *const usize)).wrapping_sub(base)
                    ));
                    if next <= fp {
                        break;
                    }
                    fp = next;
                }
                let name = std::thread::current().name().unwrap_or("?").to_string();
                println!(
                    "[rt-caller-size] thread {} texture {:#x} storage {:#x} chain (base+): {}",
                    name,
                    t0,
                    t.storage,
                    chain.join(" <- ")
                );
            }
        }
    }
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LOG.get_or_init(|| crate::settings::get().log.log_rt_callers) {
        static SEEN: std::sync::Mutex<Option<std::collections::HashSet<(usize, i32, u64, bool)>>> =
            std::sync::Mutex::new(None);
        let n = num.clamp(0, 8) as usize;
        let list: Vec<usize> = if colors.is_null() {
            Vec::new()
        } else {
            (0..n).map(|i| *colors.add(i)).collect()
        };
        let nulls = list
            .iter()
            .enumerate()
            .fold(0u64, |m, (i, &c)| if c == 0 { m | 1 << i } else { m });
        let key = (lr, num, nulls, depth == 0);
        let mut g = SEEN.lock().unwrap();
        if g.get_or_insert_with(Default::default).insert(key) {
            let base = crate::guest::loader::main_base();
            println!(
                "[rt-caller] lr {:#x} (base+{:#x}) num {} colors@{:#x} {:x?} depth {:#x}",
                lr,
                lr.wrapping_sub(base),
                num,
                colors as usize,
                list,
                depth
            );
            // Guest call chain from the frame-pointer records (ours first, then the guest's).
            let mut fp = crate::guest_reg!(x29);
            let mut chain = Vec::new();
            for _ in 0..14 {
                if fp < 0x1000 || fp & 7 != 0 {
                    break;
                }
                let next = *(fp as *const usize);
                let ret = *((fp + 8) as *const usize);
                chain.push(format!("{:#x}", ret.wrapping_sub(base)));
                if next <= fp {
                    break;
                }
                fp = next;
            }
            println!("[rt-caller]   chain (base+): {}", chain.join(" <- "));
        }
    }
    let (colors, depth) = render_targets(num, colors, color_views, depth, depth_view);
    rec!("nvnCommandBufferSetRenderTargets", cmd, Cmd::SetRenderTargets { colors, depth: depth.map(Box::new) });
}

/// The references SetRenderTargets records: `num` colour textures with their views, the depth texture and view.
pub(crate) unsafe fn render_targets(
    num: c_int,
    colors: *const usize,
    color_views: *const usize,
    depth: usize,
    depth_view: *const u8,
) -> (Vec<RtRef>, Option<RtRef>) {
    let (dl, dy) = view_level_layer(depth_view);
    crate::nvn::api::capture_texture(depth);
    let depth = if depth != 0 {
        let (view_format, view_target) = view_format_target(depth_view);
        Some(RtRef {
            texture: depth,
            gen: crate::nvn::api::texture_ref_gen(depth),
            level: dl,
            layer: dy,
            view_format,
            view_target,
        })
    } else {
        None
    };
    (rt_list(colors, color_views, num.max(0) as usize), depth)
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferClearColor(
    cmd: usize,
    index: c_int,
    color: *const f32,
    mask: c_int,
) {
    crate::nvn::coverage::enter();
    let rgba = if color.is_null() {
        [0.0; 4]
    } else {
        [*color, *color.add(1), *color.add(2), *color.add(3)]
    };
    rec!(
        "nvnCommandBufferClearColor",
        cmd,
        Cmd::ClearColor { index, rgba, mask }
    );
}
/// nvnCommandBufferClearColori / ClearColorui: the integer words, carried bit for bit (Cmd::ClearColor).
unsafe fn clear_color_words(name: &'static str, cmd: usize, index: c_int, color: *const u32, mask: c_int) {
    let words = if color.is_null() { [0; 4] } else { [*color, *color.add(1), *color.add(2), *color.add(3)] };
    note_cmd_caller(name);
    record_typed(name, cmd, Cmd::ClearColor { index, rgba: words.map(f32::from_bits), mask });
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferClearColori(cmd: usize, index: c_int, color: *const i32, mask: c_int) {
    crate::nvn::coverage::enter();
    clear_color_words("nvnCommandBufferClearColori", cmd, index, color as *const u32, mask);
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferClearColorui(cmd: usize, index: c_int, color: *const u32, mask: c_int) {
    crate::nvn::coverage::enter();
    clear_color_words("nvnCommandBufferClearColorui", cmd, index, color, mask);
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferClearDepthStencil(
    cmd: usize,
    depth: f32,
    depth_mask_raw: u32,
    stencil: c_int,
    stencil_mask: c_int,
) {
    crate::nvn::coverage::enter();
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let depth_mask = depth_mask_raw as u8;
    rec!(
        "nvnCommandBufferClearDepthStencil",
        cmd,
        Cmd::ClearDepthStencil {
            depth,
            depth_mask: depth_mask != 0,
            stencil,
            stencil_mask
        }
    );
}
thread_local! {
    /// The last viewport set on a command buffer by this thread: (command buffer, x, y, w, h). A game hook that draws
    /// into part of the current viewport reads it (profile/games/totk/aspect.rs, movies).
    static LAST_VIEWPORT: std::cell::Cell<(usize, [c_int; 4])> = const { std::cell::Cell::new((0, [0; 4])) };
}

/// The last viewport this thread set on command buffer `cmd`.
pub fn last_viewport(cmd: usize) -> Option<[c_int; 4]> {
    let (c, v) = LAST_VIEWPORT.with(|l| l.get());
    (c == cmd && cmd != 0).then_some(v)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetViewport(
    cmd: usize,
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
) {
    crate::nvn::coverage::enter();
    LAST_VIEWPORT.with(|l| l.set((cmd, [x, y, w, h])));
    rec!(
        "nvnCommandBufferSetViewport",
        cmd,
        Cmd::SetViewport { x, y, w, h }
    );
}
/// The elements `first`.. of an array of the 16 viewports' state.
unsafe fn elements<T: Copy, const N: usize>(first: c_int, count: c_int, at: *const T) -> Option<Vec<[T; N]>> {
    let given = (0..16).contains(&first) && count >= 1 && first + count <= 16 && !at.is_null();
    given.then(|| std::slice::from_raw_parts(at as *const [T; N], count as usize).to_vec())
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetViewports(
    cmd: usize,
    first: c_int,
    count: c_int,
    ranges: *const f32,
) {
    crate::nvn::coverage::enter();
    let Some(rects) = elements::<_, 4>(first, count, ranges) else { return };
    let whole = |v: &[f32; 4]| v.iter().all(|f| f.fract() == 0.0);
    if first == 0 {
        LAST_VIEWPORT.with(|l| l.set((cmd, rects[0].map(|f| f.round() as i32))));
        if let [r @ [x, y, w, h]] = *rects {
            if whole(&r) {
                rec!("nvnCommandBufferSetViewports", cmd, Cmd::SetViewport { x: x as i32, y: y as i32, w: w as i32, h: h as i32 });
                return;
            }
        }
    }
    rec!("nvnCommandBufferSetViewports", cmd, Cmd::SetViewports { first: first as u8, rects });
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetScissor(
    cmd: usize,
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferSetScissor",
        cmd,
        Cmd::SetScissor { x, y, w, h }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetScissors(
    cmd: usize,
    first: c_int,
    count: c_int,
    rects: *const c_int,
) {
    crate::nvn::coverage::enter();
    let Some(rects) = elements::<_, 4>(first, count, rects) else { return };
    match *rects {
        [[x, y, w, h]] if first == 0 => rec!("nvnCommandBufferSetScissors", cmd, Cmd::SetScissor { x, y, w, h }),
        _ => rec!("nvnCommandBufferSetScissors", cmd, Cmd::SetScissors { first: first as u8, rects }),
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetDepthBounds(cmd: usize, enable_raw: u32, min: f32, max: f32) {
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let enable = enable_raw as u8;
    rec!(
        "nvnCommandBufferSetDepthBounds",
        cmd,
        Cmd::SetDepthBounds {
            enable: enable != 0,
            min,
            max
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetStencilRef(cmd: usize, faces: i32, value: i32) {
    rec!(
        "nvnCommandBufferSetStencilRef",
        cmd,
        Cmd::SetStencilValue {
            kind: 0,
            faces,
            value
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetStencilValueMask(cmd: usize, faces: i32, value: i32) {
    rec!(
        "nvnCommandBufferSetStencilValueMask",
        cmd,
        Cmd::SetStencilValue {
            kind: 1,
            faces,
            value
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetStencilMask(cmd: usize, faces: i32, value: i32) {
    rec!(
        "nvnCommandBufferSetStencilMask",
        cmd,
        Cmd::SetStencilValue {
            kind: 2,
            faces,
            value
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetDepthRange(cmd: usize, near: f32, far: f32) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferSetDepthRange",
        cmd,
        Cmd::SetDepthRange { near, far }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetDepthRanges(
    cmd: usize,
    first: c_int,
    count: c_int,
    ranges: *const f32,
) {
    crate::nvn::coverage::enter();
    let Some(ranges) = elements::<_, 2>(first, count, ranges) else { return };
    match *ranges {
        [[near, far]] if first == 0 => rec!("nvnCommandBufferSetDepthRanges", cmd, Cmd::SetDepthRange { near, far }),
        _ => rec!("nvnCommandBufferSetDepthRanges", cmd, Cmd::SetDepthRanges { first: first as u8, ranges }),
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetPrimitiveRestart(
    cmd: usize,
    enable_raw: u32,
    index: c_int,
) {
    crate::nvn::coverage::enter();
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let enable = enable_raw as u8;
    rec!(
        "nvnCommandBufferSetPrimitiveRestart",
        cmd,
        Cmd::SetPrimitiveRestart {
            enable: enable != 0,
            index: index as u32
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetRasterizerDiscard(cmd: usize, discard_raw: u32) {
    crate::nvn::coverage::enter();
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let discard = discard_raw as u8;
    rec!(
        "nvnCommandBufferSetRasterizerDiscard",
        cmd,
        Cmd::SetRasterizerDiscard(discard != 0)
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetDepthClamp(cmd: usize, enable_raw: u32) {
    crate::nvn::coverage::enter();
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let enable = enable_raw as u8;
    rec!(
        "nvnCommandBufferSetDepthClamp",
        cmd,
        Cmd::SetDepthClamp(enable != 0)
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetPolygonOffsetClamp(
    cmd: usize,
    factor: f32,
    units: f32,
    clamp: f32,
) {
    rec!(
        "nvnCommandBufferSetPolygonOffsetClamp",
        cmd,
        Cmd::SetPolygonOffset {
            factor,
            units,
            clamp
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetBlendColor(cmd: usize, color: *const f32) {
    crate::nvn::coverage::enter();
    let c = if color.is_null() {
        [0.0; 4]
    } else {
        [*color, *color.add(1), *color.add(2), *color.add(3)]
    };
    rec!("nvnCommandBufferSetBlendColor", cmd, Cmd::SetBlendColor(c));
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindProgram(
    cmd: usize,
    program: usize,
    stages: c_int,
) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindProgram",
        cmd,
        Cmd::BindProgram { program, stages }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindVertexBuffer(
    cmd: usize,
    index: c_int,
    addr: u64,
    size: usize,
) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindVertexBuffer",
        cmd,
        Cmd::BindVertexBuffer { index, addr, size }
    );
}
/// nvnCommandBufferBindVertexBuffers(cmd, first, count, const NVNbufferRange*): {address, size} each.
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindVertexBuffers(cmd: usize, first: c_int, count: c_int, ranges: *const [u64; 2]) {
    for i in 0..count.max(0) {
        let [addr, size] = if ranges.is_null() { [0, 0] } else { std::ptr::read_unaligned(ranges.add(i as usize)) };
        let index = first + i;
        let size = size as usize;
        rec!("nvnCommandBufferBindVertexBuffers", cmd, Cmd::BindVertexBuffer { index, addr, size });
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindVertexAttribState(
    cmd: usize,
    n: c_int,
    attribs: *const u32,
) {
    crate::nvn::coverage::enter();
    // NVNvertexAttribState is 4 bytes; NVN has 16 vertex attributes (NVN_DEVICE_INFO_VERTEX_ATTRIBUTES).
    if n > AttribState::MAX as c_int {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            println!("[!] nvnCommandBufferBindVertexAttribState with {} attributes: only the first {} are kept", n, AttribState::MAX);
        }
    }
    let mut v = AttribState::default();
    v.n = n.clamp(0, AttribState::MAX as c_int) as u8;
    for i in 0..v.n as usize {
        v.v[i] = std::ptr::read_unaligned(attribs.add(i));
    }
    rec!(
        "nvnCommandBufferBindVertexAttribState",
        cmd,
        Cmd::BindVertexAttribState(Box::new(v))
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindVertexStreamState(
    cmd: usize,
    n: c_int,
    streams: *const u64,
) {
    crate::nvn::coverage::enter();
    // NVNvertexStreamState is 8 bytes.
    let v = (0..n.max(0) as usize)
        .map(|i| std::ptr::read_unaligned(streams.add(i)))
        .collect();
    rec!(
        "nvnCommandBufferBindVertexStreamState",
        cmd,
        Cmd::BindVertexStreamState(v)
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindBlendState(cmd: usize, s: *const u64) {
    crate::nvn::coverage::enter();
    if !s.is_null() {
        crate::nvn::api::note_blend_state(std::ptr::read_unaligned(s));
    }
    rec!(
        "nvnCommandBufferBindBlendState",
        cmd,
        Cmd::BindBlendState(if s.is_null() {
            0
        } else {
            std::ptr::read_unaligned(s)
        })
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindColorState(cmd: usize, s: *const u32) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindColorState",
        cmd,
        // Only bits 0..17 are state (nvn::state::ColorState).
        Cmd::BindColorState(if s.is_null() {
            0
        } else {
            std::ptr::read_unaligned(s) & 0x1FFFF
        })
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindChannelMaskState(cmd: usize, s: *const u32) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindChannelMaskState",
        cmd,
        Cmd::BindChannelMaskState(if s.is_null() {
            0
        } else {
            std::ptr::read_unaligned(s)
        })
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindDepthStencilState(cmd: usize, s: *const u64) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindDepthStencilState",
        cmd,
        Cmd::BindDepthStencilState(if s.is_null() {
            0
        } else {
            std::ptr::read_unaligned(s) & crate::nvn::state::DS_DEFINED
        })
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindMultisampleState(cmd: usize, s: *const u64) {
    crate::nvn::coverage::enter();
    if !s.is_null() {
        crate::nvn::api::note_multisample_state(std::ptr::read_unaligned(s));
    }
    rec!(
        "nvnCommandBufferBindMultisampleState",
        cmd,
        Cmd::BindMultisampleState(if s.is_null() {
            0
        } else {
            std::ptr::read_unaligned(s)
        })
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_Barrier(cmd: usize, bits: c_int) {
    rec!("nvnCommandBufferBarrier", cmd, Cmd::Barrier(bits as u32));
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindPolygonState(cmd: usize, s: *const u32) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindPolygonState",
        cmd,
        // Only bits 0..8 are state (nvn::state::PolygonState); TotK's objects carry varying bytes above them.
        Cmd::BindPolygonState(if s.is_null() {
            0
        } else {
            std::ptr::read_unaligned(s) & 0xFF
        })
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetTexturePool(cmd: usize, pool: *const crate::nvn::api::NvnTexturePool) {
    crate::nvn::coverage::enter();
    rec!("nvnCommandBufferSetTexturePool", cmd, Cmd::SetTexturePool(crate::nvn::api::texture_pool_number(pool)));
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferSetSamplerPool(cmd: usize, pool: *const crate::nvn::api::NvnSamplerPool) {
    crate::nvn::coverage::enter();
    rec!("nvnCommandBufferSetSamplerPool", cmd, Cmd::SetSamplerPool(crate::nvn::api::sampler_pool_number(pool)));
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindTexture(
    cmd: usize,
    stage: c_int,
    index: c_int,
    handle: u64,
) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindTexture",
        cmd,
        Cmd::BindTexture {
            stage,
            index,
            handle
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindImage(cmd: usize, stage: i32, index: i32, handle: u64) {
    rec!(
        "nvnCommandBufferBindImage",
        cmd,
        Cmd::BindImage {
            stage,
            index,
            handle
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindImages(
    cmd: usize,
    stage: i32,
    first: i32,
    count: i32,
    handles: *const u64,
) {
    for i in 0..count.max(0) {
        let handle = if handles.is_null() {
            0
        } else {
            *handles.add(i as usize)
        };
        rec!(
            "nvnCommandBufferBindImages",
            cmd,
            Cmd::BindImage {
                stage,
                index: first + i,
                handle
            }
        );
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindTextures(
    cmd: usize,
    stage: c_int,
    first: c_int,
    count: c_int,
    handles: *const u64,
) {
    for i in 0..count.max(0) {
        let handle = if handles.is_null() {
            0
        } else {
            std::ptr::read_unaligned(handles.add(i as usize))
        };
        rec!(
            "nvnCommandBufferBindTextures",
            cmd,
            Cmd::BindTexture {
                stage,
                index: first + i,
                handle
            }
        );
    }
}
/// Separate textures and samplers (nvnCommandBufferBindSeparateTexture / Sampler) live in the bound texture table
/// beside the combined textures; they are kept with them under these index bases (TexBinding lookups map the table's
/// words to them).
pub const SEPARATE_TEXTURE_INDEX: i32 = 0x1000;
pub const SEPARATE_SAMPLER_INDEX: i32 = 0x2000;

#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindSeparateTexture(cmd: usize, stage: c_int, index: c_int, handle: u64) {
    let index = SEPARATE_TEXTURE_INDEX + index;
    rec!("nvnCommandBufferBindSeparateTexture", cmd, Cmd::BindTexture { stage, index, handle });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindSeparateSampler(cmd: usize, stage: c_int, index: c_int, handle: u64) {
    let index = SEPARATE_SAMPLER_INDEX + index;
    rec!("nvnCommandBufferBindSeparateSampler", cmd, Cmd::BindTexture { stage, index, handle });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindSeparateTextures(cmd: usize, stage: c_int, first: c_int, count: c_int, handles: *const u64) {
    for i in 0..count.max(0) {
        let handle = if handles.is_null() { 0 } else { std::ptr::read_unaligned(handles.add(i as usize)) };
        let index = SEPARATE_TEXTURE_INDEX + first + i;
        rec!("nvnCommandBufferBindSeparateTextures", cmd, Cmd::BindTexture { stage, index, handle });
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindSeparateSamplers(cmd: usize, stage: c_int, first: c_int, count: c_int, handles: *const u64) {
    for i in 0..count.max(0) {
        let handle = if handles.is_null() { 0 } else { std::ptr::read_unaligned(handles.add(i as usize)) };
        let index = SEPARATE_SAMPLER_INDEX + first + i;
        rec!("nvnCommandBufferBindSeparateSamplers", cmd, Cmd::BindTexture { stage, index, handle });
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SignalEvent(cmd: usize, event: *const crate::nvn::api::NvnEvent, mode: c_int, _location: c_int, _flags: c_int, value: u32) {
    // Every signal location is reached in stream order on one queue, after earlier commands.
    let addr = if event.is_null() { 0 } else { (*event).addr as u64 };
    rec!("nvnCommandBufferSignalEvent", cmd, Cmd::SignalEvent { addr, mode, value });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_WaitEvent(cmd: usize, event: *const crate::nvn::api::NvnEvent, mode: c_int, value: u32) {
    let addr = if event.is_null() { 0 } else { (*event).addr as u64 };
    rec!("nvnCommandBufferWaitEvent", cmd, Cmd::WaitEvent { addr, mode, value });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DrawTexture(cmd: usize, handle: u64, dst: *const f32, src: *const f32) {
    let region = |p: *const f32| if p.is_null() { [0.0; 4] } else { [*p, *p.add(1), *p.add(2), *p.add(3)] };
    rec!("nvnCommandBufferDrawTexture", cmd, Cmd::DrawTexture { handle, dst: region(dst), src: region(src) });
}
macro_rules! deferred_bind_recorder {
    ($($f:ident => $name:literal, $kind:ident;)+) => {$(
        #[no_mangle]
        pub unsafe extern "C" fn $f(cmd: usize, stage: c_int, first: c_int, count: c_int, array: u64) {
            rec!($name, cmd, Cmd::BindDeferred { kind: DeferredBind::$kind, stage, first, count, array });
        }
    )+};
}
deferred_bind_recorder! {
    hle_typed_cb_BindUniformBuffersDeferred => "nvnCommandBufferBindUniformBuffersDeferred", UniformBuffers;
    hle_typed_cb_BindStorageBuffersDeferred => "nvnCommandBufferBindStorageBuffersDeferred", StorageBuffers;
    hle_typed_cb_BindImagesDeferred => "nvnCommandBufferBindImagesDeferred", Images;
    hle_typed_cb_BindSeparateTexturesDeferred => "nvnCommandBufferBindSeparateTexturesDeferred", SeparateTextures;
    hle_typed_cb_BindSeparateSamplersDeferred => "nvnCommandBufferBindSeparateSamplersDeferred", SeparateSamplers;
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindTexturesDeferred(
    cmd: usize,
    stage: c_int,
    first: c_int,
    count: c_int,
    handles: *const u64,
) {
    rec!(
        "nvnCommandBufferBindTexturesDeferred",
        cmd,
        Cmd::BindTexturesDeferred {
            stage,
            first,
            count,
            handles: handles as u64
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetRenderEnable(cmd: usize, enable_raw: u32) {
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let enable = enable_raw as u8;
    rec!(
        "nvnCommandBufferSetRenderEnable",
        cmd,
        Cmd::SetRenderEnable(enable != 0)
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetRenderEnableConditional(
    cmd: usize,
    mode: c_int,
    counters: u64,
) {
    rec!(
        "nvnCommandBufferSetRenderEnableConditional",
        cmd,
        Cmd::SetRenderEnableConditional { mode, counters }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetPointSize(cmd: usize, size: f32) {
    rec!("nvnCommandBufferSetPointSize", cmd, Cmd::SetPointSize(size));
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetSampleMask(cmd: usize, mask: u32) {
    rec!("nvnCommandBufferSetSampleMask", cmd, Cmd::SetSampleMask(mask));
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetAlphaRef(cmd: usize, reference: f32) {
    rec!("nvnCommandBufferSetAlphaRef", cmd, Cmd::SetAlphaRef(reference));
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetProvokingVertexMode(cmd: usize, mode: u32) {
    crate::nvn::coverage::enter();
    rec!("nvnCommandBufferSetProvokingVertexMode", cmd, Cmd::SetProvokingVertexLast(mode as i32 != 0));
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetLineWidth(cmd: usize, width: f32) {
    crate::nvn::coverage::enter();
    rec!("nvnCommandBufferSetLineWidth", cmd, Cmd::SetLineWidth(width));
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DispatchCompute(cmd: usize, x: c_int, y: c_int, z: c_int) {
    rec!(
        "nvnCommandBufferDispatchCompute",
        cmd,
        Cmd::DispatchCompute { x, y, z }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferBindUniformBuffer(
    cmd: usize,
    stage: c_int,
    index: c_int,
    addr: u64,
    size: usize,
) {
    crate::nvn::coverage::enter();
    rec!(
        "nvnCommandBufferBindUniformBuffer",
        cmd,
        Cmd::BindUniformBuffer {
            stage,
            index,
            addr,
            size
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindUniformBuffers(
    cmd: usize,
    stage: c_int,
    first: c_int,
    count: c_int,
    ranges: *const u64,
) {
    for i in 0..count.max(0) {
        let (addr, size) = if ranges.is_null() {
            (0, 0)
        } else {
            (
                *ranges.add(i as usize * 2),
                *ranges.add(i as usize * 2 + 1) as usize,
            )
        };
        rec!(
            "nvnCommandBufferBindUniformBuffers",
            cmd,
            Cmd::BindUniformBuffer {
                stage,
                index: first + i,
                addr,
                size
            }
        );
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindStorageBuffer(
    cmd: usize,
    stage: c_int,
    index: c_int,
    addr: u64,
    size: usize,
) {
    rec!(
        "nvnCommandBufferBindStorageBuffer",
        cmd,
        Cmd::BindStorageBuffer {
            stage,
            index,
            addr,
            size
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_BindStorageBuffers(
    cmd: usize,
    stage: c_int,
    first: c_int,
    count: c_int,
    ranges: *const u64,
) {
    for i in 0..count.max(0) {
        let (addr, size) = if ranges.is_null() {
            (0, 0)
        } else {
            (
                *ranges.add(i as usize * 2),
                *ranges.add(i as usize * 2 + 1) as usize,
            )
        };
        rec!(
            "nvnCommandBufferBindStorageBuffers",
            cmd,
            Cmd::BindStorageBuffer {
                stage,
                index: first + i,
                addr,
                size
            }
        );
    }
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferUpdateUniformBuffer(
    cmd: usize,
    addr: u64,
    _buffer_size: usize,
    offset: isize,
    size: usize,
    data: *const u8,
) {
    crate::nvn::coverage::enter();
    let d = if data.is_null() || size == 0 || size > 0x10000 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(data, size).to_vec()
    };
    rec!(
        "nvnCommandBufferUpdateUniformBuffer",
        cmd,
        Cmd::UpdateUniformBuffer {
            addr,
            offset,
            data: d
        }
    );
}

thread_local! {
    /// --log-drawables: the drawable object the game is drawing on this thread, and its draw function.
    static DRAWABLE: std::cell::Cell<(usize, usize, u32)> = const { std::cell::Cell::new((0, 0, 0)) };
    static DRAW_CTX: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// TotK 1.1.2 drawable probe (profile hook at main+0x12de360): called before each render-list entry's draw.
pub unsafe extern "C" fn note_drawable(obj: usize, func: usize, ctx: usize) {
    DRAWABLE.with(|d| d.set((obj, func, 0)));
    DRAW_CTX.with(|c| c.set(ctx));
    if obj != 0 {
        drawable_cmd_stats(func, None);
    }
}

/// --log-drawables: NVN commands recorded per drawable call, by draw function and command (every 600 frames).
pub fn drawable_cmd_stats(func: usize, cmd: Option<&'static str>) {
    struct S {
        calls: std::collections::HashMap<usize, u64>,
        cmds: std::collections::HashMap<(usize, &'static str), u64>,
        last: u64,
    }
    static M: std::sync::Mutex<Option<S>> = std::sync::Mutex::new(None);
    let mut g = M.lock().unwrap();
    let s = g.get_or_insert_with(|| S {
        calls: Default::default(),
        cmds: Default::default(),
        last: 0,
    });
    let base = crate::guest::loader::main_base();
    let k = func.wrapping_sub(base);
    match cmd {
        None => *s.calls.entry(k).or_default() += 1,
        Some(c) => *s.cmds.entry((k, c)).or_default() += 1,
    }
    let frame = crate::gpu::backend().presented_frames();
    if frame >= s.last + 600 {
        s.last = frame;
        let mut funcs: Vec<_> = s.calls.iter().map(|(k, v)| (*v, *k)).collect();
        funcs.sort_unstable_by(|a, b| b.cmp(a));
        for (calls, f) in funcs.iter().take(4) {
            let mut c: Vec<_> = s
                .cmds
                .iter()
                .filter(|((ff, _), _)| ff == f)
                .map(|((_, n), v)| (*v, *n))
                .collect();
            c.sort_unstable_by(|a, b| b.cmp(a));
            let l: Vec<String> = c
                .iter()
                .take(14)
                .map(|(v, n)| {
                    format!(
                        "{} {:.2}",
                        n.trim_start_matches("nvnCommandBuffer"),
                        *v as f64 / *calls as f64
                    )
                })
                .collect();
            println!(
                "[drawable-cmds] main+{:#x}: {} calls; commands per call: {}",
                f,
                calls,
                l.join(", ")
            );
        }
        s.calls.clear();
        s.cmds.clear();
    }
}

/// The current drawable (object, draw function) of this thread (--log-drawables).
pub fn current_drawable() -> (usize, usize) {
    DRAWABLE.with(|d| {
        let (o, f, _) = d.get();
        (o, f)
    })
}

/// The current drawable and the number of draws it recorded before this one (its draw ordinal), counting this draw.
fn next_drawable_draw() -> (usize, usize, u32) {
    DRAWABLE.with(|d| {
        let (o, f, n) = d.get();
        d.set((o, f, n + 1));
        (o, f, n)
    })
}

/// --log-draw-callers=N: which game code records the draws. Every draw of frames N..N+60 is counted by its guest call
/// chain (the first five return addresses inside main, from the frame-pointer records; the first record is the HLE
/// trampoline's), with its index / vertex count; printed once after frame N+60, most draws first. For finding the render
/// systems worth patching in the game.
#[inline(always)]
unsafe fn note_draw_caller(count: c_int) -> u32 {
    note_draw_caller_at(count, 0)
}

unsafe fn note_draw_caller_at(count: c_int, index_addr: u64) -> u32 {
    static DRAWABLES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *DRAWABLES.get_or_init(|| crate::settings::get().totk.diagnostics.log_drawables) {
        let (obj, func, nth) = next_drawable_draw();
        note_drawable_class(func, count);
        // Token: the object and the draw's index range (indexed draws: the sub-mesh range drawn, stable when culling
        // shifts the ordinal), else its ordinal within the object's draw call.
        let id = if index_addr != 0 {
            (index_addr as u32)
                ^ ((index_addr >> 32) as u32).rotate_left(16)
                ^ (count as u32).wrapping_mul(0x27D4_EB2F)
        } else {
            nth.wrapping_mul(0x85EB_CA6B)
        };
        let ctx = DRAW_CTX.with(|c| c.get());
        if obj != 0 {
            // Draws repeating an identity within the frame (the same mesh range drawn again by the same drawable in the
            // same pass), per draw function.
            static SEEN: std::sync::Mutex<
                Option<(
                    u64,
                    std::collections::HashSet<(usize, u64, i32, usize)>,
                    std::collections::HashMap<usize, (u64, u64)>,
                    u64,
                )>,
            > = std::sync::Mutex::new(None);
            let mut g = SEEN.lock().unwrap();
            let (f, set, per, last) =
                g.get_or_insert_with(|| (0, Default::default(), Default::default(), 0));
            let frame = crate::gpu::backend().presented_frames();
            if *f != frame {
                set.clear();
                *f = frame;
            }
            let base = crate::guest::loader::main_base();
            let k = func.wrapping_sub(base);
            let e = per.entry(k).or_default();
            e.0 += 1;
            if !set.insert((obj, index_addr, count, ctx)) {
                e.1 += 1;
            }
            if frame >= *last + 600 {
                *last = frame;
                for (k, (n, r)) in per.iter() {
                    if *n > 600 {
                        println!("[drawables] main+{:#x}: {:.1}% of its draws repeat an identity within the frame", k, 100.0 * *r as f64 / *n as f64);
                    }
                }
                per.clear();
            }
        }
        return if obj != 0 {
            (((obj >> 3) as u32).wrapping_mul(0x9E37_79B1)
                ^ id
                ^ ((ctx >> 4) as u32).wrapping_mul(0x1656_67B1))
                | 1
        } else {
            0
        };
    }
    // Measurement (--log-draw-items): the draw's game object instead of its caller, from the game version's profile.
    static ITEMS: std::sync::OnceLock<Option<unsafe fn() -> u32>> = std::sync::OnceLock::new();
    if let Some(item) = *ITEMS.get_or_init(|| {
        crate::settings::get().totk.diagnostics.log_draw_items
            .then(|| crate::profile::active_version().and_then(|v| v.draw_item))
            .flatten()
    }) {
        return item();
    }
    static FROM: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let Some(from) = *FROM.get_or_init(|| crate::settings::get().log.log_draw_callers) else {
        return 0;
    };
    let frame = crate::gpu::backend().presented_frames();
    if frame < from {
        return 0;
    }
    static MAP: std::sync::Mutex<Option<std::collections::HashMap<[u32; 8], (u64, u64)>>> =
        std::sync::Mutex::new(None);
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if frame >= from + 60 {
        if !DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let g = MAP.lock().unwrap();
            let mut rows: Vec<_> = g
                .as_ref()
                .map(|m| m.iter().map(|(k, v)| (*k, *v)).collect())
                .unwrap_or_default();
            rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
            let total: u64 = rows.iter().map(|r| r.1 .0).sum();
            println!(
                "[draw-callers] frames {}..{}: {} draws per frame, {} call chains",
                from,
                from + 60,
                total / 60,
                rows.len()
            );
            for (k, (n, idx)) in rows.iter() {
                let chain: Vec<String> = k
                    .iter()
                    .filter(|&&a| a != 0)
                    .map(|a| format!("{:#x}", a))
                    .collect();
                println!(
                    "[draw-callers] {:7.1} draws {:9.0} idx per frame  main+ {}",
                    *n as f64 / 60.0,
                    *idx as f64 / 60.0,
                    chain.join(" <- ")
                );
            }
            // Executor time per first return address (Gfx::run_list around each draw: planning on the Presentation Thread).
            let t = DRAW_TIME.lock().unwrap();
            let mut tr: Vec<_> = t
                .as_ref()
                .map(|m| m.iter().map(|(k, v)| (*k, *v)).collect())
                .unwrap_or_default();
            tr.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
            let tt: u64 = tr.iter().map(|r| r.1 .0).sum();
            println!(
                "[draw-time] executor time in draws: {:.2} ms per frame",
                tt as f64 / 60.0 / 1e6
            );
            for (k, (ns, n)) in tr.iter().take(40) {
                println!(
                    "[draw-time] {:6.3} ms {:6.1} draws per frame ({:5.2} us each)  main+{:#x}",
                    *ns as f64 / 60.0 / 1e6,
                    *n as f64 / 60.0,
                    *ns as f64 / *n.max(&1) as f64 / 1e3,
                    k
                );
            }
        }
        return 0;
    }
    let mut key = [0u32; 8];
    guest_callers(&mut key);
    let mut g = MAP.lock().unwrap();
    let e = g
        .get_or_insert_with(Default::default)
        .entry(key)
        .or_default();
    e.0 += 1;
    e.1 += count.max(0) as u64;
    key[0]
}

/// --log-drawables: draws per drawable class (its draw function, main+ offset), printed every 600 frames.
fn note_drawable_class(func: usize, count: c_int) {
    static M: std::sync::Mutex<Option<(std::collections::HashMap<usize, (u64, u64)>, u64)>> =
        std::sync::Mutex::new(None);
    let mut g = M.lock().unwrap();
    let (m, last) = g.get_or_insert_with(|| (Default::default(), 0));
    let base = crate::guest::loader::main_base();
    let k = if func >= base && func < base + (256 << 20) {
        func - base
    } else {
        0
    };
    let e = m.entry(k).or_default();
    e.0 += 1;
    e.1 += count.max(0) as u64;
    let frame = crate::gpu::backend().presented_frames();
    if frame >= *last + 600 {
        let n = (frame - *last).max(1) as f64;
        *last = frame;
        let mut rows: Vec<_> = m.iter().map(|(k, v)| (*k, *v)).collect();
        rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
        println!("[drawables] f{}: draws per frame by drawable draw function (0 = outside the render-list loop):", frame);
        for (k, (d, i)) in rows.iter().take(30) {
            println!(
                "[drawables]   {:7.1} draws {:9.0} idx  main+{:#x}",
                *d as f64 / n,
                *i as f64 / n,
                k
            );
        }
        m.clear();
    }
}

static DRAW_TIME: std::sync::Mutex<Option<std::collections::HashMap<u32, (u64, u64)>>> =
    std::sync::Mutex::new(None);

/// --log-draw-callers: executor time of one draw recorded by `caller` (0: not tagged).
pub fn note_draw_time(caller: u32, ns: u64) {
    if caller == 0 {
        return;
    }
    let mut g = DRAW_TIME.lock().unwrap();
    let e = g
        .get_or_insert_with(Default::default)
        .entry(caller)
        .or_default();
    e.0 += ns;
    e.1 += 1;
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferDrawArrays(
    cmd: usize,
    mode: c_int,
    first: c_int,
    count: c_int,
) {
    crate::nvn::coverage::enter();
    let caller = note_draw_caller(count);
    rec!(
        "nvnCommandBufferDrawArrays",
        cmd,
        Cmd::DrawArrays {
            mode,
            first,
            count,
            caller
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferDrawElements(
    cmd: usize,
    mode: c_int,
    index_type: c_int,
    count: c_int,
    index_addr: u64,
) {
    crate::nvn::coverage::enter();
    let caller = note_draw_caller_at(count, index_addr);
    rec!(
        "nvnCommandBufferDrawElements",
        cmd,
        Cmd::DrawElements {
            mode,
            index_type,
            count,
            index_addr,
            base_vertex: 0,
            caller
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferDrawElementsBaseVertex(
    cmd: usize,
    mode: c_int,
    index_type: c_int,
    count: c_int,
    index_addr: u64,
    base_vertex: c_int,
) {
    crate::nvn::coverage::enter();
    let caller = note_draw_caller_at(count, index_addr);
    rec!(
        "nvnCommandBufferDrawElementsBaseVertex",
        cmd,
        Cmd::DrawElements {
            mode,
            index_type,
            count,
            index_addr,
            base_vertex,
            caller
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferCallCommands(
    cmd: usize,
    n: c_int,
    handles: *const u64,
) {
    crate::nvn::coverage::enter();
    let v: smallvec::SmallVec<[u64; 2]> = (0..n.max(0) as usize)
        .map(|i| std::ptr::read_unaligned(handles.add(i)))
        .collect();
    rec!("nvnCommandBufferCallCommands", cmd, Cmd::CallCommands(v));
}

/// nvnCommandBufferCopyCommands: the command sets' commands are copied into the one being recorded, as they are now (a
/// later reuse of their memory does not change the copy), each counted against this command buffer's memory.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnCommandBufferCopyCommands(cmd: usize, n: c_int, handles: *const u64) {
    crate::nvn::coverage::enter();
    crate::horizon::call_log::record_hle_call("nvnCommandBufferCopyCommands");
    for i in 0..n.max(0) as usize {
        let h = std::ptr::read_unaligned(handles.add(i));
        let Some(list) = crate::nvn::api::command_list(h) else {
            static WARNED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
            let mut w = WARNED.lock().unwrap();
            if !w.contains(&h) {
                w.push(h);
                println!(
                    "[!] NVN: nvnCommandBufferCopyCommands: command set {h:#x} is {}; nothing copied",
                    crate::nvn::api::missing_list(h)
                );
            }
            continue;
        };
        for op in &list.ops {
            match (&op.typed, &op.args) {
                (Some(t), _) => record_typed(op.name, cmd, t.clone()),
                (None, Some(a)) => crate::nvn::api::record_generic(op.name, cmd as *mut _, a[0], a[1], a[2], a[3], a[4]),
                (None, None) => {}
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DrawArraysInstanced(
    cmd: usize,
    mode: c_int,
    first: c_int,
    count: c_int,
    base_instance: c_int,
    instances: c_int,
) {
    let caller = note_draw_caller(count * instances.max(1));
    rec!(
        "nvnCommandBufferDrawArraysInstanced",
        cmd,
        Cmd::DrawArraysInstanced {
            mode,
            first,
            count,
            base_instance,
            instances,
            caller
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DrawElementsInstanced(
    cmd: usize,
    mode: c_int,
    index_type: c_int,
    count: c_int,
    index_addr: u64,
    base_vertex: c_int,
    base_instance: c_int,
    instances: c_int,
) {
    let caller = note_draw_caller_at(count * instances.max(1), index_addr);
    rec!(
        "nvnCommandBufferDrawElementsInstanced",
        cmd,
        Cmd::DrawElementsInstanced {
            mode,
            index_type,
            count,
            index_addr,
            base_vertex,
            base_instance,
            instances,
            caller
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DispatchComputeIndirect(cmd: usize, addr: u64) {
    rec!("nvnCommandBufferDispatchComputeIndirect", cmd, Cmd::DispatchComputeIndirect { addr });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DrawArraysIndirect(cmd: usize, mode: c_int, addr: u64) {
    let caller = note_draw_caller(0);
    rec!("nvnCommandBufferDrawArraysIndirect", cmd, Cmd::DrawArraysIndirect { mode, addr, caller });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DrawElementsIndirect(cmd: usize, mode: c_int, index_type: c_int, index_addr: u64, addr: u64) {
    let caller = note_draw_caller_at(0, index_addr);
    rec!("nvnCommandBufferDrawElementsIndirect", cmd, Cmd::DrawElementsIndirect { mode, index_type, index_addr, addr, caller });
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_MultiDrawArraysIndirectCount(cmd: usize, mode: c_int, addr: u64, count_addr: u64, max: c_int, stride: i64) {
    let caller = note_draw_caller(0);
    rec!(
        "nvnCommandBufferMultiDrawArraysIndirectCount",
        cmd,
        Cmd::MultiDrawIndirectCount(Box::new(MultiDraw { mode, index: None, addr, count_addr, max, stride, caller }))
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_MultiDrawElementsIndirectCount(
    cmd: usize,
    mode: c_int,
    index_type: c_int,
    index_addr: u64,
    addr: u64,
    count_addr: u64,
    max: c_int,
    stride: i64,
) {
    let caller = note_draw_caller_at(0, index_addr);
    rec!(
        "nvnCommandBufferMultiDrawElementsIndirectCount",
        cmd,
        Cmd::MultiDrawIndirectCount(Box::new(MultiDraw { mode, index: Some((index_type, index_addr)), addr, count_addr, max, stride, caller }))
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ResetCounter(cmd: usize, counter: c_int) {
    rec!(
        "nvnCommandBufferResetCounter",
        cmd,
        Cmd::ResetCounter { counter }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ReportCounter(cmd: usize, counter: c_int, addr: u64) {
    rec!(
        "nvnCommandBufferReportCounter",
        cmd,
        Cmd::ReportCounter { counter, addr }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ReportValue(cmd: usize, value: u32, addr: u64) {
    rec!(
        "nvnCommandBufferReportValue",
        cmd,
        Cmd::ReportValue { value, addr }
    );
}

// ---- copies ----

/// nvnCommandBufferSetCopyRowStride / SetCopyImageStride are per-command-buffer state that is NOT stored in the command
/// stream, so it is captured into each copy command as it is recorded.
static COPY_STRIDES: std::sync::Mutex<Vec<(usize, isize, isize)>> =
    std::sync::Mutex::new(Vec::new());

/// The command buffer's (row, image) copy strides (0: tightly packed).
pub(crate) fn copy_strides(cmd: usize) -> (isize, isize) {
    COPY_STRIDES
        .lock()
        .unwrap()
        .iter()
        .find(|e| e.0 == cmd)
        .map(|e| (e.1, e.2))
        .unwrap_or((0, 0))
}

/// nvnCommandBufferInitialize / Finalize: a command buffer starts with tightly packed copies (strides 0), also one that
/// reuses the memory of an earlier command buffer.
pub(crate) fn reset_copy_strides(cmd: usize) {
    COPY_STRIDES.lock().unwrap().retain(|e| e.0 != cmd);
}

fn set_copy_stride(cmd: usize, row: Option<isize>, image: Option<isize>) {
    let mut v = COPY_STRIDES.lock().unwrap();
    if let Some(e) = v.iter_mut().find(|e| e.0 == cmd) {
        if let Some(r) = row {
            e.1 = r;
        }
        if let Some(i) = image {
            e.2 = i;
        }
    } else {
        v.push((cmd, row.unwrap_or(0), image.unwrap_or(0)));
    }
}

unsafe fn tex_ref(tex: usize, view: *const u8) -> TexRef {
    crate::nvn::api::capture_texture(tex);
    let (level, layer) = view_level_layer(view);
    // Debug: --log-texref logs the object's state as recorded (generation, size, storage).
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LOG.get_or_init(|| crate::settings::get().log.log_texref) {
        if let Some((gen, t)) = crate::nvn::api::texture_snapshot(tex) {
            println!(
                "[texref] record tex={:#x} gen={} {}x{} fmt={} storage={:#x} level={} layer={}",
                tex, gen, t.width, t.height, t.format, t.storage, level, layer
            );
        }
    }
    TexRef {
        texture: tex,
        gen: crate::nvn::api::texture_ref_gen(tex),
        level,
        layer,
    }
}

unsafe fn region(r: *const i32) -> Region {
    if r.is_null() {
        return Region::default();
    }
    Region {
        x: *r,
        y: *r.add(1),
        z: *r.add(2),
        w: *r.add(3),
        h: *r.add(4),
        d: *r.add(5),
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetCopyRowStride(cmd: usize, stride: isize) {
    set_copy_stride(cmd, Some(stride), None);
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_SetCopyImageStride(cmd: usize, stride: isize) {
    set_copy_stride(cmd, None, Some(stride));
}

/// A copy between buffer and texture memory in the pieces that mirror it (NVNcopyFlags MIRROR_X 0x4, MIRROR_Y 0x8, MIRROR_Z
/// 0x10): each piece's offset in the buffer and its region, for texels of `texel` bytes and strides as set (0: tight); and
/// the strides all pieces have. A mirrored row is a piece of one row, a mirrored column one of a single texel's width: its
/// rows keep the buffer's row stride.
fn mirrored_copy(flags: c_int, r: Region, texel: usize, row: isize, image: isize) -> (Vec<(u64, Region)>, isize, isize) {
    let row = if row > 0 { row } else { r.w as isize * texel as isize };
    let image = if image > 0 { image } else { row * r.h as isize };
    let mut pieces = Vec::new();
    for i in 0..r.d {
        let z = r.z + if flags & 0x10 != 0 { r.d - 1 - i } else { i };
        let at = i as u64 * image as u64;
        let rows: Vec<(u64, i32, i32)> =
            if flags & 0x8 == 0 { vec![(0, r.y, r.h)] } else { (0..r.h).map(|j| (j as u64 * row as u64, r.y + r.h - 1 - j, 1)).collect() };
        let columns: Vec<(u64, i32, i32)> =
            if flags & 0x4 == 0 { vec![(0, r.x, r.w)] } else { (0..r.w).map(|k| (k as u64 * texel as u64, r.x + r.w - 1 - k, 1)).collect() };
        for &(row_at, y, h) in &rows {
            for &(column_at, x, w) in &columns {
                pieces.push((at + row_at + column_at, Region { x, y, z, w, h, d: 1, ..r }));
            }
        }
    }
    (pieces, row, image)
}

/// mirrored_copy for texture `tex`, or None for a copy that is not mirrored. Only a copy into a texture mirrors in x (the
/// header: MIRROR_X is for texture to texture copies and buffer to texture copies on the 2D engine).
unsafe fn mirrored(flags: c_int, tex: usize, r: Region, (row, image): (isize, isize), into_texture: bool) -> Option<(Vec<(u64, Region)>, isize, isize)> {
    let mut flags = flags;
    if !into_texture && flags & 0x4 != 0 {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            println!("[!] NVN: a texture to buffer copy mirrored in x is not supported: copied unmirrored");
        }
        flags &= !0x4;
    }
    if flags & 0x1c == 0 {
        return None;
    }
    let format = crate::nvn::api::texture_snapshot(tex)?.1.format;
    Some(mirrored_copy(flags, r, crate::nvn::layout::format_info(format)?.bytes as usize, row, image))
}

#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_CopyBufferToTexture(
    cmd: usize,
    src: u64,
    dst: usize,
    dst_view: *const u8,
    dst_region: *const i32,
    flags: c_int,
) {
    let (row_stride, image_stride) = copy_strides(cmd);
    if let Some((pieces, row_stride, image_stride)) = mirrored(flags, dst, region(dst_region), (row_stride, image_stride), true) {
        for (at, region) in pieces {
            rec!(
                "nvnCommandBufferCopyBufferToTexture",
                cmd,
                Cmd::CopyBufferToTexture { src: src + at, dst: Box::new(tex_ref(dst, dst_view)), region: Box::new(region), row_stride, image_stride }
            );
        }
        return;
    }
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LOG.get_or_init(|| crate::settings::get().log.log_movie) {
        println!(
            "[movie] record CopyBufferToTexture cb={:#x} src={:#x} dst={:#x} region={:?}",
            cmd,
            src,
            dst,
            region(dst_region)
        );
    }
    rec!(
        "nvnCommandBufferCopyBufferToTexture",
        cmd,
        Cmd::CopyBufferToTexture {
            src,
            dst: Box::new(tex_ref(dst, dst_view)),
            region: Box::new(region(dst_region)),
            row_stride,
            image_stride,
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_CopyTextureToBuffer(
    cmd: usize,
    src: usize,
    src_view: *const u8,
    src_region: *const i32,
    dst: u64,
    flags: c_int,
) {
    let (row_stride, image_stride) = copy_strides(cmd);
    if let Some((pieces, row_stride, image_stride)) = mirrored(flags, src, region(src_region), (row_stride, image_stride), false) {
        for (at, region) in pieces {
            rec!(
                "nvnCommandBufferCopyTextureToBuffer",
                cmd,
                Cmd::CopyTextureToBuffer { src: Box::new(tex_ref(src, src_view)), region: Box::new(region), dst: dst + at, row_stride, image_stride }
            );
        }
        return;
    }
    rec!(
        "nvnCommandBufferCopyTextureToBuffer",
        cmd,
        Cmd::CopyTextureToBuffer {
            src: Box::new(tex_ref(src, src_view)),
            region: Box::new(region(src_region)),
            dst,
            row_stride,
            image_stride,
        }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_CopyTextureToTexture(
    cmd: usize,
    src: usize,
    src_view: *const u8,
    src_region: *const i32,
    dst: usize,
    dst_view: *const u8,
    dst_region: *const i32,
    flags: c_int,
) {
    rec!(
        "nvnCommandBufferCopyTextureToTexture",
        cmd,
        Cmd::CopyTextureToTexture(Box::new(CopyTextureToTextureParams {
            src: tex_ref(src, src_view),
            src_region: region(src_region),
            dst: tex_ref(dst, dst_view),
            dst_region: region(dst_region),
            flags,
        }))
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_Downsample(cmd: usize, src: usize, dst: usize) {
    rec!(
        "nvnCommandBufferDownsample",
        cmd,
        Cmd::Downsample(Box::new(DownsampleParams {
            src: tex_ref(src, std::ptr::null()),
            dst: tex_ref(dst, std::ptr::null()),
        }))
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_DownsampleTextureView(
    cmd: usize,
    src: usize,
    src_view: *const u8,
    dst: usize,
    dst_view: *const u8,
) {
    rec!(
        "nvnCommandBufferDownsampleTextureView",
        cmd,
        Cmd::Downsample(Box::new(DownsampleParams {
            src: tex_ref(src, src_view),
            dst: tex_ref(dst, dst_view),
        }))
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_CopyBufferToBuffer(
    cmd: usize,
    src: u64,
    dst: u64,
    size: usize,
    _flags: c_int,
) {
    rec!(
        "nvnCommandBufferCopyBufferToBuffer",
        cmd,
        Cmd::CopyBufferToBuffer { src, dst, size }
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ClearBuffer(cmd: usize, dst: u64, size: usize, value: u32) {
    rec!(
        "nvnCommandBufferClearBuffer",
        cmd,
        Cmd::ClearBuffer { dst, size, value }
    );
}
unsafe fn clear_texture(
    cmd: usize,
    name: &'static str,
    dst: usize,
    view: *const u8,
    r: *const i32,
    color: *const u32,
    mask: c_int,
) {
    let c = if color.is_null() {
        [0; 4]
    } else {
        [*color, *color.add(1), *color.add(2), *color.add(3)]
    };
    record_typed(
        name,
        cmd,
        Cmd::ClearTexture(Box::new(ClearTextureParams {
            dst: tex_ref(dst, view),
            region: region(r),
            color: c,
            mask,
        })),
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ClearTexture(
    cmd: usize,
    dst: usize,
    view: *const u8,
    r: *const i32,
    color: *const f32,
    mask: c_int,
) {
    clear_texture(
        cmd,
        "nvnCommandBufferClearTexture",
        dst,
        view,
        r,
        color as *const u32,
        mask,
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ClearTexturei(
    cmd: usize,
    dst: usize,
    view: *const u8,
    r: *const i32,
    color: *const i32,
    mask: c_int,
) {
    clear_texture(
        cmd,
        "nvnCommandBufferClearTexturei",
        dst,
        view,
        r,
        color as *const u32,
        mask,
    );
}
#[no_mangle]
pub unsafe extern "C" fn hle_typed_cb_ClearTextureui(
    cmd: usize,
    dst: usize,
    view: *const u8,
    r: *const i32,
    color: *const u32,
    mask: c_int,
) {
    clear_texture(
        cmd,
        "nvnCommandBufferClearTextureui",
        dst,
        view,
        r,
        color,
        mask,
    );
}



const _: () = assert!(
    std::mem::size_of::<Cmd>() <= 48,
    "Cmd grew: keep large payloads out of line"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_copies_run_the_other_way() {
        let r = Region { x: 1, y: 2, z: 3, w: 4, h: 2, d: 2 };
        let places = |flags, row, image| {
            let (p, row, image) = mirrored_copy(flags, r, 4, row, image);
            (p.iter().map(|(at, r)| (*at, r.y, r.h, r.z)).collect::<Vec<_>>(), row, image)
        };
        assert_eq!(places(0x10, 0, 0), (vec![(0, 2, 2, 4), (32, 2, 2, 3)], 16, 32));
        assert_eq!(places(0x8, 0, 0), (vec![(0, 3, 1, 3), (16, 2, 1, 3), (32, 3, 1, 4), (48, 2, 1, 4)], 16, 32));
        assert_eq!(places(0x18, 64, 256), (vec![(0, 3, 1, 4), (64, 2, 1, 4), (256, 3, 1, 3), (320, 2, 1, 3)], 64, 256));
        let columns = |flags| {
            let (p, _, _) = mirrored_copy(flags, r, 4, 0, 0);
            p.iter().map(|(at, r)| (*at, r.x, r.w, r.y, r.h)).collect::<Vec<_>>()
        };
        assert_eq!(columns(0x4)[..4], [(0, 4, 1, 2, 2), (4, 3, 1, 2, 2), (8, 2, 1, 2, 2), (12, 1, 1, 2, 2)]);
        assert_eq!(columns(0xc)[..5], [(0, 4, 1, 3, 1), (4, 3, 1, 3, 1), (8, 2, 1, 3, 1), (12, 1, 1, 3, 1), (16, 4, 1, 2, 1)]);
    }
}
