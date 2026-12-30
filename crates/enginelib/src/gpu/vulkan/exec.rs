// Running recorded NVN command lists on Vulkan.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::hash::{Hash, Hasher};

use ash::vk;
use sass2spv::accessor::GraphicsState;
use sass2spv::types::InputTopology;
use sass2spv::types::AttributeType;

use super::device::Dev;
use super::shader::{self, Feed, Stage};
use super::texture::{self, Textures};
use super::{format, gpu_clock, pipelines, state, Arena, Imports};
use crate::gpu::{GpuOnlyTexture, Texels};
use crate::nvn::api::NvnTexture;
use crate::nvn::cmd::{AttribState, Cmd, RtRef};

#[path = "copy.rs"]
mod copy;
#[path = "draw.rs"]
mod draw;
#[path = "draw_texture.rs"]
mod draw_texture;
#[path = "masked_clear.rs"]
mod masked_clear;
#[path = "record.rs"]
mod record;
#[path = "pick.rs"]
mod pick;
#[path = "outline.rs"]
pub(super) mod outline;
#[path = "decode.rs"]
mod decode;
pub(super) use outline::outline_objects;
pub(super) use pick::{pick_object, picked_object, set_main_depth};
pub(super) use draw::{desc_streams, fragment_graphics_state, vertex_graphics_state, vertex_streams};

/// Bindings by (NVN stage, index): the six stages' first N indices in place (the commands set and the draws read them
/// several times per draw), others in a map.
struct Slots<T: Copy, const N: usize> {
    fixed: [[Option<T>; N]; 6],
    rest: HashMap<(i32, i32), T>,
}

impl<T: Copy, const N: usize> Default for Slots<T, N> {
    fn default() -> Self {
        Slots { fixed: [[None; N]; 6], rest: HashMap::default() }
    }
}

impl<T: Copy, const N: usize> Slots<T, N> {
    fn get(&self, stage: i32, index: i32) -> Option<T> {
        match self.fixed.get(stage as usize).and_then(|s| s.get(index as usize)) {
            Some(v) => *v,
            None => self.rest.get(&(stage, index)).copied(),
        }
    }

    fn set(&mut self, stage: i32, index: i32, v: T) {
        match self.fixed.get_mut(stage as usize).and_then(|s| s.get_mut(index as usize)) {
            Some(x) => *x = Some(v),
            None => {
                self.rest.insert((stage, index), v);
            }
        }
    }
}

/// NVN state the commands set (it persists across submits, as the queue's does).
#[derive(Default)]
struct Nvn {
    colors: Vec<RtRef>,
    depth: Option<RtRef>,
    viewport: (i32, i32, i32, i32),
    viewports: Option<std::sync::Arc<crate::nvn::viewports::Viewports>>,
    scissor: Option<(i32, i32, i32, i32)>,
    depth_range: (f32, f32),
    blend: [u64; 8],
    color_state: u32,
    channel_mask: Option<u32>,
    depth_stencil: Option<u64>,
    polygon: u32,
    multisample: u64,
    /// Stencil reference, value (read) mask and write mask, [front, back].
    stencil: [[u32; 2]; 3],
    blend_color: [f32; 4],
    /// The graphics program bound last (for logs).
    program: usize,
    /// The program each graphics stage takes its shader from, by NVNshaderStageBits bit: vertex, fragment, geometry,
    /// tessellation control, tessellation evaluation. nvnCommandBufferBindProgram binds a program for the stages its
    /// mask names; the others keep theirs (Bastion binds a vertex-only and a fragment-only program).
    stage_programs: [usize; 5],
    compute_program: usize,
    vertex_buffers: [(u64, usize); 16],
    attribs: AttribState,
    streams: Vec<u64>,
    uniforms: Slots<(u64, usize), 16>,
    storage: Slots<(u64, usize), 16>,
    textures: Slots<u64, 48>,
    images: Slots<u64, 16>,
    render_disabled: bool,
    /// What the queues the commands ran on left behind (Cmd::Queue).
    queues: crate::gpu::queue_state::Queues,
    prim_restart: Option<u32>,
    depth_clamp: bool,
    /// nvnCommandBufferSetProvokingVertexMode FIRST: flat inputs from a primitive's first vertex (NVN's default is LAST).
    first_provokes: bool,
    /// nvnCommandBufferSetRasterizerDiscard: draws make no fragments (Ctx::vertex_only_draw).
    rasterizer_discard: bool,
    polygon_offset: (f32, f32, f32),
    point_size: f32,
    /// nvnCommandBufferSetLineWidth.
    line_width: f32,
    /// nvnCommandBufferSetAlphaRef.
    alpha_ref: f32,
    /// nvnCommandBufferSetSampleMask.
    sample_mask: u32,
    /// nvnCommandBufferSetDepthBounds, when enabled.
    depth_bounds: Option<(f32, f32)>,
    /// The object the game draws (Cmd::Object), 0 where it names none (pick.rs).
    object: u64,
    /// The frame the submitted list the command is reached from was recorded in (pick.rs).
    list_recorded: u64,
}

/// The render pass being recorded.
struct Pass {
    /// The attached images (render-target feedback: a draw sampling one of them).
    images: Vec<vk::Image>,
    colors: Vec<Option<(vk::ImageView, vk::Format, i32)>>,
    depth: Option<(vk::ImageView, vk::Format)>,
    /// The targets' NVN formats (texture, view; pipeline lists).
    nvn_colors: [(u32, u32); 8],
    nvn_depth: (u32, u32),
    /// Draws by (vertex, fragment) stage name (the frame history's journal).
    pairs: Vec<(u64, u64, u32)>,
    extent: (u32, u32),
    samples: vk::SampleCountFlags,
    /// Rendering begins at the first draw: clears of whole attachments before it become their load operation (a tiled
    /// GPU then never loads them), as the Metal backend folds clears into its load actions.
    begun: bool,
    color_clears: Vec<Option<vk::ClearColorValue>>,
    depth_clear: Option<(vk::ImageAspectFlags, vk::ClearDepthStencilValue)>,
    /// The targets to load or replace when rendering begins: each attachment's image, if the attachment is all of it.
    color_targets: Vec<Option<(texture::Desc, bool)>>,
    depth_target: Option<(texture::Desc, bool)>,
    /// The depth target's storage, the image level and layer rendered, and the texture's size (kept past ensure_begun, which takes
    /// depth_target; pick.rs).
    depth_at: Option<(usize, u32, u32, (i32, i32))>,
    pub(super) draws: u32,
}

// The context is only used under the backend's lock; its raw pointers point into guest memory and mapped buffers.
unsafe impl Send for Ctx {}

pub struct Ctx {
    dev: std::sync::Arc<Dev>,
    /// Program stages: (code, control section, content hash).
    pub programs: HashMap<usize, Vec<(u64, u64, u64)>>,
    tex: Textures,
    imports: Imports,
    arena: Arena,
    /// Host-cached memory the GPU copies render targets into for the watcher to write back to guest memory.
    readback: Arena,
    stages: HashMap<(u64, u64), Stage>,
    failed_stages: HashSet<(u64, u64)>,
    pipelines: HashMap<u64, (vk::Pipeline, vk::PipelineLayout)>,
    layouts: HashMap<(vk::DescriptorSetLayout, vk::DescriptorSetLayout), vk::PipelineLayout>,
    /// Vertex / geometry / fragment stage combinations: (set layout, pipeline layout, descriptors pushed).
    graphics_layouts: HashMap<((u64, u64), Option<(u64, u64)>, Option<(u64, u64)>), (vk::DescriptorSetLayout, vk::PipelineLayout, bool)>,
    empty_layout: vk::DescriptorSetLayout,
    st: Nvn,
    /// The command buffer being recorded (on vk-record, from `rec_pool`).
    cb: vk::CommandBuffer,
    /// Records the commands on vk-record (record.rs).
    rec: record::Recorder,
    /// The pool of the submit's recorded command buffers (`rec_cbs`): vk-record records into them while the Presentation
    /// thread allocates the texture uploads' from `pool`.
    rec_pool: vk::CommandPool,
    rec_cbs: Vec<vk::CommandBuffer>,
    /// Allocated from `rec_pool` for vk-record to record into next.
    spare_cbs: Vec<vk::CommandBuffer>,
    /// Chunks handed to vk-record to end, with their uploads, to queue once it has (submit_chunk).
    unqueued: std::collections::VecDeque<(smallvec::SmallVec<[vk::CommandBuffer; 2]>, Option<EarlyReports>)>,
    pass: Option<Pass>,
    /// The device was lost: nothing more is submitted.
    lost: bool,
    /// Storage buffers bound as copies (the device could not use guest memory in place): (guest address, copy, length),
    /// copied back once the submit completed.
    writebacks: Vec<(usize, *const u8, usize)>,
    /// Guest memory GPU work writes, in GPU memory while submits use it (shadow.rs).
    pub(super) shadows: super::shadow::Shadows,
    /// Vertex and index data in device memory (vcache.rs).
    vcache: super::vcache::VCache,
    /// Guest memory GPU work of this submit writes (copy and clear destinations, storage buffers): [start, end). A uniform
    /// buffer there is bound in place, so it sees those writes in GPU order (a copy taken while recording would not).
    gpu_dirty: Ranges,
    /// What earlier submits' GPU work writes, until they complete.
    inflight_dirty: Vec<(u64, Ranges)>,
    /// Render-target feedback: a draw sampling an attachment of its own pass reads a copy of it, taken at the first such
    /// draw of a feedback epoch (sampling an attachment inside a Vulkan render pass is undefined). An epoch ends at a
    /// barrier that invalidates textures and at a draw of another program after one that rendered to an attachment
    /// copied in it: games read what the draws before rendered without a barrier between (TotK's shrine floors blend
    /// into the ground drawn just before them). Copies by texture description, with their epoch.
    /// Depth comparison of GPU-drawn colour textures (draw.rs twin_from_colour): when each image was last rendered to
    /// (pass serial), when each depth twin was last copied from its colour image, and the buffer the copy goes through.
    pub(super) pass_serial: u64,
    pub(super) rendered_at: rustc_hash::FxHashMap<vk::Image, u64>,
    pub(super) twin_copied: rustc_hash::FxHashMap<texture::Desc, u64>,
    pub(super) twin_buf: Option<super::device::HostBuffer>,
    fb_snaps: rustc_hash::FxHashMap<texture::Desc, (u64, texture::Image)>,
    fb_epoch: u64,
    /// nvnCommandBufferDrawTexture's shaders and pipelines, once one is drawn.
    draw_texture: Option<draw_texture::Painter>,
    /// The shaders and pipelines of clears of some channels or stencil bits, once there is one.
    masked_clear: Option<masked_clear::Painter>,
    /// The attachments copied in this feedback epoch.
    fb_taken: Vec<vk::Image>,
    /// The program (vertex, fragment code) of the draw that rendered to one of them.
    fb_dirty: Option<(u64, u64)>,
    /// The attachments of the pass a feedback copy ended, until the draw resumes it: the textures the draw binds after
    /// the copy are attachments too (they were bound live, read while being rendered to).
    fb_paused: Vec<vk::Image>,
    /// GPU texture compression: the game renders compressed blocks through an integer view of a block-compressed texture
    /// (one texel per block). Those passes render into an uncompressed proxy, copied into the texture's level when the
    /// pass ends. Proxies by (texture, level, view format); the ones the current pass renders.
    bc_proxies: rustc_hash::FxHashMap<(texture::Desc, u32, vk::Format), texture::Image>,
    bc_pending: Vec<(texture::Desc, u32, vk::Format)>,
    /// Render-target write-back: TotK moves textures with CPU copies (heap compaction) and reads some on the CPU, so
    /// GPU-rendered contents must reach guest memory, as on the Switch where the GPU renders into memory the CPU shares.
    /// Targets not rendered in the previous 4 frames (generated maps, not per-frame targets) are copied back at the
    /// present of the frame that drew them (the Metal backend's writeback_pass waits one more frame for its GPU work;
    /// submits here complete before they return). Last frame each storage was rendered in; this frame's candidates.
    rt_history: HashMap<usize, u64>,
    /// The last two frames each render target (by storage address) was drawn in, the latest first: whether a pass's
    /// targets are drawn every frame (targets_recur).
    rt_frames: HashMap<usize, (u64, u64)>,
    /// The frame rt_frames was last pruned in.
    rt_frames_pruned: u64,
    writeback_rts: Vec<NvnTexture>,
    /// Candidates of presented frames, read by the next submit; that submit's reads (texture, level, copy, bytes) and
    /// the images whose guest bytes it rewrites (settled again once it completed).
    pending_rt_reads: Vec<NvnTexture>,
    rt_reads: Vec<(NvnTexture, u32, usize, usize)>,
    rt_resettle: Vec<texture::Desc>,
    /// Staging memory of the uploads of the submit being recorded.
    staging: Vec<super::device::HostBuffer>,
    default_sampler: vk::Sampler,
    /// Zeros for unbound vertex attributes and resources (never written).
    pub(super) zeros: super::device::HostBuffer,
    /// Repacked vertex streams of this submit, by (guest range, layout, elements).
    pub(super) repacked: rustc_hash::FxHashMap<u64, (vk::Buffer, u64)>,
    /// Texture bindings resolved in this submit: (handle, view type) -> (image, view, sampler).
    pub(super) bindings: rustc_hash::FxHashMap<(u64, vk::ImageViewType, bool, bool), (vk::Image, vk::ImageView, vk::Sampler)>,
    /// Advanced when `bindings` is emptied; the bound texture slots' last resolutions (draw.rs texture_binding) are valid
    /// at the generation they were made in.
    bindings_gen: u64,
    /// What `target` last resolved: image, whether the attachment is all of it, its size.
    last_target: Option<(texture::Desc, bool, (u32, u32))>,
    /// The image level and layer the last target's view is of (pick.rs reads the depth target's texel there).
    last_sub: (u32, u32),
    tex_memo: Box<[[draw::TexMemo; draw::TEX_MEMO]; 6]>,
    /// Bindless textures (vulkan/bindless.rs): the indices given out (made with the first draw), what handles resolved
    /// to across submits (draw.rs bindless_word; slots registered again are dropped when a submit begins: pools change
    /// between submits only), the pool change sequence and samplers generation they are valid at, and the push constant
    /// words of the draw being worked out.
    pub(super) bl: Option<super::bindless::Slots>,
    pub(super) bl_cache: rustc_hash::FxHashMap<(u64, vk::ImageViewType), draw::BlEntry>,
    /// The bl_cache keys of each texture pool slot (bindless_submit drops a re-registered slot's).
    pub(super) bl_by_slot: rustc_hash::FxHashMap<i32, smallvec::SmallVec<[(u64, vk::ImageViewType); 2]>>,
    pub(super) bl_pool_seq: u64,
    pub(super) bl_epoch: u64,
    pub(super) bl_words: [u32; sass2spv::accessor::BINDLESS_PUSH_WORDS as usize],
    pub(super) bl_memo: Box<[draw::BlMemo; sass2spv::accessor::BINDLESS_PUSH_WORDS as usize]>,
    /// Repacked vertex streams kept across submits (draw.rs cached_repack), by (memory, layout).
    pub(super) repack_cache: rustc_hash::FxHashMap<u64, draw::RepackedStream>,
    repack_swept: u64,
    /// Largest index of index ranges scanned in this submit, by (address, count, type, restart index).
    pub(super) max_indices: rustc_hash::FxHashMap<(usize, i32, i32, Option<u32>), u32>,
    /// Vertex streams bound in place or as copies in this submit, by (host address, size).
    pub(super) vb_memo: rustc_hash::FxHashMap<(usize, usize), (vk::Buffer, u64)>,
    /// Images for scaled or converting copies between textures whose images hold another format (copy.rs copy_in_format), by
    /// (NVN format, width, height); kept for reuse.
    pub(super) scale_temps: rustc_hash::FxHashMap<(i32, u32, u32), vk::Image>,
    /// Scratch for the driver constant buffer of a draw (draw.rs driver_cbuf).
    pub(super) driver_scratch: Vec<u8>,
    /// What driver_scratch was built for: (stage, base vertex, base instance, storage_gen, uniform_gen and dispatch size
    /// for compute); and the hash of its first n bytes (n, hash) once taken.
    pub(super) driver_key: Option<(i32, i32, i32, u64, u64, [i32; 3])>,
    /// The dispatch being recorded: its thread group counts (the compute driver constant buffer holds them).
    pub(super) dispatch_size: [i32; 3],
    /// The indirect dispatch being recorded: where its group counts are (copied into the driver buffer when it runs).
    pub(super) dispatch_counts: Option<(vk::Buffer, u64)>,
    pub(super) driver_hash: Option<(usize, u64)>,
    /// Advanced at every storage / uniform buffer binding.
    pub(super) storage_gen: u64,
    pub(super) uniform_gen: u64,
    /// What the command buffer being recorded has bound (draw.rs), so binding the same again is left out.
    pub(super) bound: Bound,
    /// The dynamic state set in the current pass (draw.rs dynamic_state).
    pub(super) dynamic_memo: Option<u64>,
    /// Bumped by commands setting dynamic state; with Ctx::pass_gen and the origin mode, the generation dynamic_state
    /// last set it at.
    dynamic_gen: u64,
    dynamic_seen: Option<(u64, u64, i32)>,
    /// The vertex layout of the bound attribute and stream state, and its hash (draw.rs vertex_layout).
    pub(super) vl_cache: Option<(std::sync::Arc<[draw::VStream]>, u64, u64)>,
    /// Bumped by commands changing the state pipelines are made from, and by each new pass (draw::DrawMemo).
    pipe_gen: u64,
    pass_gen: u64,
    draw_memo: Option<draw::DrawMemo>,
    /// Draw states by (mode, bound state hash, pass formats hash, origin and depth modes), until a program's stages
    /// change (set_program); and the hashes with the generations they were worked out at: (pipe_gen, hash, pass_gen,
    /// hash).
    draw_memos: HashMap<(i32, u64, u64, i32, i32), draw::DrawMemo>,
    /// The draws' states made for the buffer textures they bind (draw::buffer_variant).
    buffer_memos: HashMap<u64, Option<draw::DrawMemo>>,
    /// Buffer views of this submit's buffer textures: (buffer, offset, range, format).
    texel_views: HashMap<(vk::Buffer, u64, u64, vk::Format), vk::BufferView>,
    memo_hashes: (u64, u64, u64, u64),
    /// Support buffers of this submit, by contents (viewport, bound sizes).
    pub(super) supports: rustc_hash::FxHashMap<u64, (vk::Buffer, u64)>,
    /// Restart rewrites of this submit (gpu::restart), by (mode, index type, indices, count, restart, base vertex).
    pub(super) restart_memo: rustc_hash::FxHashMap<(i32, i32, usize, i32, u32, i32), Option<(vk::Buffer, u64, u32)>>,
    /// Uniform buffer copies of this submit by (host address, length copied, size with its zeros): (epoch made, buffer, offset). Good while no write
    /// of this submit's commands since overlapped them (ubo_unchanged).
    pub(super) ubo_copies: rustc_hash::FxHashMap<(usize, usize, usize), (u64, vk::Buffer, u64)>,
    /// Uniform buffer bindings this submit copied, by (guest address, bound size, extent read): (epoch made, host
    /// address, length, (buffer, offset, range, bound size)), good as ubo_copies. Cleared when the submit's commands add
    /// a range they write (it may then be bound in place).
    pub(super) ubo_memo: rustc_hash::FxHashMap<(u64, usize, i32), UboMemo>,
    /// Advanced when `ubo_memo` is emptied; per uniform buffer slot, its last entry (generation, key, value).
    ubo_memo_gen: u64,
    #[allow(clippy::type_complexity)]
    ubo_slot_memo: Box<[[(u64, (u64, usize, i32), UboMemo); draw::UBO_MEMO]; 6]>,
    /// The epoch of the last write by this submit's commands to each 4 KiB block of guest memory (inline uniform
    /// updates, reports), and of the last write at all: a draw copies its uniform buffers again only when a block it
    /// reads was written (TotK interleaves inline updates with its draws).
    ubo_writes: rustc_hash::FxHashMap<usize, u64>,
    ubo_last_write: u64,
    /// Vertex and index data found in the device copies (vcache.rs) in this epoch is used again unchecked; a new one
    /// begins with each submit and when the submit's commands add a range they write.
    pub(super) cached_epoch: u64,
    /// Driver constant buffer copies of this submit, by (contents hash, length).
    pub(super) driver_copies: rustc_hash::FxHashMap<(u64, usize), (vk::Buffer, u64)>,
    pub(super) ubo_epoch: u64,
    /// Two timestamps around each submit's commands: the GPU's own time for it (null if the queue has none); then, when
    /// profiling passes, one at the end of each pass, with a description of the pass; from CLOCK_QUERIES, those of `marks`.
    timestamps: vk::QueryPool,
    timestamps_supported: bool,
    pub(super) profile_passes: bool,
    pass_labels: Vec<String>,
    /// When the GPU ran each command buffer and TIMESTAMP report of this submit (gpu_clock.rs).
    marks: gpu_clock::Marks,
    occl: Occlusion,
    /// The submit's command buffers already handed to the queue (the GPU starts on them while the rest is recorded: an
    /// idle GPU runs at a fraction of its speed), and when the current one began.
    chunks: Vec<vk::CommandBuffer>,
    chunk_start: std::time::Instant,
    /// Index of the command being executed in this submit (in the order they run).
    op_index: u64,
    /// The submit's command lists by handle (nvn::api::walk_command_lists).
    lists: rustc_hash::FxHashMap<u64, std::sync::Arc<crate::nvn::api::RecordedCommandList>>,
    /// Walks them, publishing their commands in the order they run and where the occlusion counters are reset and
    /// reported (decode.rs).
    decoder: decode::Decoder,
    inflight: std::collections::VecDeque<InFlight>,
    /// The command pool of the submit being recorded (one per submit in flight); retired pools' command buffers are freed
    /// on a helper thread (vk-pool-free), which then returns the pools for reuse.
    pool: vk::CommandPool,
    pool_tx: std::sync::mpsc::Sender<Freed>,
    /// Images swept from the texture cache that submits in flight may still use.
    swept_images: Vec<texture::Image>,
    free_pools: std::sync::Arc<std::sync::Mutex<Vec<vk::CommandPool>>>,
    /// Query and descriptor pools of retired submits, for reuse.
    free_occl: Vec<vk::QueryPool>,
    free_timestamps: Vec<vk::QueryPool>,
    /// The look the editor asked for, its query pool, the scissor and viewport set last, and the pick pass's images (pick.rs).
    pick: Option<pick::Pick>,
    pick_pool: vk::QueryPool,
    cur_scissor: vk::Rect2D,
    cur_viewport: vk::Viewport,
    pick_images: Vec<pick::PickImage>,
    /// What the editor outlines (as of the submit), the frame's outline, its images, and the views of the world's depth
    /// it sampled, by frame (outline.rs).
    outline_sel: Option<(Vec<u64>, Vec<u64>)>,
    outline: Option<outline::OutlineFrame>,
    outline_images: Vec<outline::OutlineImage>,
    outline_world_views: Vec<(u64, vk::ImageView)>,
    warned: HashSet<String>,
    /// The pipeline cache (stage_cache.rs; made at the first pipeline), and pipelines created since it was last saved.
    pipeline_cache: Option<vk::PipelineCache>,
    /// Pipelines created at the last save, and its frame.
    saved_pipelines: u64,
    pipeline_cache_saved: u64,
    /// Window output (vulkan/window.rs), made at the first present when the display has a layer.
    window: Option<super::window::Window>,
    window_tried: bool,
    /// --frame-history: the kept presented frames.
    history: Option<super::history::History>,
    /// Frames still to record for a capture asked without --frame-history (keep_history).
    history_ahead: usize,
    /// The frame after a capture's request, pass by pass (vulkan/pass_dump.rs).
    pass_dump: Option<super::pass_dump::PassDump>,
    /// Commands warned about as not implemented (by name, by kind).
    unimplemented: HashSet<&'static str>,
    unimplemented_kinds: HashSet<std::mem::Discriminant<Cmd>>,
}

unsafe fn dev_sampler(dev: &Dev) -> vk::Sampler {
    dev.device.create_sampler(&vk::SamplerCreateInfo::default(), None).unwrap_or(vk::Sampler::null())
}

/// Writes a report (NVNcounterData: value, timestamp in ns) when the command is recorded: what follows in the stream
/// (conditional rendering, uniform copies) sees it in order. Submits complete before they return, so the guest cannot
/// observe it earlier than the GPU's own write.
pub(super) unsafe fn write_report(addr: u64, value: u64, time: u64) {
    let a = crate::nvn::api::translate_virtual(addr as usize);
    if a < 0x10000 {
        return;
    }
    super::guard::note_write(a, 16);
    let mut report = [0u8; 16];
    report[..8].copy_from_slice(&value.to_le_bytes());
    report[8..].copy_from_slice(&time.to_le_bytes());
    crate::gpu::report_guard::engine_write(a, &report);
}

/// A report at guest `addr` is about to be written, beginning uniform epoch `epoch` (record::overwriting).
/// The host address a report at `addr` writes (16 bytes; 0 if none).
unsafe fn report_overwriting(epoch: u64, addr: u64) -> usize {
    let a = crate::nvn::api::translate_virtual(addr as usize);
    if a >= 0x10000 {
        record::overwriting(epoch, a, crate::gpu::report_guard::engine_ptr(a) as *const u8, 16);
        return a;
    }
    0
}

/// A uniform buffer memo entry (Ctx::ubo_memo): epoch made, host address, length, binding.
pub(super) type UboMemo = (u64, usize, usize, Option<(vk::Buffer, u64, u64, usize)>);

/// What a command buffer has bound: the graphics pipeline, the vertex buffers (NVN's 16 streams and
/// pipelines::ZERO_STREAM) and the index buffer (descriptor sets: vk-record, record::Sets). The driver charges as much
/// for binding the same again as for a change, and consecutive draws mostly use the same pipeline and many the same
/// buffers.
#[derive(Default)]
pub(super) struct Bound {
    pub(super) pipeline: vk::Pipeline,
    pub(super) vertex: [(vk::Buffer, u64, u64); pipelines::ZERO_STREAM as usize + 1],
    pub(super) index: Option<(vk::Buffer, u64, vk::IndexType)>,
    /// Bindless textures: the global set, and the push constant words.
    pub(super) global: bool,
    pub(super) words: Option<[u32; sass2spv::accessor::BINDLESS_PUSH_WORDS as usize]>,
}

/// Disjoint address ranges [start, end), merged as they are added.
#[derive(Default)]
pub(super) struct Ranges(std::collections::BTreeMap<usize, usize>);

impl Ranges {
    pub(super) fn add(&mut self, a: usize, b: usize) {
        if a >= b {
            return;
        }
        let (mut lo, mut hi) = (a, b);
        if let Some((&s, &e)) = self.0.range(..=lo).next_back() {
            if e >= lo {
                if e >= hi {
                    return;
                }
                lo = s;
            }
        }
        while let Some((&s, &e)) = self.0.range(lo..=hi).next() {
            self.0.remove(&s);
            hi = hi.max(e);
        }
        self.0.insert(lo, hi);
    }

    fn list(&self) -> Vec<(usize, usize)> {
        self.0.iter().map(|(&a, &b)| (a, b)).collect()
    }

    pub(super) fn covers(&self, a: usize, b: usize) -> bool {
        self.0.range(..=a).next_back().is_some_and(|(_, &e)| e >= b)
    }

    pub(super) fn overlaps(&self, a: usize, b: usize) -> bool {
        if self.0.is_empty() {
            return false;
        }
        self.0.range(..b).next_back().is_some_and(|(_, &e)| e > a)
    }
}

/// The graphics stages a program bind changes. A program bound with no stages named still brings all it has.
fn bound_stages(program: usize, stages: i32) -> i32 {
    match stages {
        0 if program != 0 => 0x1F,
        _ => stages & 0x1F,
    }
}

impl Ctx {
    /// Program `program`'s stages: (code, control section, content hash). Draw states worked out with other stages for
    /// it are dropped.
    pub(super) fn set_program(&mut self, program: usize, stages: Vec<(u64, u64, u64)>) {
        if self.programs.get(&program) != Some(&stages) {
            self.programs.insert(program, stages);
            self.draw_memo = None;
            self.draw_memos.clear();
        }
    }

    /// Whether GPU work of this submit, or of earlier ones still running, writes guest memory [a, b).
    pub(super) fn gpu_writes(&self, a: usize, b: usize) -> bool {
        gpu_writes(&self.gpu_dirty, &self.inflight_dirty, a, b)
    }

    /// Whether GPU work should read guest memory [a, a + len) from a copy taken now rather than in place. With the early
    /// fence the game writes the next frame's data as soon as its frame wait returns, while this submit may still run,
    /// and the write guard cannot hold imported memory (pages under a live import stay writable: dirty_track::imported).
    /// So data only the CPU writes is copied, as a full frame wait would have it; data still-running GPU work writes is
    /// read in place, after those writes in queue order. (Mario Kart 8 Deluxe's text read from storage buffers in place
    /// drew the next label's glyphs for a frame or two after each change.)
    pub(super) fn ram_snapshot(&self, a: usize, len: usize) -> bool {
        super::guard::enabled() && !self.gpu_writes(a, a + len)
    }

    /// The shadow of guest memory [a, a + len) (shadow.rs) for GPU work that writes it (`write`) or reads what GPU work
    /// wrote there; None where it cannot have one (guest memory is bound instead).
    pub(super) unsafe fn shadow(&mut self, a: usize, len: usize, write: bool) -> Option<(vk::Buffer, u64)> {
        let done = super::inflight::completed();
        if !write && !self.shadows.shadowed(a, len, done) {
            return None;
        }
        self.shadow_slot(a, len, write)
    }

    /// The shadow slot of [a, a + len) whether or not GPU work writes it (memory a host binding cannot start at is bound
    /// through a copy at an aligned offset); written back after the submit only when `write`.
    pub(super) unsafe fn shadow_slot(&mut self, a: usize, len: usize, write: bool) -> Option<(vk::Buffer, u64)> {
        let done = super::inflight::completed();
        let serial = super::guard::RECORDING.load(std::sync::atomic::Ordering::Relaxed);
        let (dev, tex) = (&self.dev, &mut self.tex);
        let r = self.shadows.get(dev, a, len, write, serial, done, &mut |src, src_off, dst, dst_off, n| {
            tex.record_copy(dev, src, src_off, dst, dst_off, n)
        });
        if !self.shadows.pending.is_empty() {
            let copies = std::mem::take(&mut self.shadows.pending);
            self.end_pass();
            self.barrier();
            for (src, src_off, dst, dst_off, n) in copies {
                let region = vk::BufferCopy { src_offset: src_off, dst_offset: dst_off, size: n };
                self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer(cb, src, dst, &[region]));
            }
            self.barrier();
        }
        r
    }

    /// The device copy of vertex or index data at guest [a, a + len) (vcache.rs); None for memory GPU work writes (its
    /// shadow or guest memory is bound) or where it is not cached.
    pub(super) unsafe fn cached(&mut self, a: usize, len: usize) -> Option<(vk::Buffer, u64)> {
        let serial = super::guard::RECORDING.load(std::sync::atomic::Ordering::Relaxed);
        let frame = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed);
        let (dev, tex, arena) = (&self.dev, &mut self.tex, &mut self.arena);
        let (dirty, inflight) = (&self.gpu_dirty, &self.inflight_dirty);
        // Checked once per submit while nothing this submit's commands write is added (cached_epoch).
        self.vcache.get(dev, a, len, serial, frame, self.cached_epoch, &|a, b| gpu_writes(dirty, inflight, a, b), &mut |dst, dst_off, src, n| {
            let Some((b, o, p)) = arena.alloc(dev, n) else { return false };
            crate::gpu::report_guard::engine_copy(std::slice::from_raw_parts_mut(p, n), src);
            tex.record_copy(dev, b, o, dst, dst_off, n as u64);
            true
        })
    }

    /// This submit's commands wrote host memory [a, a+len) at the current uniform epoch.
    pub(super) fn ubo_wrote(&mut self, a: usize, len: usize) {
        if a == 0 || len == 0 {
            return;
        }
        for block in a >> 12..=(a + len - 1) >> 12 {
            self.ubo_writes.insert(block, self.ubo_epoch);
        }
        self.ubo_last_write = self.ubo_epoch;
    }

    /// Whether no write of this submit's commands touched host memory [a, a+len) since uniform epoch `made` (a copy made
    /// then holds what a copy now would).
    pub(super) fn ubo_unchanged(&self, a: usize, len: usize, made: u64) -> bool {
        if made >= self.ubo_last_write || len == 0 {
            return true;
        }
        (a >> 12..=(a + len - 1) >> 12).all(|block| self.ubo_writes.get(&block).is_none_or(|&e| e <= made))
    }

    /// Guest memory [a, b) is written by this submit's commands: what was checked against it is checked again.
    pub(super) fn gpu_write_added(&mut self, a: usize, b: usize) {
        // Draws binding the same storage buffer add it again and again: only new ranges change anything.
        if !self.gpu_dirty.covers(a, b) {
            self.gpu_dirty.add(a, b);
            self.ubo_memo.clear();
            self.ubo_memo_gen += 1;
            self.cached_epoch += 1;
        }
    }
}

/// Whether GPU work of this submit (`dirty`), or of earlier ones still running (`inflight`), writes guest memory [a, b).
fn gpu_writes(dirty: &Ranges, inflight: &[(u64, Ranges)], a: usize, b: usize) -> bool {
    if dirty.overlaps(a, b) {
        return true;
    }
    if inflight.iter().all(|(_, r)| r.0.is_empty()) {
        return false;
    }
    let done = super::inflight::completed();
    inflight.iter().any(|(s, r)| *s > done && r.overlaps(a, b))
}

/// Pass-end timestamps per submit when profiling passes.
const PASS_TIMESTAMPS: u32 = 1000;
/// The first of a submit's gpu_clock queries in its timestamp pool.
pub(super) const CLOCK_QUERIES: u32 = 2 + PASS_TIMESTAMPS;

/// --split-ms=T (default 1, 0 = one command buffer per submit): the command buffer is handed to the queue between
/// passes once T ms were spent recording it. A tuning number: it trades submit overhead against how early the GPU can
/// start; the commands, their order and the results are the same either way.
fn chunk() -> Option<std::time::Duration> {
    static T: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let ms = *T.get_or_init(|| crate::settings::get().graphics.split_ms);
    (ms > 0.0).then(|| std::time::Duration::from_secs_f64(ms / 1e3))
}

/// Size of the zero buffer.
const ZEROS: u64 = 4096;

/// Occlusion queries (SAMPLES_PASSED counters). Each stretch of a render pass gets its own Vulkan query (one cannot span
/// passes); a report sums those since the counter's last reset and is written to guest memory once its submit completed,
/// as the GPU would. Conditional rendering on a report still pending in the submit being recorded renders (its value is
/// not known yet; the Metal backend and Ryujinx do the same).
pub(super) struct Occlusion {
    pool: vk::QueryPool,
    /// Queries of this submit: next free, the one running in the current pass.
    next: u32,
    active: Option<u32>,
    /// This submit's query ends, resets and reports in order (the watcher sums them, inflight::Occl), and its report
    /// addresses.
    events: Vec<super::inflight::Occl>,
    reports: Vec<u64>,
    precise: bool,
}

impl Occlusion {
    const QUERIES: u32 = 8192;

    fn new(dev: &Dev) -> Occlusion {
        let pool = Self::new_pool(dev);
        Occlusion {
            pool,
            next: 0,
            active: None,
            events: Vec::new(),
            reports: Vec::new(),
            precise: dev.precise_occlusion,
        }
    }

    fn new_pool(dev: &Dev) -> vk::QueryPool {
        unsafe {
            dev.device
                .create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::OCCLUSION).query_count(Self::QUERIES), None)
                .unwrap_or(vk::QueryPool::null())
        }
    }
}

/// Reports written when the chunk holding them completed, not the whole submit: the page guard (gpu::report_guard) holds
/// the game's reader until they are written, and the Switch's GPU has run the culling pass by the time it reads.
struct EarlyReports {
    pool: vk::QueryPool,
    /// Queries below this have ended by the end of the chunk.
    queries: u32,
    events: Vec<super::inflight::Occl>,
}

/// What the helper thread frees (vk-pool-free): the driver takes milliseconds over many.
enum Freed {
    Commands(vk::CommandPool, Vec<vk::CommandBuffer>),
    Images(Vec<texture::Image>),
}

/// A submit the GPU may still be running, with what it uses: freed once its serial completed (inflight.rs).
struct InFlight {
    serial: u64,
    pool: vk::CommandPool,
    cbs: Vec<vk::CommandBuffer>,
    rec_pool: vk::CommandPool,
    rec_cbs: Vec<vk::CommandBuffer>,
    desc_pools: Vec<vk::DescriptorPool>,
    chunks: Vec<super::device::HostBuffer>,
    readback_chunks: Vec<super::device::HostBuffer>,
    occl_pool: vk::QueryPool,
    timestamps: vk::QueryPool,
    imports: Vec<(vk::Buffer, vk::DeviceMemory, usize, usize)>,
    images: Vec<texture::Image>,
    texel_views: Vec<vk::BufferView>,
    /// Occlusion report addresses, written by the watcher.
    reports: Vec<u64>,
    /// Images whose guest bytes the watcher rewrote (render-target write-back).
    resettle: Vec<texture::Desc>,
    /// Staging memory of its uploads.
    staging: Vec<super::device::HostBuffer>,
}

pub(super) fn hash_of<T: Hash>(v: &T) -> u64 {
    hash(v)
}

fn hash<T: Hash>(v: &T) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    v.hash(&mut h);
    h.finish()
}

fn attr_type_code(t: AttributeType) -> u8 {
    match t {
        AttributeType::Float => 0,
        AttributeType::Sint => 1,
        AttributeType::Uint => 2,
        AttributeType::Sscaled => 3,
        AttributeType::Uscaled => 4,
    }
}

impl Ctx {
    pub fn new(dev: Dev) -> Result<Ctx, String> {
        let default_sampler = unsafe { dev_sampler(&dev) };
        let occl = Occlusion::new(&dev);
        let timestamps_supported = dev.limits.timestamp_compute_and_graphics != 0;
        let timestamps = unsafe { new_timestamp_pool(&dev, timestamps_supported) };
        super::inflight::start(dev.device.clone(), dev.limits.timestamp_period, dev.gpu_clock);
        let free_pools: std::sync::Arc<std::sync::Mutex<Vec<vk::CommandPool>>> = Default::default();
        let (pool_tx, pool_rx) = std::sync::mpsc::channel::<Freed>();
        {
            let device = dev.device.clone();
            let free = free_pools.clone();
            std::thread::Builder::new()
                .name("vk-pool-free".into())
                .spawn(move || {
                    while let Ok(freed) = pool_rx.recv() {
                        let (pool, cbs) = match freed {
                            Freed::Commands(pool, cbs) => (pool, cbs),
                            Freed::Images(images) => {
                                images.into_iter().for_each(|i| unsafe { i.destroy(&device) });
                                continue;
                            }
                        };
                        // A count of 0 is invalid usage.
                        if !cbs.is_empty() {
                            unsafe { device.free_command_buffers(pool, &cbs) };
                        }
                        free.lock().unwrap().push(pool);
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        let zeros = unsafe {
            let usage = vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::VERTEX_BUFFER;
            let b = dev.host_buffer(ZEROS, usage)?;
            std::ptr::write_bytes(b.ptr, 0, ZEROS as usize);
            b
        };
        // Vertex formats the device cannot fetch (their attributes would read garbage).
        let missing: Vec<u32> = (1..=120)
            .filter(|&f| {
                crate::gpu::packed_vertex::packed_integers(f).is_none() && format::vertex(f).is_some_and(|(vf, _)| unsafe {
                    !dev.instance.get_physical_device_format_properties(dev.pdev, vf).buffer_features.contains(vk::FormatFeatureFlags::VERTEX_BUFFER)
                })
            })
            .collect();
        if !missing.is_empty() {
            println!("[vulkan] vertex formats the device cannot fetch (NVN formats): {missing:?}");
        }
        let align = dev
            .limits
            .min_uniform_buffer_offset_alignment
            .max(dev.limits.min_storage_buffer_offset_alignment)
            .max(256);
        let empty_layout = unsafe {
            dev.device
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default(), None)
                .map_err(|e| e.to_string())?
        };
        let dev = std::sync::Arc::new(dev);
        Ok(Ctx {
            rec: record::Recorder::new(dev.clone())?,
            dev,
            programs: Default::default(),
            tex: Textures::default(),
            imports: Imports::default(),
            arena: Arena { chunks: Vec::new(), free: Vec::new(), cur: 0, used: 0, align, cached: false },
            readback: Arena { chunks: Vec::new(), free: Vec::new(), cur: 0, used: 0, align, cached: true },
            stages: Default::default(),
            failed_stages: Default::default(),
            pipelines: Default::default(),
            layouts: Default::default(),
            graphics_layouts: Default::default(),
            empty_layout,
            st: Nvn {
                depth_range: (0.0, 1.0),
                stencil: [[0, 0], [0xFF, 0xFF], [0xFF, 0xFF]],
                point_size: 1.0,
                line_width: 1.0,
                alpha_ref: 0.0,
                sample_mask: u32::MAX,
                // Logic operation COPY, alpha test ALWAYS (the colour state objects' defaults).
                color_state: 3 << 8 | 8 << 13,
                ..Default::default()
            },
            cb: vk::CommandBuffer::null(),
            rec_pool: vk::CommandPool::null(),
            rec_cbs: Vec::new(),
            spare_cbs: Vec::new(),
            unqueued: Default::default(),
            pass: None,
            lost: false,
            writebacks: Vec::new(),
            shadows: Default::default(),
            vcache: Default::default(),
            gpu_dirty: Ranges::default(),
            inflight_dirty: Vec::new(),
            pass_serial: 0,
            rendered_at: Default::default(),
            twin_copied: Default::default(),
            twin_buf: None,
            fb_snaps: Default::default(),
            fb_taken: Vec::new(),
            draw_texture: None,
            masked_clear: None,
            fb_dirty: None,
            fb_paused: Vec::new(),
            bc_proxies: Default::default(),
            bc_pending: Vec::new(),
            rt_history: Default::default(),
            rt_frames: Default::default(),
            rt_frames_pruned: 0,
            writeback_rts: Vec::new(),
            pending_rt_reads: Vec::new(),
            rt_reads: Vec::new(),
            rt_resettle: Vec::new(),
            staging: Vec::new(),
            fb_epoch: 1,
            default_sampler,
            zeros,
            repacked: Default::default(),
            bindings: Default::default(),
            bindings_gen: 1,
            last_target: None,
            last_sub: (0, 0),
            ubo_memo_gen: 1,
            ubo_slot_memo: Box::new([[(0, (0, 0, 0), (0, 0, 0, None)); draw::UBO_MEMO]; 6]),
            tex_memo: Box::new([[Default::default(); draw::TEX_MEMO]; 6]),
            bl: None,
            bl_cache: Default::default(),
            bl_by_slot: Default::default(),
            bl_pool_seq: 0,
            bl_epoch: 0,
            bl_words: [0; sass2spv::accessor::BINDLESS_PUSH_WORDS as usize],
            bl_memo: Box::new([Default::default(); sass2spv::accessor::BINDLESS_PUSH_WORDS as usize]),
            max_indices: Default::default(),
            vb_memo: Default::default(),
            scale_temps: Default::default(),
            driver_scratch: Vec::new(),
            driver_key: None,
            dispatch_size: [0; 3],
            dispatch_counts: None,
            driver_hash: None,
            storage_gen: 0,
            uniform_gen: 0,
            bound: Bound::default(),
            dynamic_memo: None,
            dynamic_gen: 0,
            dynamic_seen: None,
            vl_cache: None,
            pipe_gen: 0,
            pass_gen: 0,
            draw_memo: None,
            draw_memos: HashMap::default(),
            buffer_memos: HashMap::default(),
            texel_views: HashMap::default(),
            memo_hashes: (u64::MAX, 0, u64::MAX, 0),
            repack_cache: Default::default(),
            repack_swept: 0,
            supports: Default::default(),
            restart_memo: Default::default(),
            ubo_copies: Default::default(),
            ubo_memo: Default::default(),
            ubo_writes: Default::default(),
            ubo_last_write: 0,
            driver_copies: Default::default(),
            cached_epoch: 1,
            ubo_epoch: 0,
            timestamps,
            timestamps_supported,
            profile_passes: false,
            pass_labels: Vec::new(),
            marks: Default::default(),
            occl,
            chunks: Vec::new(),
            chunk_start: std::time::Instant::now(),
            op_index: 0,
            lists: Default::default(),
            decoder: decode::Decoder::new()?,
            inflight: Default::default(),
            pool: vk::CommandPool::null(),
            pool_tx,
            swept_images: Vec::new(),
            free_pools,
            free_occl: Vec::new(),
            free_timestamps: Vec::new(),
            pick: None,
            pick_pool: vk::QueryPool::null(),
            cur_scissor: vk::Rect2D::default(),
            cur_viewport: vk::Viewport::default(),
            pick_images: Vec::new(),
            outline_sel: None,
            outline: None,
            outline_images: Vec::new(),
            outline_world_views: Vec::new(),
            warned: Default::default(),
            unimplemented: Default::default(),
            pipeline_cache: None,
            saved_pipelines: 0,
            pipeline_cache_saved: 0,
            window: None,
            window_tried: false,
            history: None,
            history_ahead: 0,
            pass_dump: None,
            unimplemented_kinds: Default::default(),
        })
    }

    fn warn(&mut self, what: impl Into<String>) {
        let w = what.into();
        if self.warned.insert(w.clone()) {
            println!("[vulkan] {w}");
        }
    }

    /// Records and queues a submit with `serial` (inflight.rs completes it). `fetched`: the lists it reaches, by handle
    /// (nvn::api::walk_command_lists), taken; with `resolve`, the roots only (vk-decode fetches the rest). False when
    /// nothing was recorded (no device any more, or no command buffers): its reports are never written.
    #[must_use]
    pub unsafe fn submit(&mut self, lists: &[u64], serial: u64, fetched: &mut rustc_hash::FxHashMap<u64, std::sync::Arc<crate::nvn::api::RecordedCommandList>>, resolve: bool) -> bool {
        crate::gpu::history::journal_fmt(format_args!("submit {} lists serial {serial}", lists.len()));
        // Emptied when the previous submit ended.
        std::mem::swap(&mut self.lists, fetched);
        // vk-decode walks the lists while the submit is set up here: fetching what the roots call first (thousands of
        // lists in TotK, under the list lock) would delay the first command it publishes, and this thread would wait.
        self.decoder.start(lists, &self.lists, resolve);
        let empty = |serial| super::inflight::Done {
            serial,
            fence: vk::Fence::null(),
            occl_pool: vk::QueryPool::null(),
            queries: 0,
            occl: Vec::new(),
            writebacks: Vec::new(),
            timestamps: vk::QueryPool::null(),
            pass_labels: Vec::new(),
            clock: Vec::new(),
            rt_writebacks: Vec::new(),
        };
        self.retire();
        if self.lost || super::inflight::LOST.load(std::sync::atomic::Ordering::Acquire) {
            self.lost = true;
            self.decoder.finish();
            super::inflight::watch(empty(serial));
            return false;
        }
        // At most a few submits ahead of the GPU.
        while self.inflight.len() >= 3 {
            let oldest = self.inflight.front().map_or(0, |f| f.serial);
            super::inflight::wait(oldest, u64::MAX);
            self.retire();
        }
        let (Some(pool), Some(rec_pool)) = (self.command_pool(), self.command_pool()) else {
            self.decoder.finish();
            super::inflight::watch(empty(serial));
            return false;
        };
        (self.pool, self.rec_pool) = (pool, rec_pool);
        self.spare_cbs.clear();
        self.alloc_cbs();
        let Some(cb) = self.next_cb() else {
            self.decoder.finish();
            super::inflight::watch(empty(serial));
            return false;
        };
        self.bound = Bound::default();
        self.imports.drop_released();
        self.rec.op(record::Op::Submit);
        self.tex.begin_batch(self.pool);
        super::guard::RECORDING.store(serial, std::sync::atomic::Ordering::Relaxed);
        record::clear_overwritten();
        self.tex.begin_submit();
        self.bindless_submit();
        let gone = self.tex.sweep();
        self.forget_images(&gone);
        self.swept_images.extend(gone);
        self.occl.pool = self.free_occl.pop().unwrap_or_else(|| Occlusion::new_pool(&self.dev));
        if self.timestamps_supported {
            self.timestamps = self.free_timestamps.pop().unwrap_or_else(|| new_timestamp_pool(&self.dev, true));
        }
        self.rec.op(record::Op::Begin(cb));
        if self.occl.pool != vk::QueryPool::null() {
            let pool = self.occl.pool;
            self.rec.cmd(move |d, cb| d.device.cmd_reset_query_pool(cb, pool, 0, Occlusion::QUERIES));
        }
        self.pick_submit_begin();
        self.outline_submit_begin();
        if self.timestamps != vk::QueryPool::null() {
            let (pool, n) = (self.timestamps, 2 + if self.profile_passes { PASS_TIMESTAMPS } else { 0 });
            self.rec.cmd(move |d, cb| {
                d.device.cmd_reset_query_pool(cb, pool, 0, n);
                d.device.cmd_reset_query_pool(cb, pool, CLOCK_QUERIES, gpu_clock::QUERIES);
                d.device.cmd_write_timestamp(cb, vk::PipelineStageFlags::TOP_OF_PIPE, pool, 0);
            });
            self.pass_labels.clear();
        }
        self.marks.begin_submit(self.timestamps != vk::QueryPool::null() && self.dev.gpu_clock.is_some());
        self.mark_begin();
        self.record_rt_reads();
        let t0 = std::time::Instant::now();
        self.chunk_start = t0;
        self.op_index = 0;
        // The lists are walked on vk-decode (decode.rs) while their commands run here.
        while let Some(e) = self.decoder.next() {
            let op = &*e.op;
            match &op.typed {
                Some(c) => {
                    self.checkpoint_each(op.name, [self.op_index, e.list, 0, 0]);
                    self.st.list_recorded = e.recorded;
                    self.exec(c)
                }
                None => {
                    let name = op.name;
                    if self.unimplemented.insert(name) {
                        self.warn(format!("{name} is not implemented"));
                    }
                }
            }
            self.op_index += 1;
        }
        self.decoder.finish();
        self.end_pass();
        if let Some(q) = self.occl.active.take() {
            let pool = self.occl.pool;
            self.rec.cmd(move |d, cb| d.device.cmd_end_query(cb, pool, q));
            self.occl.events.push(super::inflight::Occl::Query(q));
        }
        if self.timestamps != vk::QueryPool::null() {
            let pool = self.timestamps;
            self.rec.cmd(move |d, cb| d.device.cmd_write_timestamp(cb, vk::PipelineStageFlags::BOTTOM_OF_PIPE, pool, 1));
        }
        // The linear render targets this submit drew (note_rendered): copied back as it ends.
        self.record_rt_reads();
        // On discrete GPUs written shadow slots are copied into host-cached memory for the watcher to write back: they
        // are in the BAR window, which the CPU reads at a few MB/s. With unified memory the watcher reads the slots.
        let slots = self.shadows.end_submit(serial);
        let discrete = self.dev.discrete;
        if discrete && !slots.is_empty() {
            self.barrier();
        }
        for (addr, buf, off, len, slot) in slots {
            if !discrete {
                self.writebacks.push((addr, slot, len));
                continue;
            }
            let Some((rb, rb_off, p)) = self.readback.alloc(&self.dev, len) else { continue };
            let region = vk::BufferCopy { src_offset: off, dst_offset: rb_off, size: len as u64 };
            self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer(cb, buf, rb, &[region]));
            self.writebacks.push((addr, p as *const u8, len));
        }
        if discrete {
            self.barrier();
        }
        self.mark_end();
        // The chunks first, then this.
        self.rec.end_async();
        self.queue_chunks(true);
        self.rec.wait_ended();
        let d = &self.dev.device;
        let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).unwrap_or(vk::Fence::null());
        let cbs = self.with_uploads(self.cb);
        self.tex.end_batch();
        if let Some(s) = self.bl.as_mut() {
            s.flush(&self.dev);
        }
        let d = &self.dev.device;
        if let Err(e) = d.queue_submit(self.dev.queue, &[vk::SubmitInfo::default().command_buffers(&cbs)], fence) {
            let frame = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed);
            println!("[vulkan] submit of {} lists at presented frame {frame}: vkQueueSubmit: {e}; no more GPU work", lists.len());
            super::device::report_lost("vkQueueSubmit");
            // For the watcher too: nothing this submit would have written is written back.
            super::inflight::LOST.store(true, std::sync::atomic::Ordering::Release);
            self.lost = true;
        }
        super::SUBMITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        super::count_for_overlay(&super::OVERLAY_SUBMITS);
        let record = t0.elapsed().as_nanos() as u64;
        super::RECORD_NS.fetch_add(record, std::sync::atomic::Ordering::Relaxed);
        super::LAST_RECORD_NS.store(record, std::sync::atomic::Ordering::Relaxed);
        super::hitch_add(super::HITCH_RECORD_NS, record);
        super::LAST_WAIT_NS.store(0, std::sync::atomic::Ordering::Relaxed);
        let mut all = std::mem::take(&mut self.chunks);
        all.extend_from_slice(&cbs);
        let rec_cbs = std::mem::take(&mut self.rec_cbs);
        all.retain(|c| !rec_cbs.contains(c));
        let cbs = all;
        self.cb = vk::CommandBuffer::null();
        let occl_pool = std::mem::replace(&mut self.occl.pool, vk::QueryPool::null());
        let timestamps = std::mem::replace(&mut self.timestamps, vk::QueryPool::null());
        let reports = std::mem::take(&mut self.occl.reports);
        let mut writes = self.gpu_dirty.list();
        for (t, ..) in &self.rt_reads {
            let len = crate::nvn::layout::compute_layout(&super::texture::Desc::of(t).params).total as usize;
            writes.push((t.storage, t.storage + len));
        }
        super::guard::submit_writes(serial, writes);
        super::inflight::watch(super::inflight::Done {
            serial,
            fence: if self.lost { vk::Fence::null() } else { fence },
            occl_pool,
            queries: self.occl.next,
            occl: std::mem::take(&mut self.occl.events),
            writebacks: std::mem::take(&mut self.writebacks)
                .into_iter()
                .map(|(a, p, n)| (a, p as usize, n))
                .collect(),
            timestamps,
            pass_labels: if self.profile_passes { std::mem::take(&mut self.pass_labels) } else { Vec::new() },
            clock: self.marks.take(),
            rt_writebacks: std::mem::take(&mut self.rt_reads),
        });
        if self.lost && fence != vk::Fence::null() {
            self.dev.device.destroy_fence(fence, None);
        }
        self.occl.next = 0;
        self.inflight.push_back(InFlight {
            serial,
            pool: self.pool,
            cbs,
            rec_pool: self.rec_pool,
            rec_cbs,
            desc_pools: self.rec.used_pools(),
            chunks: self.arena.take_used(),
            readback_chunks: self.readback.take_used(),
            occl_pool,
            timestamps,
            imports: std::mem::take(&mut self.imports.retired),
            images: std::mem::take(&mut self.swept_images),
            texel_views: std::mem::take(&mut self.texel_views).into_values().collect(),
            reports,
            resettle: std::mem::take(&mut self.rt_resettle),
            staging: std::mem::take(&mut self.staging),
        });
        let done = super::inflight::completed();
        self.inflight_dirty.retain(|(s, _)| *s > done);
        self.inflight_dirty.push((serial, std::mem::take(&mut self.gpu_dirty)));
        // Guest memory under GPU-written images is CPU memory: what it holds now is what later CPU writes change.
        self.tex.settle();
        if crate::settings::get().log.verify_tex {
            self.tex.verify();
        }
        self.repacked.clear();
        self.bindings.clear();
        self.bindings_gen += 1;
        self.max_indices.clear();
        self.lists.clear();
        self.vb_memo.clear();
        self.supports.clear();
        self.restart_memo.clear();
        self.ubo_copies.clear();
        self.ubo_writes.clear();
        self.ubo_last_write = 0;
        self.ubo_memo.clear();
        self.ubo_memo_gen += 1;
        self.driver_copies.clear();
        self.cached_epoch += 1;
        true
    }

    /// The pipeline cache.
    pub(super) unsafe fn pipeline_cache(&mut self) -> vk::PipelineCache {
        *self.pipeline_cache.get_or_insert_with(|| super::stage_cache::open_pipeline_cache(&self.dev))
    }

    /// Frees what completed submits used.
    unsafe fn retire(&mut self) {
        // The pipeline cache to disk now and then (the process has no clean exit to save it at).
        let frame = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed);
        let total = super::PIPELINES_TOTAL.load(std::sync::atomic::Ordering::Relaxed);
        if total > self.saved_pipelines && frame >= self.pipeline_cache_saved + 1800 {
            // On a thread of its own: copying the cache out of the driver and writing it takes tens of milliseconds, a
            // hitch on this thread, which records every frame. A pipeline cache is internally synchronized (not created EXTERNALLY_SYNCHRONIZED), so pipelines may be made meanwhile; one
            // save at a time.
            static SAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if let Some(c) = self.pipeline_cache {
                if !SAVING.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    let dev = self.dev.clone();
                    let spawned = std::thread::Builder::new().name("vk-cache-save".into()).spawn(move || {
                        super::stage_cache::save_pipeline_cache(&dev, c);
                        SAVING.store(false, std::sync::atomic::Ordering::Release);
                    });
                    if spawned.is_err() {
                        SAVING.store(false, std::sync::atomic::Ordering::Release);
                    }
                }
            }
            self.saved_pipelines = total;
            self.pipeline_cache_saved = frame;
        }
        // Repacked streams no draw used for 600 frames (no submit in flight reads them).
        let frame = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed);
        if frame >= self.repack_swept + 600 {
            self.repack_swept = frame;
            let dev = &self.dev;
            self.repack_cache.retain(|_, e| {
                let keep = e.used + 600 > frame;
                if !keep {
                    dev.free_host_buffer(&e.buf);
                }
                keep
            });
        }
        let done = super::inflight::completed();
        self.shadows.collect(done);
        self.vcache.collect(done, super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed));
        while self.inflight.front().is_some_and(|f| f.serial <= done) {
            let f = self.inflight.pop_front().unwrap();
            let d = &self.dev.device;
            // Freeing MoltenVK command buffers releases every recorded command: done on another thread.
            let _ = self.pool_tx.send(Freed::Commands(f.pool, f.cbs));
            let _ = self.pool_tx.send(Freed::Commands(f.rec_pool, f.rec_cbs));
            if !f.images.is_empty() {
                if let Some(slots) = &mut self.bl {
                    f.images.iter().flat_map(|i| i.views()).for_each(|v| slots.forget(v));
                }
                let _ = self.pool_tx.send(Freed::Images(f.images));
            }
            for v in f.texel_views {
                d.destroy_buffer_view(v, None);
            }
            for p in f.desc_pools {
                if d.reset_descriptor_pool(p, vk::DescriptorPoolResetFlags::empty()).is_ok() {
                    self.rec.give_pool(p);
                } else {
                    d.destroy_descriptor_pool(p, None);
                }
            }
            self.arena.give_back(&self.dev, f.chunks);
            self.readback.give_back(&self.dev, f.readback_chunks);
            if f.occl_pool != vk::QueryPool::null() {
                self.free_occl.push(f.occl_pool);
            }
            if f.timestamps != vk::QueryPool::null() {
                self.free_timestamps.push(f.timestamps);
            }
            // The image's own contents: not a CPU write.
            for d in &f.resettle {
                self.tex.resettle(d);
            }
            for b in f.staging {
                self.tex.recycle_staging(&self.dev, b);
            }
            for (b, m, start, size) in f.imports {
                d.destroy_buffer(b, None);
                d.free_memory(m, None);
                crate::guest::dirty_track::imported_remove(start, size);
            }
        }
    }

    /// Whether `addr` (or the report after it, which conditions compare it with) is an occlusion report not yet written.
    fn report_pending(&self, addr: u64) -> bool {
        let hit = |r: &u64| *r == addr || *r == addr + 16;
        let done = super::inflight::completed();
        self.occl.reports.iter().any(hit) || self.inflight.iter().any(|f| f.serial > done && f.reports.iter().any(hit))
    }

    /// Records a color target this submit renders: small targets (<= 64 KiB, e.g. grass cut reaction map)
    /// are always write-back candidates; larger targets only if not rendered in the previous 4 frames.
    fn note_rendered(&mut self, t: &NvnTexture) {
        let f = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed) + 1;
        let prev = self.rt_history.insert(t.storage, f);
        let is_small = t.size > 0 && t.size <= 65536;
        // Linear render targets are how NVN lets the CPU read what the GPU drew (BotW: the height tiles its collision
        // reads, the 8x8 sky its fog and ambient colours come from): every one goes back, however large or often drawn.
        let linear = t.flags & crate::nvn::layout::NVN_TEXTURE_FLAGS_LINEAR_RENDER_TARGET_BIT != 0;
        // They go back with this submit (copied at its end, written when it completes), so a wait on the game's fence for
        // it finds them in guest memory, as on the console, where the GPU writes that memory itself.
        if linear {
            if !self.pending_rt_reads.iter().any(|w| w.storage == t.storage) {
                if crate::settings::get().log.log_rt_writeback {
                    println!("[rt-writeback] frame {f}: linear {}x{} fmt {} @{:#x} size {:#x}", t.width, t.height, t.format, t.storage, t.size);
                }
                self.pending_rt_reads.push(*t);
            }
        } else if (is_small || prev.is_none_or(|p| p + 4 < f))
            && !crate::settings::get().graphics.no_rt_writeback
            && !self.writeback_rts.iter().any(|w| w.storage == t.storage)
        {
            if crate::settings::get().log.log_rt_writeback {
                println!("[rt-writeback] frame {f}: {}x{} fmt {} @{:#x} size {:#x}", t.width, t.height, t.format, t.storage, t.size);
            }
            self.writeback_rts.push(*t);
        }
        if self.rt_history.len() > 1 << 14 {
            self.rt_history.retain(|_, &mut v| v + 600 > f);
        }
    }

    /// Whether one of the current pass's targets was drawn in the previous frame as well: a target drawn every frame,
    /// where a draw skipped while its pipeline compiles is drawn again next frame. A target drawn now and then (an item
    /// icon, a cloud or fog layer made once) may never be drawn again: its draws wait for their pipeline (draw.rs).
    pub(super) fn targets_recur(&self) -> bool {
        let Some(pass) = self.pass.as_ref() else { return false };
        let f = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed) + 1;
        let drawn_last_frame = |storage: usize| self.rt_frames.get(&storage).is_some_and(|&(last, before)| last + 1 == f || (last == f && before + 1 == f));
        pass.color_targets.iter().flatten().map(|t| t.0.storage).chain(pass.depth_target.iter().map(|t| t.0.storage)).any(drawn_last_frame)
    }

    /// At a present: this frame's write-back candidates are read by the next submit (when this frame's GPU work is
    /// done: one frame later, as the Metal backend's write-back), and written to guest memory when it completed.
    pub fn write_back_rts(&mut self) {
        let done = std::mem::take(&mut self.writeback_rts);
        self.pending_rt_reads.extend(done);
    }

    /// Records the copies of the pending write-back candidates (2D single-sample uncompressed color, every level) into
    /// host memory, at the start of the submit.
    unsafe fn record_rt_reads(&mut self) {
        let pending = std::mem::take(&mut self.pending_rt_reads);
        if pending.is_empty() {
            return;
        }
        self.barrier();
        for t in pending {
            let Some(info) = crate::nvn::layout::format_info(t.format) else { continue };
            if info.block_w != 1 || t.target != crate::nvn::layout::NVN_TARGET_2D || t.samples > 1 || t.storage < 0x10000 {
                continue;
            }
            // Only memory still inside a live memory pool: freed texture memory may hold game data by now.
            let len = crate::nvn::layout::compute_layout(&texture::Desc::of(&t).params).total as usize;
            if crate::nvn::api::containing_pool(t.storage, len).is_none() {
                continue;
            }
            let (d, at_level, at_layer) = self.tex.locate(&t);
            let Some(img) = self.tex.get_desc(&self.dev, &d) else { continue };
            if format::is_depth(img.format) {
                continue;
            }
            for level in 0..t.levels.max(1) as u32 {
                let Some((mut region, _, _, n)) = Textures::read_region(img, t.format, level + at_level, at_layer) else { break };
                let Some((buf, off, ptr)) = self.readback.alloc(&self.dev, n as usize) else { break };
                region.buffer_offset = off;
                let image = img.image;
                self.rec.cmd(move |d, cb| d.device.cmd_copy_image_to_buffer(cb, image, vk::ImageLayout::GENERAL, buf, &[region]));
                self.rt_reads.push((t, level, ptr as usize, n as usize));
            }
            // The watcher writes it: the write guard must not hold these pages.
            crate::gpu::vulkan::guard::note_write(t.storage, len);
            self.rt_resettle.push(d);
        }
        self.barrier();
    }

    /// Keeps presented frame `frame` for the frame history (gpu::history) and writes the history when a capture is due.
    /// Without --frame-history nothing is kept: a capture then records the HISTORY_AHEAD frames that follow it.
    pub unsafe fn keep_history(&mut self, texture: usize, crop: [i32; 4], frame: u64) {
        const HISTORY_AHEAD: usize = 60;
        let n = crate::gpu::history::len();
        if self.lost {
            return;
        }
        // The pass dump of the frame after a capture's request: written once that frame is presented and done.
        match self.pass_dump.as_mut() {
            Some(d) if d.recording() => d.presented(frame),
            Some(_) => {
                let _ = self.dev.device.device_wait_idle();
                if let Some(d) = self.pass_dump.take() {
                    d.write(&self.dev);
                }
            }
            None => {}
        }
        if n == 0 && self.history_ahead == 0 {
            if !crate::gpu::history::due(frame) {
                return;
            }
            self.pass_dump.get_or_insert_with(|| super::pass_dump::PassDump::new(frame + 1));
            // Kept for the next capture, which overwrites all of it.
            if self.history.is_none() {
                self.history = super::history::History::new(&self.dev, HISTORY_AHEAD);
            }
            self.history_ahead = HISTORY_AHEAD;
            crate::gpu::history::record_ahead(HISTORY_AHEAD);
            println!("[+] Frame history: recording the next {HISTORY_AHEAD} frames");
        }
        if self.history.is_none() {
            self.history = super::history::History::new(&self.dev, n);
        }
        if let Some((_, t)) = crate::nvn::api::texture_snapshot(texture) {
            if let Some((img, level, layer)) = self.tex.get(&self.dev, &t) {
                let (image, w, h) = (img.image, (img.extent.width >> level).max(1) as i32, (img.extent.height >> level).max(1) as i32);
                let c = if crop[2] > 0 && crop[3] > 0 { (crop[0], crop[1], crop[2], crop[3]) } else { (0, 0, w, h) };
                let lower_left = crate::nvn::api::window_origin_mode() == 0;
                if let Some(h) = self.history.as_mut() {
                    h.keep(&self.dev, frame, image, level, layer, c, lower_left);
                }
            }
        }
        if n == 0 {
            crate::gpu::history::rotate(frame);
            self.history_ahead -= 1;
            if self.history_ahead == 0 {
                if let Some(h) = self.history.as_ref() {
                    h.write(&self.dev, frame);
                }
                crate::gpu::history::record_ahead(0);
            }
            return;
        }
        crate::gpu::history::rotate(frame);
        if crate::gpu::history::due(frame) {
            crate::gpu::history::writes_started(frame, 1 + self.history.is_some() as usize);
            if let Some(h) = self.history.as_ref() {
                h.write(&self.dev, frame);
            }
            self.pass_dump.get_or_insert_with(|| super::pass_dump::PassDump::new(frame + 1));
        }
    }

    /// Shows the presented texture in the window, if there is one.
    pub unsafe fn present_window(&mut self, texture: usize, crop: [i32; 4], n: u64) {
        if self.lost || crate::settings::get().display.headless {
            return;
        }
        if self.window.is_none() {
            #[cfg(target_os = "macos")]
            let layer = crate::host::display::layer_ptr();
            #[cfg(windows)]
            let layer = crate::host::display::hwnd();
            #[cfg(not(any(target_os = "macos", windows)))]
            let layer = 0;
            if layer == 0 || self.window_tried {
                return;
            }
            self.window_tried = true;
            self.window = super::window::Window::new(&self.dev, layer);
            if self.window.is_none() {
                println!("[vulkan] cannot present to the window");
                return;
            }
        }
        let Some((_, t)) = crate::nvn::api::texture_snapshot(texture) else { return };
        let Some((img, level, layer)) = self.tex.get(&self.dev, &t) else { return };
        let (image, size) = (img.image, ((img.extent.width >> level).max(1), (img.extent.height >> level).max(1)));
        let outline = self.outline_paint(n);
        if let Some(w) = self.window.as_mut() {
            {
                // What the game presents, and at what size: a change is rare, and the first thing to check against a console.
                static LAST: std::sync::Mutex<(u32, u32, i32, i32)> = std::sync::Mutex::new((0, 0, 0, 0));
                let now = (size.0, size.1, crop[2], crop[3]);
                let mut last = LAST.lock().unwrap();
                if *last != now {
                    *last = now;
                    println!("[+] Vulkan: presenting {}x{}, showing {}x{} of it", size.0, size.1, crop[2], crop[3]);
                }
            }
            w.present(&self.dev, image, level, layer, size, crop, outline.as_ref());
        }
    }

    unsafe fn exec(&mut self, c: &Cmd) {
        // State the draws' pipelines are made from (draw::DrawMemo), when it changes: games bind whole state blocks before
        // most draws, mostly the same as before.
        let st = &self.st;
        let changed = match c {
            // The alpha test is off without colour targets.
            Cmd::SetRenderTargets { colors, .. } => st.colors.is_empty() != colors.is_empty(),
            Cmd::SetDepthClamp(e) => st.depth_clamp != *e,
            Cmd::SetProvokingVertexLast(last) => st.first_provokes == *last,
            Cmd::SetPrimitiveRestart { enable, index } => st.prim_restart != enable.then_some(*index),
            Cmd::BindProgram { program, stages } => {
                let graphics = bound_stages(*program, *stages);
                st.stage_programs.iter().enumerate().any(|(i, p)| graphics & (1 << i) != 0 && p != program)
            }
            Cmd::BindVertexAttribState(a) => st.attribs != **a,
            Cmd::BindVertexStreamState(s) => st.streams != *s,
            Cmd::BindBlendState(b) => st.blend.get((b & 0xF) as usize).is_some_and(|o| o != b),
            Cmd::BindColorState(v) => st.color_state != *v,
            Cmd::BindChannelMaskState(m) => st.channel_mask != Some(*m),
            Cmd::BindDepthStencilState(d) => st.depth_stencil != Some(*d),
            Cmd::BindPolygonState(p) => st.polygon != *p,
            Cmd::BindMultisampleState(m) => st.multisample != *m,
            Cmd::SetPointSize(s) => st.point_size != *s,
            Cmd::SetAlphaRef(r) => st.alpha_ref != *r,
            Cmd::SetSampleMask(m) => st.sample_mask != *m,
            Cmd::SetDepthBounds { enable, min, max } => st.depth_bounds != enable.then_some((*min, *max)),
            _ => false,
        };
        if changed {
            self.pipe_gen += 1;
        } else if matches!(
            c,
            Cmd::SetViewport { .. }
                | Cmd::SetScissor { .. }
                | Cmd::SetDepthRange { .. }
                | Cmd::SetViewports { .. }
                | Cmd::SetScissors { .. }
                | Cmd::SetDepthRanges { .. }
                | Cmd::SetStencilValue { .. }
                | Cmd::SetBlendColor(_)
                | Cmd::SetPolygonOffset { .. }
                | Cmd::SetLineWidth(_)
        ) {
            self.dynamic_gen += 1;
        } else if matches!(c, Cmd::BindVertexAttribState(_) | Cmd::BindVertexStreamState(_)) {
            // The same as bound: nothing to set (the vertex layout stays).
            return;
        }
        match c {
            // Handles resolve when draws are recorded, in order; caches keyed by handle hold the pools in the key.
            Cmd::SetTexturePool(pool) => {
                crate::nvn::api::set_active_texture_pool(*pool);
            }
            Cmd::SetSamplerPool(pool) => {
                crate::nvn::api::set_active_sampler_pool(*pool);
            }
            Cmd::Queue { queue, new } => {
                let (texture_pool, sampler_pool) = crate::nvn::api::active_pools();
                let now = crate::gpu::queue_state::QueueState { render_enabled: !self.st.render_disabled, texture_pool, sampler_pool };
                let to = self.st.queues.switch(*queue, *new, now);
                self.st.render_disabled = !to.render_enabled;
                crate::nvn::api::set_active_texture_pool(to.texture_pool);
                crate::nvn::api::set_active_sampler_pool(to.sampler_pool);
            }
            Cmd::SetRenderTargets { colors, depth } => {
                self.end_pass();
                self.st.colors = colors.clone();
                self.st.depth = depth.as_deref().copied();
            }
            Cmd::ClearColor { index, rgba, mask } => self.clear_color(*index, *rgba, *mask),
            Cmd::ClearDepthStencil { depth, depth_mask, stencil, stencil_mask } => {
                self.clear_depth(*depth, *depth_mask, *stencil, *stencil_mask)
            }
            Cmd::SetViewport { x, y, w, h } => {
                self.st.viewport = (*x, *y, *w, *h);
                crate::nvn::viewports::whole(&mut self.st.viewports);
            }
            Cmd::SetViewports { .. } | Cmd::SetScissors { .. } | Cmd::SetDepthRanges { .. } => {
                match crate::nvn::viewports::apply(&mut self.st.viewports, c) {
                    Some(Cmd::SetViewport { x, y, w, h }) => self.st.viewport = (x, y, w, h),
                    Some(Cmd::SetScissor { x, y, w, h }) => self.st.scissor = Some((x, y, w, h)),
                    Some(Cmd::SetDepthRange { near, far }) => self.st.depth_range = (near, far),
                    _ => {}
                }
                // A pipeline has one viewport or all.
                self.pipe_gen += 1;
            }
            Cmd::SetScissor { x, y, w, h } => self.st.scissor = Some((*x, *y, *w, *h)),
            Cmd::SetDepthRange { near, far } => self.st.depth_range = (*near, *far),
            Cmd::SetStencilValue { kind, faces, value } => {
                for f in 0..2 {
                    if faces & (1 << f) != 0 {
                        self.st.stencil[*kind as usize % 3][f] = *value as u32;
                    }
                }
            }
            Cmd::SetDepthClamp(e) => self.st.depth_clamp = *e,
            Cmd::SetProvokingVertexLast(last) => self.st.first_provokes = !last,
            Cmd::Object(o) => self.st.object = *o,
            Cmd::MainViewDepth => {
                self.pick_main_view_depth();
                if self.outline_sel.is_some() {
                    self.outline_main_view_depth();
                }
            }
            Cmd::SetRasterizerDiscard(e) => self.st.rasterizer_discard = *e,
            Cmd::SetPrimitiveRestart { enable, index } => self.st.prim_restart = enable.then_some(*index),
            Cmd::SetPolygonOffset { factor, units, clamp } => self.st.polygon_offset = (*factor, *units, *clamp),
            Cmd::SetBlendColor(c) => self.st.blend_color = *c,
            Cmd::BindProgram { program, stages } => {
                // Compute and graphics programs are bound independently.
                if stages & 0x20 != 0 {
                    self.st.compute_program = *program;
                }
                let graphics = bound_stages(*program, *stages);
                if graphics != 0 {
                    self.st.program = *program;
                    for (i, p) in self.st.stage_programs.iter_mut().enumerate() {
                        if graphics & (1 << i) != 0 {
                            *p = *program;
                        }
                    }
                }
            }
            Cmd::DispatchCompute { x, y, z } => self.dispatch(*x, *y, *z, None),
            Cmd::DispatchComputeIndirect { addr } => self.dispatch(0, 0, 0, Some(*addr)),
            Cmd::DrawArraysIndirect { mode, addr, .. } => {
                self.draw(*mode, Draw::Indirect { index: None, args: *addr, count: 0, max: 1, stride: 16 }, 0, 1)
            }
            Cmd::DrawElementsIndirect { mode, index_type, index_addr, addr, .. } => {
                self.draw(*mode, Draw::Indirect { index: Some((*index_type, *index_addr)), args: *addr, count: 0, max: 1, stride: 20 }, 0, 1)
            }
            Cmd::MultiDrawIndirectCount(m) => self.draw(
                m.mode,
                Draw::Indirect { index: m.index, args: m.addr, count: m.count_addr, max: m.max, stride: m.stride },
                0,
                1,
            ),
            Cmd::DrawTexture { handle, dst, src } => self.draw_texture(*handle, *dst, *src),
            Cmd::CopyBufferToBuffer { .. }
            | Cmd::ClearBuffer { .. }
            | Cmd::CopyBufferToTexture { .. }
            | Cmd::CopyTextureToBuffer { .. }
            | Cmd::CopyTextureToTexture(_)
            | Cmd::Downsample(_)
            | Cmd::ClearTexture(_) => self.exec_copy(c),
            Cmd::BindVertexBuffer { index, addr, size } => {
                if let Some(v) = self.st.vertex_buffers.get_mut(*index as usize) {
                    *v = (*addr, *size);
                }
            }
            Cmd::BindVertexAttribState(a) => {
                self.st.attribs = **a;
                self.vl_cache = None;
            }
            Cmd::BindVertexStreamState(s) => {
                self.vl_cache = None;
                self.st.streams.clear();
                self.st.streams.extend_from_slice(s);
            }
            Cmd::BindBlendState(b) => {
                let target = (b & 0xF) as usize;
                if target < 8 {
                    self.st.blend[target] = *b;
                }
            }
            Cmd::BindColorState(c) => {
                if (*c >> 8) & 0x1F != 3 && !self.dev.logic_op {
                    self.warn("the colour state's logic operation is not applied: the device has no logic operations");
                }
                self.st.color_state = *c;
            }
            Cmd::BindChannelMaskState(m) => self.st.channel_mask = Some(*m),
            Cmd::BindDepthStencilState(d) => self.st.depth_stencil = Some(*d),
            Cmd::BindPolygonState(p) => self.st.polygon = *p,
            Cmd::BindMultisampleState(m) => self.st.multisample = *m,
            Cmd::Barrier(bits) => {
                crate::gpu::history::journal_fmt(format_args!("barrier {bits:#x}"));
                self.end_pass();
                self.barrier();
                // INVALIDATE_TEXTURE: textures read after it see what was rendered before it.
                if bits & 0x10 != 0 {
                    self.fb_epoch += 1;
                    self.fb_taken.clear();
                    self.fb_dirty = None;
                }
            }
            c @ (Cmd::BindTexture { .. } | Cmd::BindImage { .. } | Cmd::BindUniformBuffer { .. } | Cmd::BindStorageBuffer { .. }) => {
                self.bind(c)
            }
            Cmd::SignalEvent { addr, mode, value } => {
                // Like reports: written when recorded, in stream order (submits complete before they return).
                let a = crate::nvn::api::translate_virtual(*addr as usize);
                if a >= 0x10000 {
                    super::guard::note_write(a, 4);
                    crate::nvn::api::event_apply(crate::gpu::report_guard::engine_ptr(a) as *const u32, *mode, *value);
                }
            }
            Cmd::WaitEvent { addr, mode, value } => {
                if *addr >= 0x10000 {
                    crate::nvn::api::event_wait(*addr, *mode, *value);
                }
            }
            Cmd::BindDeferred { kind, stage, first, count, array } => {
                for c in crate::nvn::cmd::deferred_binds(*kind, *stage, *first, *count, *array) {
                    self.bind(&c);
                }
            }
            Cmd::BindTexturesDeferred { stage, first, count, handles } => {
                let a = crate::nvn::api::translate_virtual(*handles as usize);
                for i in 0..(*count).clamp(0, 32) {
                    let h = if a > 0x10000 { std::ptr::read_unaligned((a as *const u64).add(i as usize)) } else { 0 };
                    self.st.textures.set(*stage, *first + i, h);
                }
            }
            Cmd::SetRenderEnable(e) => self.st.render_disabled = !*e,
            Cmd::SetRenderEnableConditional { mode, counters } => {
                let a = crate::nvn::api::translate_virtual(*counters as usize);
                let pending = self.report_pending(*counters);
                let mut values = (0, 0);
                if pending {
                    self.st.render_disabled = false;
                } else if a > 0x10000 {
                    // Report pages the guard holds are read through it (the engine never waits for them).
                    let read = |at: usize| std::ptr::read_unaligned(crate::gpu::report_guard::engine_ptr(at) as *const u64);
                    let (x, y) = (read(a), read(a + 16));
                    values = (x, y);
                    self.st.render_disabled = if *mode == 0 { x != y } else { x == y };
                }
                let en = !self.st.render_disabled;
                crate::gpu::history::journal(|| {
                    format!("  cond mode {mode} @{counters:#x} [{:#x}, {:#x}]{} -> {en}", values.0, values.1, if pending { " pending" } else { "" })
                });
            }
            Cmd::UpdateUniformBuffer { addr, offset, data } => {
                // In stream order: draws recorded before it took their copies already.
                let a = crate::nvn::api::translate_virtual((*addr as i64 + *offset as i64) as usize);
                self.ubo_epoch += 1;
                if a > 0x10000 {
                    record::overwriting(self.ubo_epoch, a, a as *const u8, data.len());
                    self.ubo_wrote(a, data.len());
                    crate::gpu::report_guard::engine_write(a, data);
                }
            }
            Cmd::DrawArrays { mode, first, count, .. } => self.draw(*mode, Draw::Arrays { first: *first, count: *count }, 0, 1),
            Cmd::DrawArraysInstanced { mode, first, count, base_instance, instances, .. } => {
                self.draw(*mode, Draw::Arrays { first: *first, count: *count }, *base_instance, *instances)
            }
            Cmd::DrawElements { mode, index_type, count, index_addr, base_vertex, .. } => self.draw(
                *mode,
                Draw::Elements { index_type: *index_type, count: *count, addr: *index_addr, base_vertex: *base_vertex },
                0,
                1,
            ),
            Cmd::DrawElementsInstanced { mode, index_type, count, index_addr, base_vertex, base_instance, instances, .. } => {
                self.draw(
                    *mode,
                    Draw::Elements { index_type: *index_type, count: *count, addr: *index_addr, base_vertex: *base_vertex },
                    *base_instance,
                    *instances,
                )
            }
            Cmd::ReportValue { value, addr } => {
                self.ubo_epoch += 1;
                let a = report_overwriting(self.ubo_epoch, *addr);
                self.ubo_wrote(a, 16);
                self.marks.superseded(a);
                write_report(*addr, *value as u64, crate::platform::clock::now_ns())
            }
            Cmd::ReportCounter { counter, addr } => {
                // SAMPLES_PASSED (1): occlusion queries. TIMESTAMP (0) and TIMESTAMP_TOP (0x10) count nothing (games
                // reset the markers of conditional rendering with the zero). TIMESTAMP's time is the CPU's now, which the GPU's,
                // once the work before it is done, replaces when the submit completed (gpu_clock.rs). ZCULL_STATS (0xF) has no timestamp.
                if *counter == 1 {
                    self.occlusion_report(*addr);
                } else {
                    let now = crate::platform::clock::now_ns();
                    self.ubo_epoch += 1;
                    let a = report_overwriting(self.ubo_epoch, *addr);
                    self.ubo_wrote(a, 16);
                    write_report(*addr, 0, if *counter == 0xF { 0 } else { now });
                    if *counter == 0 && a != 0 {
                        let q = self.marks.report(a, now);
                        self.mark(vk::PipelineStageFlags::BOTTOM_OF_PIPE, q);
                    } else {
                        self.marks.superseded(a);
                    }
                }
            }
            Cmd::ResetCounter { counter: 1 } => self.occlusion_reset(),
            Cmd::SetPointSize(s) => self.st.point_size = *s,
            Cmd::SetLineWidth(w) => self.st.line_width = *w,
            Cmd::SetAlphaRef(r) => self.st.alpha_ref = *r,
            Cmd::SetSampleMask(m) => self.st.sample_mask = *m,
            Cmd::SetDepthBounds { enable, min, max } => {
                if *enable && !self.dev.depth_bounds {
                    self.warn("the depth bounds test is not applied: the device has no depth bounds test (MoltenVK has none)");
                }
                self.st.depth_bounds = enable.then_some((*min, *max));
            }
            Cmd::ResetCounter { .. } => {}
            other => {
                // Once per kind (formatting the command for every occurrence would cost every frame).
                if self.unimplemented_kinds.insert(std::mem::discriminant(other)) {
                    let name = format!("{other:?}");
                    let name = name.split([' ', '(', '{']).next().unwrap_or("").to_string();
                    self.warn(format!("command {name} is not implemented"));
                }
            }
        }
    }

    /// The image and NVN texture a render target reference names now.
    unsafe fn target(&mut self, r: &RtRef) -> Option<(NvnTexture, vk::ImageView, vk::Format, (u32, u32), vk::SampleCountFlags, vk::Image)> {
        let addr = crate::nvn::api::resolve_texture_ref(r.texture, r.gen);
        let (_, t) = crate::nvn::api::texture_snapshot(addr)?;
        self.last_target = None;
        if r.view_format != 0 {
            if let Some(p) = self.bc_proxy(&t, r) {
                return Some(p);
            }
        }
        let (desc, img, at_level, at_layer) = self.tex.target_image(&self.dev, &t)?;
        let fmt = if r.view_format != 0 && format::view_compatible(t.format, r.view_format as i32) {
            texture::device_format(&self.dev, r.view_format as i32)
                .filter(|f| format::aspects(*f) == format::aspects(img.format))
                .unwrap_or(img.format)
        } else {
            // The image may be shared with another format over the same memory (format::alias_compatible).
            texture::device_format(&self.dev, t.format).filter(|f| format::aspects(*f) == format::aspects(img.format)).unwrap_or(img.format)
        };
        // A 3D texture renders into one depth slice (the reference's layer) through a 2D view of its 2D_ARRAY_COMPATIBLE
        // image; the slice counts as the view's layer.
        let (level, layer, ty) = (r.level as u32 + at_level, r.layer as u32 + at_layer, vk::ImageViewType::TYPE_2D);
        let extent = ((img.extent.width >> level).max(1), (img.extent.height >> level).max(1));
        let samples = img.samples;
        let image = img.image;
        let all_of_it = img.levels == 1 && img.layers == 1 && img.extent.depth == 1;
        let target = (desc, all_of_it, extent);
        let view = Textures::view(&self.dev, img, ty, fmt, level, 1, layer, 1, [2, 3, 4, 5], None)?;
        self.last_target = Some(target);
        self.last_sub = (level, layer);
        Some((t, view, fmt, extent, samples, image))
    }

    /// A gpu_clock timestamp into query `q` of the submit's.
    unsafe fn mark(&mut self, stage: vk::PipelineStageFlags, q: Option<u32>) {
        if let Some(q) = q {
            let pool = self.timestamps;
            self.rec.cmd(move |d, cb| d.device.cmd_write_timestamp(cb, stage, pool, CLOCK_QUERIES + q));
        }
    }

    /// The command buffer just begun: when the GPU starts on it.
    unsafe fn mark_begin(&mut self) {
        let q = self.marks.begin_chunk();
        self.mark(vk::PipelineStageFlags::TOP_OF_PIPE, q);
    }

    /// The command buffer about to end: when all its work is done.
    unsafe fn mark_end(&mut self) {
        let q = self.marks.end_chunk();
        self.mark(vk::PipelineStageFlags::BOTTOM_OF_PIPE, q);
    }

    /// --profile (gpu-replay): a timestamp closing what ran since the previous one, under `label`.
    pub(super) unsafe fn profile_mark(&mut self, label: impl FnOnce() -> String) {
        if self.profile_passes && self.timestamps != vk::QueryPool::null() && self.pass_labels.len() < PASS_TIMESTAMPS as usize {
            let (pool, q) = (self.timestamps, 2 + self.pass_labels.len() as u32);
            self.rec.cmd(move |d, cb| d.device.cmd_write_timestamp(cb, vk::PipelineStageFlags::BOTTOM_OF_PIPE, pool, q));
            self.pass_labels.push(label());
        }
    }

    unsafe fn begin_pass(&mut self) -> bool {
        if self.pass.is_some() {
            return true;
        }
        self.profile_mark(|| "(between passes: dispatches, copies, refreshes)".to_string());
        self.fb_paused.clear();
        self.pass_serial += 1;
        let mut colors = Vec::new();
        let mut nvn_colors = [(0u32, 0u32); 8];
        let mut nvn_depth = (0u32, 0u32);
        let mut images = Vec::new();
        let mut extent = (u32::MAX, u32::MAX);
        let mut color_targets: Vec<Option<(texture::Desc, bool, (u32, u32))>> = Vec::new();
        let mut samples = vk::SampleCountFlags::TYPE_1;
        for r in self.st.colors.clone() {
            if r.texture == 0 {
                colors.push(None);
                color_targets.push(None);
                continue;
            }
            match self.target(&r) {
                Some((t, view, fmt, e, s, image)) => {
                    self.note_rendered(&t);
                    self.rendered_at.insert(image, self.pass_serial);
                    extent = (extent.0.min(e.0), extent.1.min(e.1));
                    samples = s;
                    images.push(image);
                    // The format rendered: the view format where the attachment uses it (an integer view of a
                    // compressed texture's proxy, a reinterpreting view); the fragment stage's outputs follow it.
                    let rendered = if r.view_format != 0 && texture::device_format(&self.dev, r.view_format as i32) == Some(fmt) {
                        r.view_format as i32
                    } else {
                        t.format
                    };
                    if colors.len() < 8 {
                        nvn_colors[colors.len()] = (t.format as u32, r.view_format as u32);
                    }
                    color_targets.push(self.last_target.take());
                    colors.push(Some((view, fmt, rendered)));
                }
                None => {
                    color_targets.push(None);
                    colors.push(None);
                }
            }
        }
        let mut depth_target = None;
        let mut depth_at = None;
        let depth = match self.st.depth {
            Some(r) if r.texture != 0 => self.target(&r).map(|(t, view, fmt, e, s, image)| {
                depth_target = self.last_target.take();
                depth_at = depth_target.as_ref().map(|d: &(texture::Desc, bool, (u32, u32))| (d.0.storage, self.last_sub.0, self.last_sub.1, (d.0.params.width, d.0.params.height)));
                nvn_depth = (t.format as u32, r.view_format as u32);
                extent = (extent.0.min(e.0), extent.1.min(e.1));
                samples = s;
                images.push(image);
                (view, fmt)
            }),
            _ => None,
        };
        if extent.0 == u32::MAX {
            if self.st.colors.is_empty() && self.st.depth.is_none() {
                return false;
            }
            // Only targets that could not be made: the draws go nowhere.
            return false;
        }
        // Unbound slots after the last target are left out (pipelines for the same targets then match).
        while colors.last().is_some_and(|c| c.is_none()) {
            colors.pop();
        }
        let n = colors.len();
        if crate::gpu::history::journal_on() {
            let mut l = format!("pass {}x{}", extent.0, extent.1);
            // images holds the bound slots' images only, in slot order.
            let mut bound = images.iter();
            for (i, c) in colors.iter().enumerate() {
                if let (Some(_), Some(img)) = (c, bound.next()) {
                    l += &format!(" c{i} {:x}:{}", vk::Handle::as_raw(*img), nvn_colors.get(i).map_or(0, |f| f.0));
                    if let Some(Some((d, _, _))) = color_targets.get(i) {
                        l += &format!("@{:#x}", d.storage);
                    }
                }
            }
            if depth.is_some() {
                l += &format!(" d {:x}:{}", images.last().map_or(0, |i| vk::Handle::as_raw(*i)), nvn_depth.0);
                if let Some((dd, _, _)) = depth_target.as_ref() {
                    l += &format!(" @{:#x} {}x{}", dd.storage, dd.params.width, dd.params.height);
                }
            }
            crate::gpu::history::journal(|| l);
        }
        let whole = |t: (texture::Desc, bool, (u32, u32))| (t.0, t.1 && t.2 == extent);
        let color_targets: Vec<_> = color_targets.into_iter().take(n).map(|t| t.map(whole)).collect();
        let depth_target = depth_target.map(whole);
        self.pass_gen += 1;
        let f = super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed) + 1;
        for storage in color_targets.iter().flatten().map(|t| t.0.storage).chain(depth_target.iter().map(|t| t.0.storage)) {
            let e = self.rt_frames.entry(storage).or_insert((0, 0));
            if e.0 != f {
                *e = (f, e.0);
            }
        }
        // Once a frame: targets_recur reads only this frame and the one before, so older entries go (a cap pruned on
        // every pass would be costly once the game has cycled through more targets than it).
        if self.rt_frames_pruned != f {
            self.rt_frames_pruned = f;
            self.rt_frames.retain(|_, v| v.0 + 1 >= f);
        }
        self.pass = Some(Pass {
            color_targets,
            depth_target,
            depth_at,
            images,
            colors,
            depth,
            nvn_colors,
            nvn_depth,
            pairs: Vec::new(),
            extent,
            samples,
            begun: false,
            color_clears: vec![None; n],
            depth_clear: None,
            draws: 0,
        });
        if self.pick.is_some() {
            self.pick_pass_begun();
        }
        if self.outline_sel.is_some() {
            self.outline_pass_begun();
        }
        true
    }

    unsafe fn begin_query(&mut self) {
        let o = &mut self.occl;
        if o.pool == vk::QueryPool::null() || o.active.is_some() || self.pass.as_ref().is_none_or(|p| !p.begun) {
            return;
        }
        // Samples count only toward a report: none are needed when the counter is reset before the next report.
        // Without waiting for vk-decode's walk to find out: a pass begun before the walk reaches the next counter event
        // counts its samples anyway (waiting would hold the Presentation Thread at pass starts until the walk gets there).
        if self.decoder.peek_counter(self.op_index) == Some(Some(false)) {
            return;
        }
        let o = &mut self.occl;
        if o.next >= Occlusion::QUERIES {
            if self.warned.insert("occlusion queries".into()) {
                println!("[vulkan] more than {} render passes in one submit: later ones are not counted", Occlusion::QUERIES);
            }
            return;
        }
        let q = o.next;
        o.next += 1;
        let flags = if o.precise { vk::QueryControlFlags::PRECISE } else { vk::QueryControlFlags::empty() };
        let pool = o.pool;
        o.active = Some(q);
        self.rec.cmd(move |d, cb| d.device.cmd_begin_query(cb, pool, q, flags));
    }

    unsafe fn end_query(&mut self) {
        if let Some(q) = self.occl.active.take() {
            let pool = self.occl.pool;
            self.rec.cmd(move |d, cb| d.device.cmd_end_query(cb, pool, q));
            self.occl.events.push(super::inflight::Occl::Query(q));
        }
    }

    /// ResetCounter(SAMPLES_PASSED): counting starts again from zero.
    unsafe fn occlusion_reset(&mut self) {
        if let Some(q) = self.occl.active.take() {
            let pool = self.occl.pool;
            self.rec.cmd(move |d, cb| d.device.cmd_end_query(cb, pool, q));
        }
        self.occl.events.push(super::inflight::Occl::Reset);
        self.begin_query();
    }

    /// ReportCounter(SAMPLES_PASSED): the samples counted since the reset, written once the submit completed.
    unsafe fn occlusion_report(&mut self, addr: u64) {
        self.end_query();
        self.occl.events.push(super::inflight::Occl::Report(addr));
        let host = crate::nvn::api::translate_virtual(addr as usize);
        super::guard::note_write(host, 16);
        self.marks.superseded(host);
        self.occl.reports.push(addr);
        self.begin_query();
    }

    /// Begins rendering for the current pass if it has not begun, with its pending clears as load operations.
    pub(super) unsafe fn ensure_begun(&mut self) {
        let Some(p) = self.pass.as_mut() else { return };
        if p.begun {
            return;
        }
        // Before rendering begins, so an upload goes ahead of it. A target a clear replaces loads nothing.
        let (colors, depth) = (std::mem::take(&mut p.color_targets), p.depth_target.take());
        let depth_replaced = p.depth.zip(p.depth_clear).is_some_and(|((_, f), (mask, _))| mask.contains(format::aspects(f)));
        let cleared: Vec<bool> = p.color_clears.iter().map(|c| c.is_some()).collect();
        for (i, t) in colors.iter().enumerate() {
            let Some((d, all_of_it)) = t else { continue };
            if *all_of_it && cleared.get(i).copied().unwrap_or(false) {
                self.tex.target_replaced(d);
            } else {
                self.tex.load_target(&self.dev, d);
            }
        }
        if let Some((d, all_of_it)) = &depth {
            if *all_of_it && depth_replaced {
                self.tex.target_replaced(d);
            } else {
                self.tex.load_target(&self.dev, d);
            }
        }
        let Some(p) = self.pass.as_mut() else { return };
        p.begun = true;
        self.dynamic_memo = None;
        self.dynamic_seen = None;
        let ca: Vec<vk::RenderingAttachmentInfo> = p
            .colors
            .iter()
            .zip(&p.color_clears)
            .map(|(c, clear)| match c {
                Some((v, _, _)) => {
                    let a = vk::RenderingAttachmentInfo::default()
                        .image_view(*v)
                        .image_layout(vk::ImageLayout::GENERAL)
                        .store_op(vk::AttachmentStoreOp::STORE);
                    match clear {
                        Some(value) => a.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(vk::ClearValue { color: *value }),
                        None => a.load_op(vk::AttachmentLoadOp::LOAD),
                    }
                }
                None => vk::RenderingAttachmentInfo::default(),
            })
            .collect();
        let att = |aspect: vk::ImageAspectFlags| {
            p.depth.map(|(v, _)| {
                let a = vk::RenderingAttachmentInfo::default()
                    .image_view(v)
                    .image_layout(vk::ImageLayout::GENERAL)
                    .store_op(vk::AttachmentStoreOp::STORE);
                match p.depth_clear {
                    Some((mask, value)) if mask.contains(aspect) => {
                        a.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(vk::ClearValue { depth_stencil: value })
                    }
                    _ => a.load_op(vk::AttachmentLoadOp::LOAD),
                }
            })
        };
        let (dd, ds) = (att(vk::ImageAspectFlags::DEPTH), att(vk::ImageAspectFlags::STENCIL));
        let has_stencil = p.depth.is_some_and(|(_, f)| format::aspects(f).contains(vk::ImageAspectFlags::STENCIL));
        let has_depth = p.depth.is_some_and(|(_, f)| format::aspects(f).contains(vk::ImageAspectFlags::DEPTH));
        let extent = p.extent;
        self.barrier();
        let (w, h) = self.pass.as_ref().map_or((0, 0), |p| p.extent);
        self.checkpoint("begin pass (op, W, H)", [self.op_index, w as u64, h as u64, 0]);
        self.rec.cmd(move |d, cb| {
            let mut info = vk::RenderingInfo::default()
                .render_area(vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: extent.0, height: extent.1 } })
                .layer_count(1)
                .color_attachments(&ca);
            if has_depth {
                if let Some(d) = dd.as_ref() {
                    info = info.depth_attachment(d);
                }
            }
            if has_stencil {
                if let Some(d) = ds.as_ref() {
                    info = info.stencil_attachment(d);
                }
            }
            super::count_for_overlay(&super::OVERLAY_PASSES);
            d.device.cmd_begin_rendering(cb, &info);
        });
        self.begin_query();
    }

    unsafe fn end_pass(&mut self) {
        // A pass with only clears still performs them.
        self.ensure_begun();
        self.end_query();
        self.fb_paused.clear();
        if let Some(p) = self.pass.take() {
            self.rec.cmd(|d, cb| d.device.cmd_end_rendering(cb));
            self.checkpoint("end pass (W, H, color targets)", [p.extent.0 as u64, p.extent.1 as u64, p.colors.len() as u64, 0]);
            if crate::gpu::history::journal_on() {
                let clears = p.color_clears.iter().filter(|c| c.is_some()).count() + p.depth_clear.is_some() as usize;
                crate::gpu::history::journal_fmt(format_args!("  end draws {} cleared {clears}", p.draws));
                let mut pairs = p.pairs.clone();
                pairs.sort_unstable();
                for (v, f, n) in pairs {
                    crate::gpu::history::journal_fmt(format_args!("    s_{v:016x} / s_{f:016x} x{n}"));
                }
            }
            if self.profile_passes && self.timestamps != vk::QueryPool::null() && self.pass_labels.len() < PASS_TIMESTAMPS as usize {
                let target = match p.colors.iter().flatten().next() {
                    Some((_, f, _)) => format!("{f:?}"),
                    None => p.depth.map(|(_, f)| format!("depth {f:?}")).unwrap_or_default(),
                };
                let (pool, q) = (self.timestamps, 2 + self.pass_labels.len() as u32);
                self.rec.cmd(move |d, cb| d.device.cmd_write_timestamp(cb, vk::PipelineStageFlags::BOTTOM_OF_PIPE, pool, q));
                self.pass_labels.push(format!("{}x{} {target}, {} draws", p.extent.0, p.extent.1, p.draws));
            }
            self.barrier();
            if self.pass_dump.as_ref().is_some_and(|d| d.recording()) && p.samples == vk::SampleCountFlags::TYPE_1 {
                // The colour targets a blit can scale (float formats), with their slots; images lists them first.
                let mut images = p.images.iter();
                let mut targets = Vec::new();
                for (slot, c) in p.colors.iter().enumerate() {
                    let Some((_, fmt, rendered)) = c else { continue };
                    let Some(&image) = images.next() else { break };
                    if format::kind(*rendered) == format::Kind::Float {
                        targets.push((image, *fmt, slot));
                    }
                }
                let mut pairs = p.pairs.clone();
                pairs.sort_unstable();
                let pairs: Vec<String> = pairs.iter().map(|(v, f, n)| format!("s_{v:016x}/s_{f:016x} x{n}")).collect();
                let label = format!(
                    "{}x{} {} draws, targets {:?}{}: {}",
                    p.extent.0,
                    p.extent.1,
                    p.draws,
                    p.colors.iter().map(|c| c.map(|c| c.1)).collect::<Vec<_>>(),
                    p.depth.map_or(String::new(), |d| format!(", depth {:?}", d.1)),
                    pairs.join(", ")
                );
                if let Some(d) = self.pass_dump.as_mut() {
                    // The depth target is attached last.
                    let depth = p.depth.zip(p.images.last()).map(|((_, f), &image)| (image, f));
                    for c in d.pass(&self.dev, p.extent, &targets, depth, label) {
                        self.rec.cmd(c);
                    }
                }
            }
            self.resolve_bc_proxies();
            // Reports wait for nothing else in the frame: the game reads them soon after the submit starts (EarlyReports).
            let reports = self.occl.events.iter().any(|e| matches!(e, super::inflight::Occl::Report(_)));
            if chunk().is_some_and(|c| reports || self.chunk_start.elapsed() > c) {
                self.submit_chunk();
            }
        }
    }

    /// Hands the command buffer recorded so far to the queue and continues in a new one.
    /// `cb` with the uploads recorded while it was (queued first: what it draws with), as one batch for the queue.
    unsafe fn with_uploads(&mut self, cb: vk::CommandBuffer) -> smallvec::SmallVec<[vk::CommandBuffer; 2]> {
        let serial = super::guard::RECORDING.load(std::sync::atomic::Ordering::Relaxed);
        let (dev, tex, arena) = (&self.dev, &mut self.tex, &mut self.arena);
        self.vcache.verify(serial, &mut |dst, dst_off, src, n| {
            let Some((b, o, p)) = arena.alloc(dev, n) else { return false };
            crate::gpu::report_guard::engine_copy(std::slice::from_raw_parts_mut(p, n), src);
            tex.record_copy(dev, b, o, dst, dst_off, n as u64);
            true
        });
        let (upload, staging) = self.tex.take_batch(&self.dev);
        self.staging.extend(staging);
        upload.into_iter().chain(std::iter::once(cb)).collect()
    }

    /// The occlusion work recorded so far, if it holds a report: it goes with the chunk ending now.
    fn early_reports(&mut self) -> Option<EarlyReports> {
        use super::inflight::Occl;
        if !self.occl.events.iter().any(|e| matches!(e, Occl::Report(_))) {
            return None;
        }
        let events = std::mem::take(&mut self.occl.events);
        let queries = events.iter().map(|e| if let Occl::Query(q) = e { *q + 1 } else { 0 }).max().unwrap_or(0);
        Some(EarlyReports { pool: self.occl.pool, queries, events })
    }

    /// The command buffer ends on vk-record and is queued once it has (at a later chunk or the submit's end): waiting for
    /// vk-record at every chunk (one a millisecond) would be a large share of the recording.
    unsafe fn submit_chunk(&mut self) {
        self.mark_end();
        self.rec.end_async();
        let cbs = self.with_uploads(self.cb);
        let early = self.early_reports();
        // The game may be waiting for these reports (gpu::report_guard): queued now, not at the next chunk's end.
        let reports = early.is_some();
        self.unqueued.push_back((cbs, early));
        if self.spare_cbs.is_empty() {
            // vk-record is done with the pool once it ended them all.
            self.queue_chunks(true);
            self.alloc_cbs();
        }
        self.queue_chunks(reports);
        self.bound = Bound::default();
        self.rec.op(record::Op::Unbound);
        match self.next_cb() {
            Some(cb) => {
                self.rec.op(record::Op::Begin(cb));
                self.mark_begin();
            }
            None => self.lost = true,
        }
        self.chunk_start = std::time::Instant::now();
    }

    /// Queues the chunks vk-record ended (`wait`: all of them, waiting for it), in order.
    unsafe fn queue_chunks(&mut self, wait: bool) {
        while !self.unqueued.is_empty() {
            if wait {
                self.rec.wait_ended();
            } else if !self.rec.try_ended() {
                break;
            }
            let (cbs, early) = self.unqueued.pop_front().unwrap();
            // Bindless texture entries its commands name are written first.
            if let Some(s) = self.bl.as_mut() {
                s.flush(&self.dev);
            }
            let d = &self.dev.device;
            let mut fence = match early {
                Some(_) => d.create_fence(&vk::FenceCreateInfo::default(), None).unwrap_or(vk::Fence::null()),
                None => vk::Fence::null(),
            };
            if let Err(e) = d.queue_submit(self.dev.queue, &[vk::SubmitInfo::default().command_buffers(&cbs)], fence) {
                println!("[vulkan] vkQueueSubmit: {e}");
                if e == vk::Result::ERROR_DEVICE_LOST {
                    super::device::report_lost("vkQueueSubmit of a chunk");
                }
                super::inflight::LOST.store(true, std::sync::atomic::Ordering::Release);
                self.lost = true;
            }
            if self.lost && fence != vk::Fence::null() {
                d.destroy_fence(fence, None);
                fence = vk::Fence::null();
            }
            if let Some(e) = early {
                super::inflight::watch(super::inflight::Done {
                    serial: 0,
                    fence,
                    occl_pool: e.pool,
                    queries: e.queries,
                    occl: e.events,
                    writebacks: Vec::new(),
                    timestamps: vk::QueryPool::null(),
                    pass_labels: Vec::new(),
                    clock: Vec::new(),
                    rt_writebacks: Vec::new(),
                });
            }
            self.chunks.extend_from_slice(&cbs);
        }
    }

    /// Command buffers for vk-record, from `rec_pool` while it is not recording (it must not be used meanwhile).
    unsafe fn alloc_cbs(&mut self) {
        let info = vk::CommandBufferAllocateInfo::default().command_pool(self.rec_pool).command_buffer_count(16);
        if let Ok(cbs) = self.dev.device.allocate_command_buffers(&info) {
            self.rec_cbs.extend_from_slice(&cbs);
            self.spare_cbs.extend_from_slice(&cbs);
        }
    }

    /// A command pool for the submit being recorded.
    unsafe fn command_pool(&mut self) -> Option<vk::CommandPool> {
        let pool = self.free_pools.lock().unwrap().pop();
        pool.or_else(|| {
            let info = vk::CommandPoolCreateInfo::default().queue_family_index(self.dev.family).flags(vk::CommandPoolCreateFlags::TRANSIENT);
            self.dev.device.create_command_pool(&info, None).ok()
        })
    }

    /// The next command buffer vk-record records into (`self.cb`).
    fn next_cb(&mut self) -> Option<vk::CommandBuffer> {
        let cb = self.spare_cbs.pop()?;
        self.cb = cb;
        Some(cb)
    }

    /// A barrier between everything recorded before and after (Dev::full_barrier).
    pub(super) fn barrier(&mut self) {
        self.rec.op(record::Op::Barrier);
    }

    /// Dev::checkpoint, recorded in order.
    pub(super) fn checkpoint(&mut self, what: &'static str, args: [u64; 4]) {
        if self.dev.checkpoints.is_some() {
            self.rec.op(record::Op::Checkpoint(what, Box::new(args)));
        }
    }

    /// Dev::checkpoint_each, recorded in order.
    pub(super) fn checkpoint_each(&mut self, what: &'static str, args: [u64; 4]) {
        if self.dev.checkpoints_each {
            self.checkpoint(what, args);
        }
    }

    /// The proxy a render target that names a block-compressed texture through a view format of one block per texel
    /// renders into (None for other targets).
    unsafe fn bc_proxy(&mut self, t: &NvnTexture, r: &RtRef) -> Option<(NvnTexture, vk::ImageView, vk::Format, (u32, u32), vk::SampleCountFlags, vk::Image)> {
        let info = crate::nvn::layout::format_info(t.format)?;
        let view = crate::nvn::layout::format_info(r.view_format as i32)?;
        if info.block_w <= 1 || view.block_w != 1 || view.bytes != info.bytes {
            return None;
        }
        let fmt = texture::device_format(&self.dev, r.view_format as i32)?;
        let (d, at_level, _) = self.tex.locate(t);
        let level = r.level as u32 + at_level;
        let key = (d, level, fmt);
        if !self.bc_proxies.contains_key(&key) {
            let mut pd = d;
            pd.storage = 0;
            pd.params.width = ((d.params.width >> level).max(1) as u32).div_ceil(info.block_w) as i32;
            pd.params.height = ((d.params.height >> level).max(1) as u32).div_ceil(info.block_h) as i32;
            pd.params.depth = if d.params.target == crate::nvn::layout::NVN_TARGET_3D { (d.params.depth >> level).max(1) } else { d.params.depth };
            pd.params.levels = 1;
            pd.params.format = r.view_format as i32;
            pd.params.flags = 0;
            pd.params.stride = 0;
            let p = self.tex.create(&self.dev, &pd)?;
            println!(
                "[vulkan] rendering compressed format {} ({}x{}, level {level}) through a format {} proxy (frame {})",
                t.format,
                t.width,
                t.height,
                r.view_format,
                super::VULKAN.frames.load(std::sync::atomic::Ordering::Relaxed) + 1
            );
            self.bc_proxies.insert(key, p);
        }
        if !self.bc_pending.contains(&key) {
            self.bc_pending.push(key);
        }
        if let Some(img) = self.tex.get_desc(&self.dev, &d) {
            img.mark_gpu_write();
        }
        let p = self.bc_proxies.get_mut(&key).unwrap();
        let (extent, samples, image) = ((p.extent.width, p.extent.height), p.samples, p.image);
        let v = Textures::view(&self.dev, p, vk::ImageViewType::TYPE_2D, fmt, 0, 1, r.layer as u32, 1, [2, 3, 4, 5], None)?;
        Some((*t, v, fmt, extent, samples, image))
    }

    /// Copies the proxies the pass that just ended rendered into their compressed textures: each proxy texel is one
    /// block, so the bytes go through a buffer unchanged.
    unsafe fn resolve_bc_proxies(&mut self) {
        for key in std::mem::take(&mut self.bc_pending) {
            let (d, level, _) = key;
            let Some(info) = crate::nvn::layout::format_info(d.params.format) else { continue };
            let Some(p) = self.bc_proxies.get(&key) else { continue };
            let Some(target) = self.tex.images.get(&d) else { continue };
            let (bw, bh, depth, layers) = (p.extent.width, p.extent.height, p.extent.depth, p.layers);
            let bytes = (bw * bh * depth * layers) as usize * info.bytes as usize;
            let (pimg, timg) = (p.image, target.image);
            let (tw, th) = ((target.extent.width >> level).max(1), (target.extent.height >> level).max(1));
            let td = if target.extent.depth > 1 { (target.extent.depth >> level).max(1) } else { 1 };
            let Some((buf, off, _)) = self.arena.alloc(&self.dev, bytes) else { continue };
            let sub = |level| vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(level).layer_count(layers);
            let out = vk::BufferImageCopy::default()
                .buffer_offset(off)
                .image_subresource(sub(0))
                .image_extent(vk::Extent3D { width: bw, height: bh, depth });
            self.checkpoint("BC proxy out (blocks W, H, depth, bytes)", [bw as u64, bh as u64, depth as u64, bytes as u64]);
            self.rec.cmd(move |d, cb| d.device.cmd_copy_image_to_buffer(cb, pimg, vk::ImageLayout::GENERAL, buf, &[out]));
            self.barrier();
            let back = vk::BufferImageCopy::default()
                .buffer_offset(off)
                .buffer_row_length(bw * info.block_w)
                .buffer_image_height(bh * info.block_h)
                .image_subresource(sub(level))
                .image_extent(vk::Extent3D { width: tw, height: th, depth: td.min(depth) });
            self.checkpoint("BC proxy back (format, level, W, H)", [d.params.format as u64, level as u64, tw as u64, th as u64]);
            self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer_to_image(cb, buf, timg, vk::ImageLayout::GENERAL, &[back]));
            self.barrier();
        }
    }

    /// A texture, image, uniform or storage buffer bind (the others are ignored).
    fn bind(&mut self, c: &Cmd) {
        match *c {
            Cmd::BindTexture { stage, index, handle } => self.st.textures.set(stage, index, handle),
            Cmd::BindImage { stage, index, handle } => self.st.images.set(stage, index, handle),
            Cmd::BindUniformBuffer { stage, index, addr, size } => {
                self.st.uniforms.set(stage, index, (addr, size));
                self.uniform_gen += 1;
            }
            Cmd::BindStorageBuffer { stage, index, addr, size } => {
                self.st.storage.set(stage, index, (addr, size));
                self.storage_gen += 1;
            }
            _ => {}
        }
    }

    unsafe fn clear_color(&mut self, index: i32, rgba: [f32; 4], mask: i32) {
        if self.st.render_disabled || !self.begin_pass() {
            return;
        }
        crate::gpu::history::journal_fmt(format_args!("clear color {index} mask {mask:#x} {rgba:?}"));
        let p = self.pass.as_ref().unwrap();
        let Some(Some((_, _, nvn_fmt))) = p.colors.get(index as usize) else { return };
        let (nvn_fmt, (w, h)) = (*nvn_fmt, p.extent);
        let value = match format::kind(nvn_fmt) {
            format::Kind::Float => vk::ClearColorValue { float32: rgba },
            // The words' bits, as the hardware reads its clear registers for integer targets.
            format::Kind::Uint => vk::ClearColorValue { uint32: rgba.map(f32::to_bits) },
            format::Kind::Sint => vk::ClearColorValue { int32: rgba.map(|v| v.to_bits() as i32) },
        };
        let Some((rect, whole)) = self.clear_rect(w, h) else { return };
        if mask & 0xF != 0xF {
            self.ensure_begun();
            let Some(into) = self.pass_attachments() else { return };
            let part = masked_clear::Part::Color { target: index as usize, channels: mask as u32 & 0xF, kind: format::kind(nvn_fmt) };
            self.masked_clear(&into, part, masked_clear::Value::Color(rgba.map(f32::to_bits)), rect);
            return;
        }
        let p = self.pass.as_mut().unwrap();
        if !p.begun && whole {
            p.color_clears[index as usize] = Some(value);
            return;
        }
        self.ensure_begun();
        let a = [vk::ClearAttachment::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .color_attachment(index as u32)
            .clear_value(vk::ClearValue { color: value })];
        let r = [vk::ClearRect { rect, base_array_layer: 0, layer_count: 1 }];
        self.rec.cmd(move |d, cb| d.device.cmd_clear_attachments(cb, &a, &r));
    }

    unsafe fn clear_depth(&mut self, depth: f32, depth_mask: bool, stencil: i32, stencil_mask: i32) {
        if self.st.render_disabled || !self.begin_pass() {
            return;
        }
        crate::gpu::history::journal_fmt(format_args!("clear depth {depth} {depth_mask} stencil {stencil} {stencil_mask:#x}"));
        let p = self.pass.as_ref().unwrap();
        let Some((_, fmt)) = p.depth else { return };
        let mut aspect = vk::ImageAspectFlags::empty();
        let has = format::aspects(fmt);
        if depth_mask && has.contains(vk::ImageAspectFlags::DEPTH) {
            aspect |= vk::ImageAspectFlags::DEPTH;
        }
        if stencil_mask != 0 && has.contains(vk::ImageAspectFlags::STENCIL) {
            aspect |= vk::ImageAspectFlags::STENCIL;
        }
        if aspect.is_empty() {
            return;
        }
        let (w, h) = p.extent;
        let value = vk::ClearDepthStencilValue { depth, stencil: stencil as u32 };
        let Some((rect, whole)) = self.clear_rect(w, h) else { return };
        if aspect.contains(vk::ImageAspectFlags::STENCIL) && stencil_mask & 0xFF != 0xFF {
            self.ensure_begun();
            let Some(into) = self.pass_attachments() else { return };
            let part = masked_clear::Part::DepthStencil { depth: aspect.contains(vk::ImageAspectFlags::DEPTH) };
            self.masked_clear(&into, part, masked_clear::Value::DepthStencil(depth, stencil as u32 & 0xFF, stencil_mask as u32 & 0xFF), rect);
            return;
        }
        let p = self.pass.as_mut().unwrap();
        if !p.begun && whole {
            // Depth and stencil cleared now and then (separate calls) merge; each aspect keeps its latest value.
            let (old_mask, old) = p.depth_clear.unwrap_or((vk::ImageAspectFlags::empty(), value));
            let merged = vk::ClearDepthStencilValue {
                depth: if aspect.contains(vk::ImageAspectFlags::DEPTH) { depth } else { old.depth },
                stencil: if aspect.contains(vk::ImageAspectFlags::STENCIL) { stencil as u32 } else { old.stencil },
            };
            p.depth_clear = Some((old_mask | aspect, merged));
            return;
        }
        self.ensure_begun();
        let a = [vk::ClearAttachment::default().aspect_mask(aspect).clear_value(vk::ClearValue {
            depth_stencil: vk::ClearDepthStencilValue { depth, stencil: stencil as u32 },
        })];
        let r = [vk::ClearRect { rect, base_array_layer: 0, layer_count: 1 }];
        self.rec.cmd(move |d, cb| d.device.cmd_clear_attachments(cb, &a, &r));
    }

    /// The area a clear of a `w` x `h` pass covers: clears honor the scissor (TotK clears its Depths lit-area mask in
    /// 50x50 tiles, each with the scissor on the tile), and whether that is the whole pass. None when it is empty.
    fn clear_rect(&self, w: u32, h: u32) -> Option<(vk::Rect2D, bool)> {
        let (sx, sy, sw, sh) = self.st.scissor.unwrap_or((0, 0, w as i32, h as i32));
        let (x0, y0) = (sx.clamp(0, w as i32), sy.clamp(0, h as i32));
        let (x1, y1) = ((sx.saturating_add(sw)).clamp(0, w as i32), (sy.saturating_add(sh)).clamp(0, h as i32));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let rect = vk::Rect2D {
            offset: vk::Offset2D { x: x0, y: y0 },
            extent: vk::Extent2D { width: (x1 - x0) as u32, height: (y1 - y0) as u32 },
        };
        Some((rect, (x0, y0, x1, y1) == (0, 0, w as i32, h as i32)))
    }

    pub unsafe fn read_texture(&mut self, texture: usize, gen: u32, level: u32, layer: u32) -> Option<Texels> {
        let addr = crate::nvn::api::resolve_texture_ref(texture, gen);
        let (_, t) = crate::nvn::api::texture_snapshot(addr)?;
        let (img, at_level, at_layer) = self.tex.get(&self.dev, &t)?;
        Textures::read(&self.dev, img, t.format, level + at_level, layer + at_layer)
    }

    pub unsafe fn gpu_only_textures(&mut self, f: &mut dyn FnMut(GpuOnlyTexture)) -> usize {
        let mut skipped = 0;
        for (d, img) in &self.tex.images {
            if !img.gpu_written {
                continue;
            }
            let is3d = img.extent.depth > 1;
            for level in 0..img.levels {
                let n = if is3d { (img.extent.depth >> level).max(1) } else { img.layers };
                for layer in 0..n {
                    match Textures::read(&self.dev, img, d.params.format, level, layer) {
                        Some(texels) => f(GpuOnlyTexture { storage: d.storage, params: d.params, level, layer, texels, last_written: 0 }),
                        None => skipped += 1,
                    }
                }
            }
        }
        skipped
    }
}

#[derive(Clone, Copy)]
enum Draw {
    Arrays { first: i32, count: i32 },
    Elements { index_type: i32, count: i32, addr: u64, base_vertex: i32 },
    /// Parameters in GPU memory: `count` is the address of the draw count of a multi-draw (0: one draw), `index` the index
    /// type and the address of the index buffer.
    Indirect { index: Option<(i32, u64)>, args: u64, count: u64, max: i32, stride: i64 },
}


unsafe fn new_timestamp_pool(dev: &Dev, supported: bool) -> vk::QueryPool {
    if !supported {
        return vk::QueryPool::null();
    }
    dev.device
        .create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(CLOCK_QUERIES + gpu_clock::QUERIES), None)
        .unwrap_or(vk::QueryPool::null())
}

