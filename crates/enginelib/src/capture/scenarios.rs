// Synthetic captures: short NVN command sequences recorded through the frontend (nvn::api) as a game would record them,
// with hand-encoded Maxwell shaders (maxwell.rs) that go through sass2spv like the games'. Each scenario writes a capture
// that replay.rs runs; their references live in the repository (crates/builder/tests/gpu/<name>/).
//
// Everything a scenario makes lives in one reserved region at a fixed address, so its capture maps at the same place in
// every run. Nothing runs on a GPU here: the null backend is installed and the commands are only recorded.

use std::path::Path;

use super::maxwell::{self as mx, attr, POSITION};
use crate::nvn::api as nvn;
use crate::nvn::cmd as cmd;
use crate::nvn::state;

pub const NAMES: &[&str] = &["clear", "triangle", "blend", "depth", "scissor", "texture", "render_to_texture", "downsample", "formats", "draw_texture", "draw_texture_view", "disabled_stage", "packed_textures", "view_swizzle", "clear_texture", "clear_texture_region", "masked_clears", "vertex_bounds", "provoking_vertex", "provoking_vertex_first", "vertex_writes", "wide_lines", "geometry", "viewports", "indirect", "multi_draw_indirect", "alpha_test", "alpha_test_targets", "early_tests_discard", "sample_mask", "alpha_to_coverage", "unwritten_attributes", "disabled_attributes", "packed_integer_attributes", "depth_stencil_data", "stencil_sampling", "border_colors", "border_filters", "logic_op", "image_atomics", "rectangle", "copy_mirror", "copy_formats", "buffer_textures", "queues", "buffer_texture_writes", "render_area", "blend_float32", "copy_integer_depth", "storage_overlap", "storage_union_limit", "image_buffer_compute", "image_buffer_fragment", "image_buffer_atomic", "image_buffer_components", "buffer_texture_unaligned", "image_buffer_bounds", "virtual_unmapped"];

const BASE: usize = 0x6_0000_0000;
const OBJECTS: usize = 0x100_0000;
const POOL: usize = 0x300_0000;
const COMMAND_MEMORY: usize = 0x10_0000;

// NVN values (NVNformat, NVNdrawPrimitive, ...).
const RGBA8: i32 = 0x25;
const RGBA16F: i32 = 0x29;
const RGBA32F: i32 = 0x2E;
const R32F: i32 = 0x0A;
const RG16F: i32 = 0x11;
const RGB10A2: i32 = 0x3D;
const RGBA8_SRGB: i32 = 0x38;
const R11G11B10F: i32 = 0x3F;
const DEPTH16: i32 = 0x32;
const DEPTH24: i32 = 0x33;
const DEPTH32F: i32 = 0x34;
const DEPTH24_STENCIL8: i32 = 0x35;
const DEPTH32F_STENCIL8: i32 = 0x36;
const TRIANGLES: i32 = 4;
const LINES: i32 = 1;
const LINE_STRIP: i32 = 3;
const TARGET_2D: i32 = 1;
const TARGET_BUFFER: i32 = crate::nvn::layout::NVN_TARGET_BUFFER;
const TARGET_RECTANGLE: i32 = crate::nvn::layout::NVN_TARGET_RECTANGLE;
const TARGET_2D_MULTISAMPLE: i32 = crate::nvn::layout::NVN_TARGET_2D_MULTISAMPLE;
const TEXTURE_COMPRESSIBLE: i32 = 0x8;
const STAGE_FRAGMENT: i32 = 1;
const STAGE_COMPUTE: i32 = 5;
const STAGE_BITS_COMPUTE: i32 = 0x20;
/// Order primitives and fragments, invalidate textures.
const BARRIER_ALL: i32 = 0x13;
const STAGES_VERTEX_FRAGMENT: i32 = 0x3;
const STAGES_VERTEX_GEOMETRY_FRAGMENT: i32 = 0x7;
const BLEND_ONE: i32 = 2;
const BLEND_SRC_ALPHA: i32 = 5;
const BLEND_ONE_MINUS_SRC_ALPHA: i32 = 6;
const BLEND_ADD: i32 = 1;
const DEPTH_LESS: i32 = 2;
const STENCIL_EQUAL: i32 = 3;

struct Env {
    next: usize,
    pool_next: usize,
    device: usize,
    pool: usize,
    cmd: usize,
    texture_pool: usize,
    sampler_pool: usize,
    next_texture_id: i32,
    /// Mip levels of the textures made next.
    levels: i32,
    handles: Vec<u64>,
    /// The queue the lists being recorded are submitted to, the queue the last one went to, and the queues seen.
    queue: u64,
    last_queue: Option<u64>,
    queues_seen: Vec<u64>,
}

impl Env {
    unsafe fn new() -> Result<Env, String> {
        crate::platform::os::reserve(crate::platform::os::At::Exactly(BASE), OBJECTS + POOL)
            .map_err(|e| format!("scenario memory at {BASE:#x}: {e}"))?;
        crate::platform::os::commit(BASE, OBJECTS + POOL, crate::platform::os::Prot::ReadWrite).map_err(|e| e.to_string())?;
        let mut e = Env {
            next: BASE,
            pool_next: 0,
            device: 0,
            pool: 0,
            cmd: 0,
            texture_pool: 0,
            sampler_pool: 0,
            next_texture_id: 16,
            levels: 1,
            handles: Vec::new(),
            queue: 1,
            last_queue: None,
            queues_seen: Vec::new(),
        };
        e.device = e.alloc(0x100);
        let builder = e.alloc(0x100) as *mut nvn::NvnMemoryPoolBuilder;
        nvn::hle_nvnMemoryPoolBuilderSetDefaults(builder);
        nvn::hle_nvnMemoryPoolBuilderSetDevice(builder, e.device);
        nvn::hle_nvnMemoryPoolBuilderSetStorage(builder, BASE + OBJECTS, POOL);
        // CPU_UNCACHED | GPU_CACHED | SHADER_CODE
        nvn::hle_nvnMemoryPoolBuilderSetFlags(builder, 0x2 | 0x20 | 0x40);
        e.pool = e.alloc(0x100);
        if nvn::hle_nvnMemoryPoolInitialize(e.pool as *mut nvn::NvnMemoryPool, builder) == 0 {
            return Err("memory pool".into());
        }
        e.cmd = e.alloc(0x100);
        nvn::hle_nvnCommandBufferInitialize(e.cmd as *mut nvn::NvnCommandBuffer, e.device);
        let (off, _) = e.pool_alloc(COMMAND_MEMORY, 0x1000);
        nvn::hle_nvnCommandBufferAddCommandMemory(
            e.cmd as *mut nvn::NvnCommandBuffer,
            e.pool as *const nvn::NvnMemoryPool,
            off as i64,
            COMMAND_MEMORY,
        );
        let control = e.alloc(0x10000);
        nvn::hle_nvnCommandBufferAddControlMemory(e.cmd as *mut nvn::NvnCommandBuffer, control as *mut _, 0x10000);
        let (off, _) = e.pool_alloc(0x8000, 0x20);
        e.texture_pool = e.alloc(0x100);
        nvn::hle_nvnTexturePoolInitialize(e.texture_pool as *mut nvn::NvnTexturePool, e.pool, off, 1024);
        let (off, _) = e.pool_alloc(0x8000, 0x20);
        e.sampler_pool = e.alloc(0x100);
        nvn::hle_nvnSamplerPoolInitialize(e.sampler_pool as *mut nvn::NvnSamplerPool, e.pool, off, 1024);
        Ok(e)
    }

    /// Zeroed object memory (CPU side: NVN objects, state, builders).
    fn alloc(&mut self, size: usize) -> usize {
        let a = (self.next + 0xFF) & !0xFF;
        assert!(a + size <= BASE + OBJECTS, "scenario object memory");
        self.next = a + size;
        a
    }

    /// Pool memory: (offset in the pool, address).
    fn pool_alloc(&mut self, size: usize, align: usize) -> (usize, usize) {
        let off = (self.pool_next + align - 1) / align * align;
        assert!(off + size <= POOL, "scenario pool memory");
        self.pool_next = off + size;
        (off, BASE + OBJECTS + off)
    }

    /// Pool memory holding `bytes`: its address.
    unsafe fn data(&mut self, bytes: &[u8], align: usize) -> usize {
        let (_, a) = self.pool_alloc(bytes.len(), align);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, bytes.len());
        a
    }

    unsafe fn texture(&mut self, w: i32, h: i32, format: i32, flags: i32) -> usize {
        self.texture_ms(w, h, format, flags, 1)
    }

    /// A multisample texture when `samples` > 1.
    unsafe fn texture_ms(&mut self, w: i32, h: i32, format: i32, flags: i32, samples: i32) -> usize {
        self.texture_mode(w, h, format, flags, samples, 0)
    }

    /// A texture with the depth/stencil mode `mode` (0 depth, 1 stencil).
    unsafe fn texture_mode(&mut self, w: i32, h: i32, format: i32, flags: i32, samples: i32, mode: i32) -> usize {
        self.texture_with(w, h, format, flags, samples, |b| nvn::hle_nvnTextureBuilderSetDepthStencilMode(b, mode))
    }

    /// A texture whose builder `set` changes last.
    unsafe fn texture_with(&mut self, w: i32, h: i32, format: i32, flags: i32, samples: i32, set: impl FnOnce(*mut nvn::NvnTextureBuilder)) -> usize {
        let b = self.alloc(0x100) as *mut nvn::NvnTextureBuilder;
        nvn::hle_nvnTextureBuilderSetDefaults(b);
        nvn::hle_nvnTextureBuilderSetDevice(b, self.device);
        nvn::hle_nvnTextureBuilderSetTarget(b, if samples > 1 { TARGET_2D_MULTISAMPLE } else { TARGET_2D });
        nvn::hle_nvnTextureBuilderSetSamples(b, samples);
        nvn::hle_nvnTextureBuilderSetWidth(b, w);
        nvn::hle_nvnTextureBuilderSetHeight(b, h);
        nvn::hle_nvnTextureBuilderSetFormat(b, format);
        nvn::hle_nvnTextureBuilderSetFlags(b, flags);
        nvn::hle_nvnTextureBuilderSetLevels(b, self.levels);
        set(b);
        let size = nvn::hle_nvnTextureBuilderGetStorageSize(b);
        let align = nvn::hle_nvnTextureBuilderGetStorageAlignment(b).max(0x200);
        let (off, _) = self.pool_alloc(size, align);
        nvn::hle_nvnTextureBuilderSetStorage(b, self.pool, off as i64);
        let t = self.alloc(0x100);
        assert!(nvn::hle_nvnTextureInitialize(t as *mut nvn::NvnTexture, b) != 0, "texture");
        t
    }

    /// A texture registered in the texture pool with a nearest-filtering sampler: its handle.
    unsafe fn sampled(&mut self, tex: usize) -> u64 {
        self.sampled_as(tex, None)
    }

    /// `sampled` with an NVN wrap mode for every axis and a border color.
    unsafe fn sampled_with(&mut self, tex: usize, wrap: i32, border: [f32; 4]) -> u64 {
        self.sampler_handle(tex, 0, [wrap; 3], border, (0, 0))
    }

    /// `sampled_with` with a wrap mode per axis and the min / mag filters (NVN values).
    unsafe fn sampled_filtered(&mut self, tex: usize, wrap: [i32; 3], border: [f32; 4], filters: (i32, i32)) -> u64 {
        self.sampler_handle(tex, 0, wrap, border, filters)
    }

    /// `sampled`, through a view that names the depth/stencil mode `mode`.
    unsafe fn sampled_as(&mut self, tex: usize, mode: Option<i32>) -> u64 {
        let view = mode.map_or(0, |mode| self.view(|v| nvn::hle_nvnTextureViewSetDepthStencilMode(v, mode)));
        self.sampled_view(tex, view, 7, [0.0; 4])
    }

    /// A texture view of the defaults and what `set` gives it.
    unsafe fn view(&mut self, set: impl FnOnce(*mut nvn::NvnTextureView)) -> usize {
        let v = self.alloc(0x40);
        nvn::hle_nvnTextureViewSetDefaults(v as *mut nvn::NvnTextureView);
        set(v as *mut nvn::NvnTextureView);
        v
    }

    /// `sampled_with` through the view at `view` (0: none).
    unsafe fn sampled_view(&mut self, tex: usize, view: usize, wrap: i32, border: [f32; 4]) -> u64 {
        self.sampler_handle(tex, view, [wrap; 3], border, (0, 0))
    }

    unsafe fn sampler_handle(&mut self, tex: usize, view: usize, wrap: [i32; 3], border: [f32; 4], filters: (i32, i32)) -> u64 {
        let id = self.next_texture_id;
        self.next_texture_id += 1;
        nvn::hle_nvnTexturePoolRegisterTexture(
            self.texture_pool as *const nvn::NvnTexturePool,
            id,
            tex as *const nvn::NvnTexture,
            view as *const (),
        );
        let sb = self.alloc(0x100) as *mut nvn::NvnSamplerBuilder;
        nvn::hle_nvnSamplerBuilderSetDefaults(sb);
        nvn::hle_nvnSamplerBuilderSetDevice(sb, self.device);
        nvn::hle_nvnSamplerBuilderSetMinMagFilter(sb, filters.0, filters.1);
        nvn::hle_nvnSamplerBuilderSetWrapMode(sb, wrap[0], wrap[1], wrap[2]);
        nvn::hle_nvnSamplerBuilderSetBorderColor(sb, border.as_ptr());
        let s = self.alloc(0x100);
        nvn::hle_nvnSamplerInitialize(s as *mut nvn::NvnSampler, sb);
        nvn::hle_nvnSamplerPoolRegisterSampler(self.sampler_pool as *const nvn::NvnSamplerPool, id, s as *const nvn::NvnSampler);
        state::hle_nvnDeviceGetTextureHandle(self.device as *const u8, id, id)
    }

    /// Writes level 0 of a 2D texture from tightly packed texels, in its guest layout.
    unsafe fn fill(&mut self, tex: usize, texels: &[u8]) {
        self.fill_level(tex, 0, texels);
    }

    /// `fill` for mip level `level`.
    unsafe fn fill_level(&mut self, tex: usize, level: usize, texels: &[u8]) {
        let t = &*(tex as *const nvn::NvnTexture);
        let p = crate::nvn::layout::TextureParams {
            target: t.target,
            width: t.width,
            height: t.height,
            depth: t.depth,
            levels: t.levels,
            format: t.format,
            flags: t.flags,
            samples: t.samples,
            stride: t.stride,
        };
        let (w, h) = ((t.width >> level).max(1), (t.height >> level).max(1));
        crate::nvn::layout::write_texels_2d(t.storage as *mut u8, 0, &p, level, 0, 0, w, h, texels.as_ptr());
    }

    unsafe fn program(&mut self, vertex: &[u8], fragment: &[u8]) -> usize {
        self.program_of(&[vertex, fragment])
    }

    unsafe fn program_of(&mut self, shaders: &[&[u8]]) -> usize {
        self.program_with(shaders, 0)
    }

    /// A program whose fragment stage asks for early fragment tests.
    unsafe fn program_early(&mut self, vertex: &[u8], fragment: &[u8]) -> usize {
        let mut control = [0u32; 0x780 / 4];
        control[0] = 0x9876_1234;
        control[0x20 / 4] = 0x71C;
        control[0x718 / 4] = 1;
        let control = self.data(std::slice::from_raw_parts(control.as_ptr() as *const u8, 0x780), 0x100);
        self.program_with(&[vertex, fragment], control)
    }

    /// `control`: the control section of the second stage, or 0.
    unsafe fn program_with(&mut self, shaders: &[&[u8]], control: usize) -> usize {
        let stages = self.alloc(0x40) as *mut u64;
        for (i, code) in shaders.iter().enumerate() {
            *stages.add(2 * i) = self.data(code, 0x100) as u64;
            *stages.add(2 * i + 1) = if i == 1 { control as u64 } else { 0 };
        }
        let p = self.alloc(0x100);
        nvn::hle_nvnProgramInitialize(p as *mut nvn::NvnProgram, self.device);
        assert!(nvn::hle_nvnProgramSetShaders(p as *mut nvn::NvnProgram, shaders.len() as i32, stages) != 0, "program");
        p
    }

    /// A compute program of one shader and its control section.
    unsafe fn compute_program(&mut self, code: &[u8], control: &[u8]) -> usize {
        let stages = self.alloc(0x40) as *mut u64;
        *stages = self.data(code, 0x100) as u64;
        *stages.add(1) = self.data(control, 0x100) as u64;
        let p = self.alloc(0x100);
        nvn::hle_nvnProgramInitialize(p as *mut nvn::NvnProgram, self.device);
        assert!(nvn::hle_nvnProgramSetShaders(p as *mut nvn::NvnProgram, 1, stages) != 0, "program");
        p
    }

    /// A texture registered as a storage image: its handle.
    unsafe fn image(&mut self, tex: usize) -> u64 {
        let id = self.next_texture_id;
        self.next_texture_id += 1;
        nvn::hle_nvnTexturePoolRegisterImage(self.texture_pool as *const nvn::NvnTexturePool, id, tex as *const nvn::NvnTexture, std::ptr::null());
        state::hle_nvnDeviceGetImageHandle(self.device as *const u8, id)
    }

    fn begin(&mut self) {
        unsafe { nvn::hle_nvnCommandBufferBeginRecording(self.cmd as *mut nvn::NvnCommandBuffer) };
    }

    fn end(&mut self) {
        let h = unsafe { nvn::hle_nvnCommandBufferEndRecording(self.cmd as *mut nvn::NvnCommandBuffer) };
        if self.last_queue != Some(self.queue) {
            // As nvnQueueSubmitCommands names the queue when it changes.
            let new = !self.queues_seen.contains(&self.queue);
            self.queues_seen.push(self.queue);
            self.last_queue = Some(self.queue);
            let switch = nvn::new_command_handle();
            let op = super::format::Op { name: "nvnQueueSubmitCommands".into(), typed: Some(cmd::Cmd::Queue { queue: self.queue, new }), args: None };
            nvn::insert_command_list(switch, vec![op]);
            self.handles.push(switch);
        }
        self.handles.push(h);
    }

    unsafe fn targets(&mut self, colors: &[usize], depth: usize) {
        let list = self.alloc(8 * colors.len().max(1)) as *mut usize;
        for (i, &c) in colors.iter().enumerate() {
            *list.add(i) = c;
        }
        cmd::hle_nvnCommandBufferSetRenderTargets(self.cmd, colors.len() as i32, list, std::ptr::null(), depth, std::ptr::null());
    }

    unsafe fn clear(&mut self, index: i32, rgba: [f32; 4]) {
        cmd::hle_nvnCommandBufferClearColor(self.cmd, index, rgba.as_ptr(), 0xF);
    }

    unsafe fn viewport(&mut self, x: i32, y: i32, w: i32, h: i32) {
        cmd::hle_nvnCommandBufferSetViewport(self.cmd, x, y, w, h);
        cmd::hle_nvnCommandBufferSetScissor(self.cmd, x, y, w, h);
    }

    /// Default blend, color, channel mask, depth / stencil, polygon and multisample state.
    unsafe fn default_state(&mut self) {
        let blend = self.alloc(0x40) as *mut state::BlendState;
        state::hle_nvnBlendStateSetDefaults(blend);
        cmd::hle_nvnCommandBufferBindBlendState(self.cmd, blend as *const u64);
        self.color_state(false);
        let mask = self.alloc(0x40) as *mut state::ChannelMaskState;
        state::hle_nvnChannelMaskStateSetDefaults(mask);
        cmd::hle_nvnCommandBufferBindChannelMaskState(self.cmd, mask as *const u32);
        self.depth_state(false, DEPTH_LESS);
        let poly = self.alloc(0x40) as *mut state::PolygonState;
        state::hle_nvnPolygonStateSetDefaults(poly);
        cmd::hle_nvnCommandBufferBindPolygonState(self.cmd, poly as *const u32);
        let ms = self.alloc(0x40) as *mut state::MultisampleState;
        state::hle_nvnMultisampleStateSetDefaults(ms);
        cmd::hle_nvnCommandBufferBindMultisampleState(self.cmd, ms as *const u64);
    }

    unsafe fn color_state(&mut self, blend: bool) {
        let s = self.alloc(0x40) as *mut state::ColorState;
        state::hle_nvnColorStateSetDefaults(s);
        state::hle_nvnColorStateSetBlendEnable(s, 0, blend as u32);
        cmd::hle_nvnCommandBufferBindColorState(self.cmd, s as *const u32);
    }

    unsafe fn blend(&mut self, src: i32, dst: i32) {
        let s = self.alloc(0x40) as *mut state::BlendState;
        state::hle_nvnBlendStateSetDefaults(s);
        state::hle_nvnBlendStateSetBlendTarget(s, 0);
        state::hle_nvnBlendStateSetBlendFunc(s, src, dst, src, dst);
        state::hle_nvnBlendStateSetBlendEquation(s, BLEND_ADD, BLEND_ADD);
        cmd::hle_nvnCommandBufferBindBlendState(self.cmd, s as *const u64);
        self.color_state(true);
    }

    unsafe fn depth_state(&mut self, test: bool, func: i32) {
        let s = self.alloc(0x40) as *mut state::DepthStencilState;
        state::hle_nvnDepthStencilStateSetDefaults(s);
        state::hle_nvnDepthStencilStateSetDepthTestEnable(s, test as u32);
        state::hle_nvnDepthStencilStateSetDepthWriteEnable(s, test as u32);
        state::hle_nvnDepthStencilStateSetDepthFunc(s, func);
        cmd::hle_nvnCommandBufferBindDepthStencilState(self.cmd, s as *const u64);
    }

    /// Vertices of two float4 attributes (position, then a varying), interleaved: binds them and the matching
    /// attribute and stream state.
    unsafe fn vertices(&mut self, v: &[[f32; 8]]) {
        let bytes: Vec<u8> = v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let addr = self.data(&bytes, 0x100);
        let attribs = self.alloc(0x40) as *mut state::VertexAttribState;
        for i in 0..2 {
            let a = attribs.add(i);
            state::hle_nvnVertexAttribStateSetDefaults(a);
            state::hle_nvnVertexAttribStateSetFormat(a, RGBA32F, i as isize * 16);
            state::hle_nvnVertexAttribStateSetStreamIndex(a, 0);
        }
        cmd::hle_nvnCommandBufferBindVertexAttribState(self.cmd, 2, attribs as *const u32);
        let stream = self.alloc(0x40) as *mut state::VertexStreamState;
        state::hle_nvnVertexStreamStateSetDefaults(stream);
        state::hle_nvnVertexStreamStateSetStride(stream, 32);
        cmd::hle_nvnCommandBufferBindVertexStreamState(self.cmd, 1, stream as *const u64);
        cmd::hle_nvnCommandBufferBindVertexBuffer(self.cmd, 0, addr as u64, bytes.len());
    }

    /// Positions in stream 0 and, in stream 1, varyings of which only the first `bound` are bound; one varying per
    /// vertex, or per `divisor` instances.
    unsafe fn split_vertices(&mut self, positions: &[[f32; 4]], varyings: &[[f32; 4]], bound: usize, divisor: i32) {
        let attribs = self.alloc(0x40) as *mut state::VertexAttribState;
        let streams = self.alloc(0x40) as *mut state::VertexStreamState;
        for i in 0..2 {
            let a = attribs.add(i);
            state::hle_nvnVertexAttribStateSetDefaults(a);
            state::hle_nvnVertexAttribStateSetFormat(a, RGBA32F, 0);
            state::hle_nvnVertexAttribStateSetStreamIndex(a, i as i32);
            let s = streams.add(i);
            state::hle_nvnVertexStreamStateSetDefaults(s);
            state::hle_nvnVertexStreamStateSetStride(s, 16);
        }
        state::hle_nvnVertexStreamStateSetDivisor(streams.add(1), divisor);
        cmd::hle_nvnCommandBufferBindVertexAttribState(self.cmd, 2, attribs as *const u32);
        cmd::hle_nvnCommandBufferBindVertexStreamState(self.cmd, 2, streams as *const u64);
        for (i, (v, n)) in [(positions, positions.len()), (varyings, bound)].into_iter().enumerate() {
            let bytes: Vec<u8> = v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
            let addr = self.data(&bytes, 0x100);
            cmd::hle_nvnCommandBufferBindVertexBuffer(self.cmd, i as i32, addr as u64, n * 16);
        }
    }

    /// Line primitives of `mode` (LINES / LINE_STRIP) `width` pixels wide.
    unsafe fn draw_lines(&mut self, program: usize, mode: i32, width: f32, v: &[[f32; 8]]) {
        cmd::hle_nvnCommandBufferBindProgram(self.cmd, program, STAGES_VERTEX_FRAGMENT);
        self.vertices(v);
        cmd::hle_typed_cb_SetLineWidth(self.cmd, width);
        cmd::hle_nvnCommandBufferDrawArrays(self.cmd, mode, 0, v.len() as i32);
    }

    unsafe fn draw(&mut self, program: usize, v: &[[f32; 8]]) {
        cmd::hle_nvnCommandBufferBindProgram(self.cmd, program, STAGES_VERTEX_FRAGMENT);
        self.vertices(v);
        cmd::hle_nvnCommandBufferDrawArrays(self.cmd, TRIANGLES, 0, v.len() as i32);
    }
}

/// Position (x, y, z, 1) and a varying.
fn vtx(x: f32, y: f32, z: f32, v: [f32; 4]) -> [f32; 8] {
    [x, y, z, 1.0, v[0], v[1], v[2], v[3]]
}

/// Two triangles covering [x0, x1] x [y0, y1] in clip space at depth z, with one varying for every corner.
fn quad(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, v: [f32; 4]) -> Vec<[f32; 8]> {
    vec![
        vtx(x0, y0, z, v),
        vtx(x1, y0, z, v),
        vtx(x0, y1, z, v),
        vtx(x1, y0, z, v),
        vtx(x1, y1, z, v),
        vtx(x0, y1, z, v),
    ]
}

/// A quad whose varying is its texture coordinate (0..1 over the quad).
fn uv_quad(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<[f32; 8]> {
    quad_uv(x0, y0, x1, y1, 0.0, 1.0)
}

/// A quad whose texture coordinate runs from `a` to `b` on both axes.
fn quad_uv(x0: f32, y0: f32, x1: f32, y1: f32, a: f32, b: f32) -> Vec<[f32; 8]> {
    let c = |x: f32, y: f32, u: f32, v: f32| vtx(x, y, 0.0, [u, v, 0.0, 1.0]);
    vec![c(x0, y0, a, a), c(x1, y0, b, a), c(x0, y1, a, b), c(x1, y0, b, a), c(x1, y1, b, b), c(x0, y1, a, b)]
}

/// Vertex shader: position from attribute 0, varying 0 from attribute 1.
fn passthrough_vs() -> Vec<u8> {
    mx::vertex(&[mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ast(POSITION, 0, 4), mx::ast(attr(0), 4, 4), mx::exit()])
}

/// passthrough_vs that names viewport `index`.
fn viewport_vs(index: u32) -> Vec<u8> {
    const VIEWPORT_INDEX: u64 = 0x68;
    mx::vertex(&[mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::mov32i(8, index), mx::ast(VIEWPORT_INDEX, 8, 1), mx::ast(POSITION, 0, 4), mx::ast(attr(0), 4, 4), mx::exit()])
}

/// Geometry shader: the triangle's vertices and a fourth, (0.9, -0.9), as one strip, then a white triangle of its own.
fn added_triangles_gs() -> Vec<u8> {
    let mut code = Vec::new();
    for i in 0..3 {
        code.extend([mx::mov32i(8, i), mx::ald_of(0, POSITION, 8, 4), mx::ald_of(4, attr(0), 8, 4), mx::ast(POSITION, 0, 4), mx::ast(attr(0), 4, 4), mx::out_emit(false)]);
    }
    let mut own = |[x, y]: [f32; 2], rgb: [f32; 3], cut: bool| {
        code.extend([x, y, 0.0, 1.0, rgb[0], rgb[1], rgb[2], 1.0].iter().zip(0..).map(|(&f, r)| mx::movf(r, f)));
        code.extend([mx::ast(POSITION, 0, 4), mx::ast(attr(0), 4, 4), mx::out_emit(cut)]);
    };
    own([0.9, -0.9], [0.0, 0.0, 1.0], true);
    own([-0.5, 0.9], [1.0; 3], false);
    own([0.5, 0.9], [1.0; 3], false);
    own([0.0, 0.5], [1.0; 3], true);
    code.push(mx::exit());
    mx::geometry(&code, 7)
}

/// Fragment shader: color target 0 = varying 0.
fn varying_fs() -> Vec<u8> {
    varying_fs_as(mx::IMAP_PERSPECTIVE)
}

/// varying_fs with the interpolation `imap`.
fn varying_fs_as(imap: u8) -> Vec<u8> {
    mx::fragment(
        &[mx::ipa(0, attr(0)), mx::ipa(1, attr(0) + 4), mx::ipa(2, attr(0) + 8), mx::ipa(3, attr(0) + 12), mx::exit()],
        &[(0, imap)],
        0xF,
    )
}

/// Fragment shader that discards every fragment, after reading `reads` components of varying 0.
fn discarding_fs(reads: u64) -> Vec<u8> {
    let mut code: Vec<u64> = (0..reads).map(|i| mx::ipa(i, attr(0) + 4 * i)).collect();
    code.extend([mx::kil(), mx::exit()]);
    mx::fragment(&code, &[(0, mx::IMAP_PERSPECTIVE)], 0xF)
}

/// Fragment shader: color target 0 = the texture bound at fragment slot 0, sampled at varying 0's xy.
fn texture_fs() -> Vec<u8> {
    mx::fragment(&[mx::ipa(4, attr(0)), mx::ipa(5, attr(0) + 4), mx::texs_2d(0, 2, 4, 5, 8), mx::exit()], &[(0, mx::IMAP_PERSPECTIVE)], 0xF)
}

/// Draws one quad per texel index, each showing that texel of the buffer texture `handle` (integers as value / 32).
unsafe fn show_buffer_texels(e: &mut Env, handle: u64, indices: &[u32], integer: bool) {
    for (n, &index) in indices.iter().enumerate() {
        let code: Vec<u64> = if integer {
            vec![mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8), mx::u2f(0, 0), mx::fmul32i(0, 0, 1.0 / 32.0), mx::movf(1, 0.0), mx::movf(2, 0.0), mx::movf(3, 1.0), mx::exit()]
        } else {
            vec![mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8), mx::exit()]
        };
        let p = e.program(&passthrough_vs(), &mx::fragment(&code, &[], 0xF));
        cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
        let w = 1.9 / indices.len() as f32;
        let x = -0.95 + n as f32 * w;
        e.draw(p, &quad_uv(x, -0.5, x + w * 0.9, 0.5, 0.0, 1.0));
    }
}

unsafe fn build(name: &str, e: &mut Env) -> Result<(usize, Vec<(usize, usize)>), String> {
    let size = 64;
    Ok(match name {
        // Clears of two targets, of two formats.
        "clear" => {
            let a = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let b = e.texture(size, size, RGBA16F, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[a], 0);
            e.clear(0, [0.25, 0.5, 0.75, 1.0]);
            e.targets(&[b], 0);
            e.clear(0, [2.0, -1.0, 0.5, 0.25]);
            e.end();
            (a, vec![])
        }
        // ClearTexture: a whole texture, then regions of it, one up to its corner.
        "clear_texture" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            let clear = |region: [i32; 6], rgba: [f32; 4]| cmd::hle_typed_cb_ClearTexture(e.cmd, t, std::ptr::null(), region.as_ptr(), rgba.as_ptr(), 0xF);
            clear([0, 0, 0, size, size, 1], [0.0, 0.0, 0.5, 1.0]);
            clear([8, 4, 0, 24, 12, 1], [1.0, 0.0, 0.0, 1.0]);
            clear([20, 10, 0, 8, 40, 1], [0.0, 1.0, 0.0, 0.5]);
            clear([48, 56, 0, 16, 8, 1], [1.0, 1.0, 0.0, 1.0]);
            e.end();
            (t, vec![])
        }
        // ClearTexture of regions of a depth texture and of a block-compressed one: only the regions change. The left half
        // draws at a depth that passes where the depth texture kept its clear, the right half shows the compressed texture.
        "clear_texture_region" => {
            const BC1: i32 = 65;
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let ds = e.texture(size, size, DEPTH32F, TEXTURE_COMPRESSIBLE);
            let bc = e.texture(size / 2, size, BC1, 0);
            // Green blocks: color0 RGB565 0x07E0, every texel index 0.
            let green = [0xE0u8, 0x07, 0, 0, 0, 0, 0, 0];
            e.fill(bc, &green.repeat((size as usize / 2 / 4) * (size as usize / 4)));
            let p = e.program(&passthrough_vs(), &varying_fs());
            let pt = e.program(&passthrough_vs(), &texture_fs());
            let handle = e.sampled(bc);
            e.begin();
            let clear = |t: usize, region: [i32; 6], words: [u32; 4]| {
                let value = words.map(f32::from_bits);
                cmd::hle_typed_cb_ClearTexture(e.cmd, t, std::ptr::null(), region.as_ptr(), value.as_ptr(), 0xF)
            };
            clear(ds, [0, 0, 0, size, size, 1], [1.0f32.to_bits(), 0, 0, 0]);
            clear(ds, [4, 8, 0, 20, 16, 1], [0.25f32.to_bits(), 0, 0, 0]);
            clear(ds, [10, 40, 0, 18, 10, 1], [0.25f32.to_bits(), 0, 0, 0]);
            // Red blocks: color0 0xF800. Block-aligned, unaligned (the blocks it touches), and at the level's edge.
            let red = [0xF800, 0, 0, 0];
            clear(bc, [4, 8, 0, 12, 16, 1], red);
            clear(bc, [18, 42, 0, 9, 9, 1], red);
            clear(bc, [28, 56, 0, 8, 8, 1], red);
            e.targets(&[t], ds);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            e.depth_state(true, DEPTH_LESS);
            e.draw(p, &quad(-1.0, -1.0, 0.0, 1.0, 0.6, [0.0, 1.0, 0.0, 1.0]));
            e.depth_state(false, DEPTH_LESS);
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
            e.draw(pt, &uv_quad(0.0, -1.0, 1.0, 1.0));
            e.end();
            (t, vec![])
        }
        // Clears of some channels: of a target, whole and in a scissor, and of a texture's region; of some stencil bits.
        "masked_clears" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let ds = e.texture(size, size, DEPTH24_STENCIL8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], ds);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferClearDepthStencil(e.cmd, 0.25, 1, 0xFF, 0xFF);
            cmd::hle_nvnCommandBufferClearColor(e.cmd, 0, [1.0f32, 1.0, 1.0, 0.25].as_ptr(), 0x8);
            cmd::hle_nvnCommandBufferSetScissor(e.cmd, 8, 4, 24, 12);
            cmd::hle_nvnCommandBufferClearColor(e.cmd, 0, [1.0f32, 1.0, 1.0, 1.0].as_ptr(), 0x1);
            cmd::hle_nvnCommandBufferClearDepthStencil(e.cmd, 0.75, 1, 0, 0x0F);
            // Drawn only where the stencil kept its high bits and lost its low ones, and the depth is the second clear's.
            cmd::hle_nvnCommandBufferSetScissor(e.cmd, 0, 0, size, size);
            let s = e.alloc(0x40) as *mut state::DepthStencilState;
            state::hle_nvnDepthStencilStateSetDefaults(s);
            state::hle_nvnDepthStencilStateSetDepthTestEnable(s, 1);
            state::hle_nvnDepthStencilStateSetDepthFunc(s, DEPTH_LESS);
            state::hle_nvnDepthStencilStateSetStencilTestEnable(s, 1);
            state::hle_nvnDepthStencilStateSetStencilFunc(s, 3, STENCIL_EQUAL);
            cmd::hle_nvnCommandBufferBindDepthStencilState(e.cmd, s as *const u64);
            cmd::hle_typed_cb_SetStencilRef(e.cmd, 3, 0xF0);
            cmd::hle_typed_cb_SetStencilValueMask(e.cmd, 3, 0xFF);
            e.draw(p, &quad(-1.0, -1.0, -0.375, 1.0, 0.0, [1.0, 0.5, 0.0, 1.0]));
            let region = [20i32, 10, 0, 8, 40, 1];
            cmd::hle_typed_cb_ClearTexture(e.cmd, t, std::ptr::null(), region.as_ptr(), [1.0f32, 1.0, 1.0, 1.0].as_ptr(), 0x2);
            e.end();
            (t, vec![])
        }
        // Vertex fetches past the bound size read zeros, not the memory after it: the second triangle's colors, then those
        // of an instance past a stream that steps every second instance.
        "vertex_bounds" => {
            const BOUND: [f32; 4] = [1.0, 1.0, 0.0, 1.0];
            const PAST: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            // The quad's second triangle lies FAR vertices in: past what is bound, and past any padding a copy of it has.
            const FAR: usize = 16;
            let corners: Vec<[f32; 4]> = quad(-0.8, -0.8, 0.8, 0.8, 0.0, BOUND).iter().map(|v| [v[0], v[1], v[2], v[3]]).collect();
            let mut positions = vec![[1.0f32; 4]; FAR + 3];
            positions[..3].copy_from_slice(&corners[..3]);
            positions[FAR..].copy_from_slice(&corners[3..]);
            let mut colors = vec![PAST; FAR + 3];
            colors[..3].fill(BOUND);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_FRAGMENT);
            e.viewport(0, 0, size / 2, size);
            e.split_vertices(&positions, &colors, 3, 0);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, 0, 3);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, FAR as i32, 3);
            e.split_vertices(&corners, &[BOUND, PAST, PAST, PAST], 1, 2);
            for instance in 0..2 {
                e.viewport(size / 2, instance * size / 2, size / 2, size / 2);
                cmd::hle_typed_cb_DrawArraysInstanced(e.cmd, TRIANGLES, 0, 6, instance, 1);
            }
            e.end();
            (t, vec![])
        }
        // A flat input is the primitive's last vertex's (its first's when the game sets that), in each mode that shares
        // vertices between primitives.
        "provoking_vertex" | "provoking_vertex_first" => {
            const COLORS: [[f32; 4]; 6] = [
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
                [0.0, 1.0, 1.0, 1.0],
                [1.0, 0.0, 1.0, 1.0],
            ];
            const AROUND: [(f32, f32); 4] = [(-0.9, -0.9), (0.9, -0.9), (0.9, 0.9), (-0.9, 0.9)];
            const ZIGZAG: [(f32, f32); 6] = [(-0.9, -0.9), (-0.9, 0.9), (0.0, -0.9), (0.0, 0.9), (0.9, -0.9), (0.9, 0.9)];
            // Lists, strips, fans, quads and quad strips.
            let draws: [(i32, &[(f32, f32)]); 5] = [(TRIANGLES, &ZIGZAG[..3]), (5, &ZIGZAG), (6, &AROUND), (7, &AROUND), (8, &ZIGZAG)];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs_as(mx::IMAP_CONSTANT));
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_FRAGMENT);
            if name == "provoking_vertex_first" {
                cmd::hle_typed_cb_SetProvokingVertexMode(e.cmd, 0);
            }
            for (i, (mode, at)) in draws.into_iter().enumerate() {
                let i = i as i32;
                e.viewport(i % 2 * size / 2, i / 2 * 20, size / 2, 20);
                let v: Vec<[f32; 8]> = at.iter().zip(COLORS).map(|(&(x, y), c)| vtx(x, y, 0.0, c)).collect();
                e.vertices(&v);
                cmd::hle_nvnCommandBufferDrawArrays(e.cmd, mode, 0, v.len() as i32);
            }
            e.end();
            (t, vec![])
        }
        // Attachments of different sizes: drawing is clipped to the smallest of them, whether that is another colour target or the
        // depth buffer. A full-target quad over a target with a half-size colour attachment, then one with a half-size depth buffer.
        "render_area" => {
            let p = e.program(&passthrough_vs(), &varying_fs());
            let mut first = 0;
            for with_depth in [false, true] {
                let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
                if first == 0 {
                    first = t;
                }
                e.begin();
                if with_depth {
                    let d = e.texture(size / 2, size / 2, DEPTH32F, TEXTURE_COMPRESSIBLE);
                    e.targets(&[t], d);
                } else {
                    let small = e.texture(size / 2, size / 2, RGBA8, TEXTURE_COMPRESSIBLE);
                    e.targets(&[t, small], 0);
                }
                e.viewport(0, 0, size, size);
                e.default_state();
                e.clear(0, [0.0, 0.0, 0.5, 1.0]);
                e.draw(p, &quad(-1.0, -1.0, 1.0, 1.0, 0.0, [1.0, 0.5, 0.0, 1.0]));
                e.end();
            }
            (first, vec![])
        }
        // Blending into 32-bit float targets, with 16-bit float as the control: source alpha over the clear colour, then additive.
        "blend_float32" => {
            let p = e.program(&passthrough_vs(), &varying_fs());
            let mut first = 0;
            for format in [RGBA32F, R32F, RGBA16F] {
                let t = e.texture(size, size, format, TEXTURE_COMPRESSIBLE);
                if first == 0 {
                    first = t;
                }
                e.begin();
                e.targets(&[t], 0);
                e.viewport(0, 0, size, size);
                e.default_state();
                e.clear(0, [0.0, 0.0, 0.5, 1.0]);
                e.blend(BLEND_SRC_ALPHA, BLEND_ONE_MINUS_SRC_ALPHA);
                e.draw(p, &quad(-0.8, -0.8, 0.4, 0.4, 0.0, [1.0, 0.5, 0.0, 0.5]));
                e.blend(BLEND_ONE, BLEND_ONE);
                e.draw(p, &quad(-0.4, -0.4, 0.8, 0.8, 0.0, [0.25, 0.25, 0.25, 0.5]));
                e.end();
            }
            (first, vec![])
        }
        // A draw with rasterizer discard on, whose vertex stage writes the vertices of the draw after it.
        "vertex_writes" => {
            const POINTS: i32 = 0;
            // NVN_BARRIER_ORDER_PRIMITIVES
            const ORDER_PRIMITIVES: i32 = 0x2;
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let draws = e.program(&passthrough_vs(), &varying_fs());
            // Both attributes, to the vertex's place in storage buffer 0.
            let mut code = vec![mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ldc(8, 0, mx::sb_desc(0, 0), mx::B64)];
            code.extend([mx::ald(10, mx::VERTEX_ID, 1), mx::iscadd(10, 10, mx::ZERO, 5)]);
            code.extend(mx::iadd_wide(8, 8, 10));
            code.extend((0..8).map(|i| mx::stg(i, 8, i * 4, mx::B32)));
            code.extend([mx::ast(POSITION, 0, 4), mx::exit()]);
            let writes = e.program(&mx::vertex(&code), &varying_fs());
            let v = quad(-0.5, -0.5, 0.5, 0.5, 0.0, [0.0, 1.0, 0.0, 1.0]);
            let bytes = v.len() * 32;
            let written = e.data(&vec![0u8; bytes], 0x100);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, writes, STAGES_VERTEX_FRAGMENT);
            e.vertices(&v);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 1);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 0, written as u64, bytes);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, POINTS, 0, v.len() as i32);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 0);
            cmd::hle_typed_cb_Barrier(e.cmd, ORDER_PRIMITIVES);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, draws, STAGES_VERTEX_FRAGMENT);
            cmd::hle_nvnCommandBufferBindVertexBuffer(e.cmd, 0, written as u64, bytes);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, 0, v.len() as i32);
            e.end();
            (t, vec![])
        }
        // Line primitives of several widths: a one-pixel list line, a wide list line, and a wide strip whose color
        // varies along it.
        "wide_lines" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            let (r, g, b) = ([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            e.draw_lines(p, LINES, 1.0, &[vtx(-0.9, 0.8, 0.0, r), vtx(0.9, 0.6, 0.0, g)]);
            e.draw_lines(p, LINES, 7.0, &[vtx(-0.9, 0.4, 0.0, r), vtx(0.9, 0.0, 0.0, g), vtx(-0.9, 0.0, 0.0, b), vtx(-0.2, 0.3, 0.0, r)]);
            e.draw_lines(p, LINE_STRIP, 12.0, &[vtx(-0.8, -0.9, 0.0, r), vtx(-0.3, -0.3, 0.0, g), vtx(0.3, -0.8, 0.0, b), vtx(0.8, -0.2, 0.0, r)]);
            e.end();
            (t, vec![])
        }
        // Colour logic ops over a (51, 153, 255) background with a (255, 0, 102) quad per op, in NVN's order: CLEAR, AND, COPY, NOOP,
        // XOR, INVERT, COPY_INVERTED, SET.
        "logic_op" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.2, 0.6, 1.0, 1.0]);
            for (i, op) in [0, 1, 3, 5, 6, 10, 12, 15].into_iter().enumerate() {
                let s = e.alloc(0x40) as *mut state::ColorState;
                state::hle_nvnColorStateSetDefaults(s);
                state::hle_nvnColorStateSetLogicOp(s, op);
                cmd::hle_nvnCommandBufferBindColorState(e.cmd, s as *const u32);
                let (x, y) = (-0.95 + (i % 4) as f32 * 0.5, -0.9 + (i / 4) as f32 * 0.95);
                e.draw(p, &quad(x, y, x + 0.4, y + 0.85, 0.0, [1.0, 0.0, 0.4, 1.0]));
            }
            // Floating-point and sRGB targets take no logic operation: the color is written as it is (CLEAR and XOR
            // draw the source, over the clear color).
            for format in [RGBA16F, RGBA8_SRGB] {
                let other = e.texture(size, size, format, TEXTURE_COMPRESSIBLE);
                e.targets(&[other], 0);
                e.viewport(0, 0, size, size);
                e.clear(0, [0.2, 0.6, 1.0, 1.0]);
                for (i, op) in [0, 6].into_iter().enumerate() {
                    let s = e.alloc(0x40) as *mut state::ColorState;
                    state::hle_nvnColorStateSetDefaults(s);
                    state::hle_nvnColorStateSetLogicOp(s, op);
                    cmd::hle_nvnCommandBufferBindColorState(e.cmd, s as *const u32);
                    let x = -0.95 + i as f32 * 1.0;
                    e.draw(p, &quad(x, -0.9, x + 0.9, 0.9, 0.0, [1.0, 0.0, 0.4, 1.0]));
                }
            }
            e.end();
            (t, vec![])
        }
        // CLAMP_TO_BORDER under linear filtering (a magnified edge blends the border in), one border axis, and mip levels
        // (trilinear, nearest mip, no mip) on a minified draw: the same texture and border color, different samplers.
        "border_filters" => {
            e.levels = 4;
            let src = e.texture(8, 8, RGBA8, 0);
            e.levels = 1;
            for level in 0..4 {
                let n = 64 >> (2 * level);
                e.fill_level(src, level, &[255u8, 0, 255, 255].repeat(n.max(1)));
            }
            let border = [0.25, 0.75, 0.0, 1.0];
            // (wrap s, t, filters, uv range)
            let cases = [
                ([5, 5, 5], (1, 1), (-0.05, 1.05)),
                ([5, 7, 7], (1, 1), (-0.05, 1.05)),
                ([5, 5, 5], (0, 0), (-0.05, 1.05)),
                ([5, 5, 5], (5, 1), (-1.0, 2.0)),
                ([5, 5, 5], (3, 1), (-1.0, 2.0)),
                ([5, 5, 5], (1, 1), (-1.0, 2.0)),
            ];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            for (i, &(wrap, filters, (a, b))) in cases.iter().enumerate() {
                let handle = e.sampled_filtered(src, wrap, border, filters);
                let (x, y) = (-0.95 + (i % 3) as f32 * 0.65, -0.9 + (i / 3) as f32 * 0.95);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(p, &quad_uv(x, y, x + 0.6, y + 0.85, a, b));
            }
            e.end();
            (t, vec![])
        }
        // CLAMP_TO_BORDER samplers: a texture in the middle of its border, for the three colors every API has and three others.
        "border_colors" => {
            let src = e.texture(8, 8, RGBA8, 0);
            e.fill(src, &[255u8, 0, 255, 255].repeat(64));
            let borders = [
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                [0.5, 0.5, 0.5, 0.5],
                [0.125, 0.5, 0.25, 0.0],
                [0.25, 0.75, 0.0, 1.0],
            ];
            let handles = borders.map(|b| e.sampled_with(src, 5, b));
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            for (i, &handle) in handles.iter().enumerate() {
                let (x, y) = (-0.95 + (i % 3) as f32 * 0.65, -0.9 + (i / 3) as f32 * 0.95);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(p, &quad_uv(x, y, x + 0.6, y + 0.85, -0.5, 1.5));
            }
            e.end();
            (t, vec![])
        }
        // A geometry stage: two triangles drawn from each one, and a strip of its own.
        "geometry" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program_of(&[&passthrough_vs(), &added_triangles_gs(), &varying_fs()]);
            let (r, g) = ([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_GEOMETRY_FRAGMENT);
            e.vertices(&[vtx(-0.9, -0.9, 0.0, r), vtx(-0.9, 0.3, 0.0, r), vtx(0.0, -0.9, 0.0, g)]);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, 0, 3);
            e.end();
            (t, vec![])
        }
        // Viewports, scissors and depth ranges by gl_ViewportIndex, the first viewport not in whole pixels: one full quad
        // per viewport. The second is cut by its scissor, the third never set (nothing shows), and the fourth's depth
        // range puts it behind the fifth's quad, drawn before it over the same area.
        "viewports" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let d = e.texture(size, size, DEPTH32F, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[t], d);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.25, 1.0]);
            cmd::hle_nvnCommandBufferClearDepthStencil(e.cmd, 1.0, 1, 0, 0);
            e.depth_state(true, DEPTH_LESS);
            let rects = [[2.25f32, 2.25, 26.5, 26.5], [34.0, 2.0, 28.0, 28.0]];
            cmd::hle_nvnCommandBufferSetViewports(e.cmd, 0, 2, rects.as_ptr() as *const f32);
            let rects = [[2.0f32, 34.0, 60.0, 28.0], [20.0, 40.0, 24.0, 16.0]];
            cmd::hle_nvnCommandBufferSetViewports(e.cmd, 3, 2, rects.as_ptr() as *const f32);
            let scissors = [[0, 0, size, size], [40, 0, 12, size]];
            cmd::hle_nvnCommandBufferSetScissors(e.cmd, 0, 2, scissors.as_ptr() as *const i32);
            let scissors = [[0, 0, size, size]; 2];
            cmd::hle_nvnCommandBufferSetScissors(e.cmd, 3, 2, scissors.as_ptr() as *const i32);
            let ranges = [[0.5f32, 1.0], [0.0, 0.5]];
            cmd::hle_nvnCommandBufferSetDepthRanges(e.cmd, 3, 2, ranges.as_ptr() as *const f32);
            for (i, c) in [(0, [1.0, 0.0, 0.0, 1.0]), (1, [0.0, 1.0, 0.0, 1.0]), (2, [1.0; 4]), (4, [1.0, 1.0, 0.0, 1.0]), (3, [0.0, 1.0, 1.0, 1.0])] {
                let p = e.program(&viewport_vs(i), &varying_fs());
                e.draw(p, &quad(-1.0, -1.0, 1.0, 1.0, 0.0, c));
            }
            e.end();
            (t, vec![])
        }
        // One triangle with a color per vertex: rasterization and interpolation.
        "triangle" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            e.draw(
                p,
                &[
                    vtx(-0.9, -0.8, 0.0, [1.0, 0.0, 0.0, 1.0]),
                    vtx(0.85, -0.6, 0.0, [0.0, 1.0, 0.0, 1.0]),
                    vtx(-0.2, 0.9, 0.0, [0.0, 0.0, 1.0, 1.0]),
                ],
            );
            e.end();
            (t, vec![])
        }
        // Alpha blending, then additive blending, over a cleared background.
        "blend" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            e.blend(BLEND_SRC_ALPHA, BLEND_ONE_MINUS_SRC_ALPHA);
            e.draw(p, &quad(-0.8, -0.8, 0.4, 0.4, 0.0, [1.0, 0.5, 0.0, 0.5]));
            e.blend(BLEND_ONE, BLEND_ONE);
            e.draw(p, &quad(-0.4, -0.4, 0.8, 0.8, 0.0, [0.25, 0.25, 0.25, 1.0]));
            e.end();
            (t, vec![])
        }
        // Depth test LESS with two depth formats: the far quad drawn after the near one loses where they overlap.
        "depth" => {
            let p = e.program(&passthrough_vs(), &varying_fs());
            let mut first = 0;
            for (i, fmt) in [DEPTH32F, DEPTH24_STENCIL8].into_iter().enumerate() {
                let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
                let d = e.texture(size, size, fmt, TEXTURE_COMPRESSIBLE);
                if i == 0 {
                    first = t;
                }
                e.begin();
                e.targets(&[t], d);
                e.viewport(0, 0, size, size);
                e.default_state();
                e.clear(0, [0.0, 0.0, 0.0, 1.0]);
                cmd::hle_nvnCommandBufferClearDepthStencil(e.cmd, 1.0, 1, 0, 0xFF);
                e.depth_state(true, DEPTH_LESS);
                e.draw(p, &quad(-0.7, -0.7, 0.3, 0.3, 0.2, [1.0, 0.0, 0.0, 1.0]));
                e.draw(p, &quad(-0.3, -0.3, 0.7, 0.7, 0.6, [0.0, 1.0, 0.0, 1.0]));
                e.draw(p, &quad(-0.5, 0.1, 0.5, 0.9, -0.2, [0.0, 0.0, 1.0, 1.0]));
                e.end();
            }
            (first, vec![])
        }
        // A viewport that is not the whole target and a scissor inside it.
        "scissor" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.default_state();
            e.viewport(0, 0, size, size);
            e.clear(0, [0.1, 0.1, 0.1, 1.0]);
            cmd::hle_nvnCommandBufferSetViewport(e.cmd, 8, 16, 40, 32);
            cmd::hle_nvnCommandBufferSetScissor(e.cmd, 12, 4, 24, 52);
            e.draw(p, &quad(-1.0, -1.0, 1.0, 1.0, 0.0, [1.0, 1.0, 0.0, 1.0]));
            e.end();
            (t, vec![])
        }
        // A texture sampled with nearest filtering.
        "texture" => {
            let src = e.texture(8, 8, RGBA8, 0);
            let texels: Vec<u8> = (0..64u32)
                .flat_map(|i| [(i % 8 * 32) as u8, (i / 8 * 32) as u8, if (i % 8 + i / 8) % 2 == 0 { 255 } else { 0 }, 255])
                .collect();
            e.fill(src, &texels);
            let handle = e.sampled(src);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
            e.draw(p, &uv_quad(-0.75, -0.75, 0.75, 0.75));
            e.end();
            (t, vec![])
        }
        // A view that gives swizzles replaces the texture's, one that gives none keeps them. The texture is (0.25, 0.5, 0.75,
        // 1) read as B, R, G, ONE: left to right without a view (0.75, 0.25, 0.5), through a view of the defaults (the same),
        // of R, G, B, A (0.25, 0.5, 0.75), and of ZERO four times (black, not blended).
        "view_swizzle" => {
            let src = e.texture_with(8, 8, RGBA8, 0, 1, |b| nvn::hle_nvnTextureBuilderSetSwizzle(b, 4, 2, 3, 1));
            e.fill(src, &[64u8, 128, 191, 255].repeat(64));
            let views = [
                0,
                e.view(|_| ()),
                e.view(|v| nvn::hle_nvnTextureViewSetSwizzle(v, 2, 3, 4, 5)),
                e.view(|v| nvn::hle_nvnTextureViewSetSwizzle(v, 0, 0, 0, 0)),
            ];
            let handles = views.map(|v| e.sampled_view(src, v, 7, [0.0; 4]));
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.5, 0.0, 1.0]);
            for (i, h) in handles.into_iter().enumerate() {
                let x = -0.95 + 0.5 * i as f32;
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, h);
                e.draw(p, &uv_quad(x, -0.75, x + 0.4, 0.75));
            }
            e.end();
            (t, vec![])
        }
        // nvnCommandBufferDrawTexture: a texture drawn into window rectangles, once plainly, once mirrored on both axes,
        // and once more with alpha blending over the first, then a scissor that cuts the last one.
        "draw_texture" => {
            let src = e.texture(8, 8, RGBA8, 0);
            let texels: Vec<u8> = (0..64u32)
                .flat_map(|i| [(i % 8 * 32) as u8, (i / 8 * 32) as u8, if (i % 8 + i / 8) % 2 == 0 { 255 } else { 0 }, 128])
                .collect();
            e.fill(src, &texels);
            let handle = e.sampled(src);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.25, 1.0]);
            let (dst, mirrored) = ([4.0f32, 4.0, 28.0, 28.0], [36.0f32, 4.0, 60.0, 28.0]);
            cmd::hle_typed_cb_DrawTexture(e.cmd, handle, dst.as_ptr(), [0.0f32, 0.0, 8.0, 8.0].as_ptr());
            cmd::hle_typed_cb_DrawTexture(e.cmd, handle, mirrored.as_ptr(), [8.0f32, 8.0, 0.0, 0.0].as_ptr());
            e.blend(BLEND_SRC_ALPHA, BLEND_ONE_MINUS_SRC_ALPHA);
            cmd::hle_nvnCommandBufferSetScissor(e.cmd, 0, 0, size, 48);
            cmd::hle_typed_cb_DrawTexture(e.cmd, handle, [16.0f32, 16.0, 48.0, 60.0].as_ptr(), [0.0f32, 0.0, 8.0, 8.0].as_ptr());
            e.end();
            (t, vec![])
        }
        // nvnCommandBufferDrawTexture through a view of level 1 (left as zeros): it draws the texture's level 0 all the
        // same.
        "draw_texture_view" => {
            let src = e.texture_with(8, 8, RGBA8, 0, 1, |b| nvn::hle_nvnTextureBuilderSetLevels(b, 2));
            let texels: Vec<u8> = (0..64u32).flat_map(|i| [(i % 8 * 32) as u8, (i / 8 * 32) as u8, 255, 255]).collect();
            e.fill(src, &texels);
            let view = e.view(|v| nvn::hle_nvnTextureViewSetLevels(v, 1, 1));
            let handle = e.sampled_view(src, view, 7, [0.0; 4]);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.25, 0.0, 1.0]);
            cmd::hle_typed_cb_DrawTexture(e.cmd, handle, [8.0f32, 8.0, 56.0, 56.0].as_ptr(), [0.0f32, 0.0, 8.0, 8.0].as_ptr());
            e.end();
            (t, vec![])
        }
        // nvnCommandBufferBindProgram of no program: with no stages named nothing changes (the middle square is drawn),
        // with the fragment stage named that stage is off (the right one is not).
        "disabled_stage" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.25, 1.0]);
            e.draw(p, &quad(-0.9, -0.5, -0.4, 0.5, 0.0, [1.0, 0.0, 0.0, 1.0]));
            for (x, stages) in [(-0.25, 0), (0.4, 0x2)] {
                cmd::hle_nvnCommandBufferBindProgram(e.cmd, 0, stages);
                let v = quad(x, -0.5, x + 0.5, 0.5, 0.0, [0.0, 1.0, 0.0, 1.0]);
                e.vertices(&v);
                cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, 0, v.len() as i32);
            }
            e.end();
            (t, vec![])
        }
        // The 16-bit packed formats sampled: one strip per format, four texels each written from NVN's layout (channels
        // named from the low bits): red, green, blue, then white with alpha 0 (alpha 1 for the formats without alpha).
        "packed_textures" => {
            const FORMATS: [(i32, [u16; 4]); 8] = [
                (57, [0xF00F, 0xF0F0, 0xFF00, 0x0FFF]),  // RGBA4
                (58, [0x001F, 0x03E0, 0x7C00, 0x7FFF]),  // RGB5
                (59, [0x801F, 0x83E0, 0xFC00, 0x7FFF]),  // RGB5A1
                (60, [0x001F, 0x07E0, 0xF800, 0xFFFF]),  // RGB565
                (149, [0xF800, 0x07E0, 0x001F, 0xFFFF]), // BGR565
                (150, [0x7C00, 0x03E0, 0x001F, 0x7FFF]), // BGR5
                (151, [0xFC00, 0x83E0, 0x801F, 0x7FFF]), // BGR5A1
                (152, [0xF801, 0x07C1, 0x003F, 0xFFFE]), // A1BGR5
            ];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            let handles: Vec<u64> = FORMATS
                .iter()
                .map(|&(format, words)| {
                    let src = e.texture(4, 1, format, 0);
                    e.fill(src, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>());
                    e.sampled(src)
                })
                .collect();
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            for (i, &handle) in handles.iter().enumerate() {
                let y0 = -1.0 + i as f32 * 0.25;
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(p, &uv_quad(-1.0, y0, 1.0, y0 + 0.25));
            }
            e.end();
            (t, vec![])
        }
        // Rendering into a texture, then sampling it in a second pass.
        "render_to_texture" => {
            let mid = e.texture(32, 32, RGBA8, TEXTURE_COMPRESSIBLE);
            let handle = e.sampled(mid);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let color = e.program(&passthrough_vs(), &varying_fs());
            let tex = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[mid], 0);
            e.viewport(0, 0, 32, 32);
            e.default_state();
            e.clear(0, [0.2, 0.0, 0.2, 1.0]);
            e.draw(
                color,
                &[
                    vtx(-1.0, -1.0, 0.0, [1.0, 1.0, 0.0, 1.0]),
                    vtx(1.0, -1.0, 0.0, [0.0, 1.0, 1.0, 1.0]),
                    vtx(0.0, 1.0, 0.0, [1.0, 0.0, 1.0, 1.0]),
                ],
            );
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            cmd::hle_typed_cb_Barrier(e.cmd, 0x1 | 0x10);
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
            // 32 pixels for the 32 texels: every pixel centre on a texel centre. At other scales some centres fall
            // exactly on texel edges, where nearest filtering may take either texel.
            e.draw(tex, &uv_quad(-1.0, -1.0, 0.0, 0.0));
            e.end();
            (t, vec![])
        }
        // A multisample target resolved into a single-sample one (nvnCommandBufferDownsample): edge pixels are averages.
        "downsample" => {
            let ms = e.texture_ms(size, size, RGBA8, TEXTURE_COMPRESSIBLE, 4);
            let resolved = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let handle = e.sampled(resolved);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            let tex = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[ms], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            e.draw(
                p,
                &[
                    vtx(-0.9, -0.8, 0.0, [1.0, 1.0, 1.0, 1.0]),
                    vtx(0.85, -0.6, 0.0, [1.0, 1.0, 1.0, 1.0]),
                    vtx(-0.2, 0.9, 0.0, [1.0, 1.0, 1.0, 1.0]),
                ],
            );
            cmd::hle_typed_cb_Downsample(e.cmd, ms, resolved);
            // Sampled 1:1 into the target the references hold.
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            cmd::hle_typed_cb_Barrier(e.cmd, 0x1 | 0x10);
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
            e.draw(tex, &uv_quad(-1.0, -1.0, 1.0, 1.0));
            e.end();
            (t, vec![])
        }
        // Draws whose parameters are in memory: a DrawArraysIndirect (the red quad) and a DrawElementsIndirect with a first index
        // and base vertex (the green quad); the other quads are decoys.
        "indirect" => {
            const COLORS: [[f32; 4]; 5] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0]];
            const RECTS: [[f32; 4]; 5] =
                [[-0.9, -0.9, -0.1, -0.1], [0.1, -0.9, 0.9, -0.1], [-0.9, 0.1, -0.1, 0.9], [0.1, 0.1, 0.9, 0.9], [-0.1, -0.1, 0.1, 0.1]];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            let verts: Vec<[f32; 8]> = (0..5).flat_map(|i| quad(RECTS[i][0], RECTS[i][1], RECTS[i][2], RECTS[i][3], 0.0, COLORS[i])).collect();
            let words = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() };
            let indices: Vec<u8> = [99u16, 99, 99, 0, 1, 2, 3, 4, 5].iter().flat_map(|i| i.to_le_bytes()).collect();
            let ib = e.data(&indices, 0x100) as u64;
            let arrays = e.data(&words(&[6, 1, 0, 0]), 0x100) as u64;
            let elements = e.data(&words(&[6, 1, 3, 6, 0]), 0x100) as u64;
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_FRAGMENT);
            e.vertices(&verts);
            cmd::hle_typed_cb_DrawArraysIndirect(e.cmd, TRIANGLES, arrays);
            cmd::hle_typed_cb_DrawElementsIndirect(e.cmd, TRIANGLES, 1, ib, elements);
            e.end();
            (t, vec![])
        }
        // Draws whose parameters are in memory: two quads from multi-draws: a multi-draw of arrays whose count (1 of 3) stops before its decoy, and a multi-draw
        // of elements (count 2 of 3) with its own record stride, which draws two triangles of a quad but not its decoy.
        "multi_draw_indirect" => {
            const COLORS: [[f32; 4]; 5] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0]];
            const RECTS: [[f32; 4]; 5] =
                [[-0.9, -0.9, -0.1, -0.1], [0.1, -0.9, 0.9, -0.1], [-0.9, 0.1, -0.1, 0.9], [0.1, 0.1, 0.9, 0.9], [-0.1, -0.1, 0.1, 0.1]];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            let verts: Vec<[f32; 8]> = (0..5).flat_map(|i| quad(RECTS[i][0], RECTS[i][1], RECTS[i][2], RECTS[i][3], 0.0, COLORS[i])).collect();
            let words = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|w| w.to_le_bytes()).collect() };
            let indices: Vec<u8> = [99u16, 99, 99, 0, 1, 2, 3, 4, 5].iter().flat_map(|i| i.to_le_bytes()).collect();
            let ib = e.data(&indices, 0x100) as u64;
            let multi_arrays = e.data(&words(&[6, 1, 12, 0, 0, 0, 0, 0, 6, 1, 24, 0, 0, 0, 0, 0, 6, 1, 24, 0, 0, 0, 0, 0]), 0x100) as u64;
            let multi_elements = e.data(&words(&[3, 1, 3, 18, 0, 0, 3, 1, 6, 18, 0, 0, 6, 1, 3, 24, 0, 0]), 0x100) as u64;
            let count1 = e.data(&words(&[1]), 0x100) as u64;
            let count2 = e.data(&words(&[2]), 0x100) as u64;
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_FRAGMENT);
            e.vertices(&verts);
            cmd::hle_typed_cb_MultiDrawArraysIndirectCount(e.cmd, TRIANGLES, multi_arrays, count1, 3, 32);
            cmd::hle_typed_cb_MultiDrawElementsIndirectCount(e.cmd, TRIANGLES, 1, ib, multi_elements, count2, 3, 24);
            e.end();
            (t, vec![])
        }
        // The colour state's alpha test: four columns of alpha 0.25, 0.5, 0.75 and 1 against a reference of 0.5 in four rows:
        // greater (the last two columns pass), less or equal (the first two), never (none), always (all).
        "alpha_test" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_typed_cb_SetAlphaRef(e.cmd, 0.5);
            for (row, func) in [5, 4, 1, 8].into_iter().enumerate() {
                let s = e.alloc(0x40) as *mut state::ColorState;
                state::hle_nvnColorStateSetDefaults(s);
                state::hle_nvnColorStateSetAlphaTest(s, func);
                cmd::hle_nvnCommandBufferBindColorState(e.cmd, s as *const u32);
                let y0 = -1.0 + row as f32 * 0.5;
                let verts: Vec<[f32; 8]> = (0..4)
                    .flat_map(|c| {
                        let x0 = -1.0 + c as f32 * 0.5;
                        quad(x0 + 0.05, y0 + 0.05, x0 + 0.45, y0 + 0.45, 0.0, [1.0, 0.0, 0.0, 0.25 * (c + 1) as f32])
                    })
                    .collect();
                e.draw(p, &verts);
            }
            e.end();
            (t, vec![])
        }
        // An alpha test of NEVER in depth passes: without colour targets it does not test (the left quad writes depth), with
        // a null one it does (the right quad does not). Red is then drawn behind both quads' depth: the left one hides it.
        "alpha_test_targets" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let d = e.texture(size, size, DEPTH32F, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], d);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferClearDepthStencil(e.cmd, 1.0, 1, 0, 0xFF);
            e.depth_state(true, DEPTH_LESS);
            let s = e.alloc(0x40) as *mut state::ColorState;
            state::hle_nvnColorStateSetDefaults(s);
            state::hle_nvnColorStateSetAlphaTest(s, 1);
            cmd::hle_nvnCommandBufferBindColorState(e.cmd, s as *const u32);
            e.targets(&[], d);
            e.draw(p, &quad(-0.8, -0.6, -0.1, 0.6, 0.2, [1.0, 1.0, 1.0, 1.0]));
            e.targets(&[0], d);
            e.draw(p, &quad(0.1, -0.6, 0.8, 0.6, 0.2, [1.0, 1.0, 1.0, 1.0]));
            e.targets(&[t], d);
            e.color_state(false);
            e.draw(p, &quad(-0.9, -0.3, 0.9, 0.3, 0.6, [1.0, 0.0, 0.0, 1.0]));
            e.end();
            (t, vec![])
        }
        // Two quads whose every fragment is discarded, the left one's stage with early fragment tests: it leaves its depth, the
        // right one none. So the red bar drawn behind them is missing at the left quad only.
        "early_tests_discard" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let d = e.texture(size, size, DEPTH32F, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            let early = e.program_early(&passthrough_vs(), &discarding_fs(4));
            let late = e.program(&passthrough_vs(), &discarding_fs(3));
            e.begin();
            e.targets(&[t], d);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferClearDepthStencil(e.cmd, 1.0, 1, 0, 0xFF);
            e.depth_state(true, DEPTH_LESS);
            e.draw(early, &quad(-0.8, -0.6, -0.1, 0.6, 0.2, [1.0, 1.0, 1.0, 1.0]));
            e.draw(late, &quad(0.1, -0.6, 0.8, 0.6, 0.2, [1.0, 1.0, 1.0, 1.0]));
            e.draw(p, &quad(-0.9, -0.3, 0.9, 0.3, 0.6, [1.0, 0.0, 0.0, 1.0]));
            e.end();
            (t, vec![])
        }
        // The sample mask on a single-sample target: a mask without bit 0 covers nothing, one with it draws.
        "sample_mask" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            for (mask, rect, color) in [
                (0u32, [-0.9, -0.5, -0.1, 0.5], [1.0, 0.0, 0.0, 1.0]),
                (u32::MAX, [0.1, -0.5, 0.9, 0.5], [0.0, 1.0, 0.0, 1.0]),
                (1, [-0.9, 0.6, 0.9, 0.9], [0.0, 0.0, 1.0, 1.0]),
                (u32::MAX - 1, [-0.9, -0.9, 0.9, -0.6], [1.0, 1.0, 0.0, 1.0]),
            ] {
                cmd::hle_typed_cb_SetSampleMask(e.cmd, mask);
                e.draw(p, &quad(rect[0], rect[1], rect[2], rect[3], 0.0, color));
            }
            e.end();
            (t, vec![])
        }
        // Alpha to coverage on a 4-sample target resolved to one sample: a quad of alpha 0.5 covers half the samples, so the
        // resolved pixels are about (128, 0, 0, 191) inside it against the cleared black; the quad beside it, without, is (255, 0, 0, 128).
        "alpha_to_coverage" => {
            let ms = e.texture_ms(size, size, RGBA8, TEXTURE_COMPRESSIBLE, 4);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[ms], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            let m = e.alloc(0x40) as *mut state::MultisampleState;
            state::hle_nvnMultisampleStateSetDefaults(m);
            state::hle_nvnMultisampleStateSetSamples(m, 4);
            state::hle_nvnMultisampleStateSetAlphaToCoverageEnable(m, 1);
            cmd::hle_nvnCommandBufferBindMultisampleState(e.cmd, m as *const u64);
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            e.draw(p, &quad(-0.9, -0.5, -0.1, 0.5, 0.0, [1.0, 0.0, 0.0, 0.5]));
            let off = e.alloc(0x40) as *mut state::MultisampleState;
            state::hle_nvnMultisampleStateSetDefaults(off);
            state::hle_nvnMultisampleStateSetSamples(off, 4);
            cmd::hle_nvnCommandBufferBindMultisampleState(e.cmd, off as *const u64);
            e.draw(p, &quad(0.1, -0.5, 0.9, 0.5, 0.0, [1.0, 0.0, 0.0, 0.5]));
            // Alpha to coverage without the multisample enable bit: the mask is made all the same.
            let unlit = e.alloc(0x40) as *mut state::MultisampleState;
            state::hle_nvnMultisampleStateSetDefaults(unlit);
            state::hle_nvnMultisampleStateSetSamples(unlit, 4);
            state::hle_nvnMultisampleStateSetMultisampleEnable(unlit, 0);
            state::hle_nvnMultisampleStateSetAlphaToCoverageEnable(unlit, 1);
            cmd::hle_nvnCommandBufferBindMultisampleState(e.cmd, unlit as *const u64);
            e.draw(p, &quad(-0.9, 0.6, -0.1, 0.95, 0.0, [1.0, 0.0, 0.0, 0.5]));
            cmd::hle_typed_cb_Downsample(e.cmd, ms, t);
            e.end();
            (t, vec![])
        }
        // The same draw into color targets of several formats (values beyond [0, 1] for the float ones).
        "formats" => {
            let p = e.program(&passthrough_vs(), &varying_fs());
            let mut first = 0;
            for fmt in [RGBA16F, R32F, RG16F, RGB10A2, R11G11B10F, RGBA32F] {
                let t = e.texture(size, size, fmt, TEXTURE_COMPRESSIBLE);
                if first == 0 {
                    first = t;
                }
                e.begin();
                e.targets(&[t], 0);
                e.viewport(0, 0, size, size);
                e.default_state();
                e.clear(0, [0.5, 0.25, 0.125, 1.0]);
                e.draw(
                    p,
                    &[
                        vtx(-0.9, -0.9, 0.0, [3.0, 0.0, 0.25, 1.0]),
                        vtx(0.9, -0.9, 0.0, [0.0, 1.5, 0.0, 0.5]),
                        vtx(0.0, 0.9, 0.0, [0.125, 0.0, 6.0, 0.0]),
                    ],
                );
                e.end();
            }
            (first, vec![])
        }
        // Attribute components the vertex stage does not write read (0, 0, 0, 1): it writes varying 0's x and y only, and
        // nothing of varying 1. Left the ones (v0.x, 1, 1, 1), right the zeros (0, v0.y, 0, 1).
        "unwritten_attributes" => {
            let vs = mx::vertex(&[mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ast(POSITION, 0, 4), mx::ast(attr(0), 4, 2), mx::exit()]);
            let fs = |c: [u64; 4]| {
                let mut code: Vec<u64> = c.iter().zip(0..).map(|(&a, r)| mx::ipa(r, a)).collect();
                code.push(mx::exit());
                mx::fragment(&code, &[(0, mx::IMAP_PERSPECTIVE), (1, mx::IMAP_PERSPECTIVE)], 0xF)
            };
            let (v0, v1) = (attr(0), attr(1));
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let present = e.program(&vs, &fs([v0, v0 + 12, v1 + 12, v0 + 12]));
            let zeros = e.program(&vs, &fs([v0 + 8, v0 + 4, v1 + 8, v1 + 12]));
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.2, 0.2, 0.2, 0.0]);
            e.draw(present, &quad(-0.9, -0.9, -0.1, 0.9, 0.0, [0.5, 0.25, 0.75, 0.0]));
            e.draw(zeros, &quad(0.1, -0.9, 0.9, 0.9, 0.0, [0.5, 0.25, 0.75, 0.0]));
            e.end();
            (t, vec![])
        }
        // A vertex attribute reads (0, 0, 0, 1) where its stream is not one of those given (left), and where it is not given
        // itself (right), whatever is bound: both quads are opaque black.
        "disabled_attributes" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.2, 0.2, 0.2, 0.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_FRAGMENT);
            for (i, x) in [-0.9, 0.1].into_iter().enumerate() {
                let corners: Vec<[f32; 4]> = quad(x, -0.9, x + 0.8, 0.9, 0.0, [0.0; 4]).iter().map(|v| [v[0], v[1], v[2], v[3]]).collect();
                e.split_vertices(&corners, &[[1.0, 0.5, 0.25, 0.5]; 6], 6, 0);
                let one = e.alloc(0x40);
                if i == 0 {
                    state::hle_nvnVertexStreamStateSetDefaults(one as *mut _);
                    state::hle_nvnVertexStreamStateSetStride(one as *mut _, 16);
                    cmd::hle_nvnCommandBufferBindVertexStreamState(e.cmd, 1, one as *const u64);
                } else {
                    state::hle_nvnVertexAttribStateSetDefaults(one as *mut _);
                    state::hle_nvnVertexAttribStateSetFormat(one as *mut _, RGBA32F, 0);
                    cmd::hle_nvnCommandBufferBindVertexAttribState(e.cmd, 1, one as *const u32);
                }
                cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, 0, 6);
            }
            e.end();
            (t, vec![])
        }
        // Integers of 10, 10, 10 and 2 bits a vertex attribute reads as floats: unsigned (1, 0, 1, 3) left, a magenta quad,
        // signed (1, -1, 0, 1) right, a red one.
        "packed_integer_attributes" => {
            const RGB10A2_UI2F: i32 = 107;
            const RGB10A2_I2F: i32 = 108;
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.2, 0.2, 0.2, 0.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, p, STAGES_VERTEX_FRAGMENT);
            for (x, format, n) in [(-0.9, RGB10A2_UI2F, 1u32 | 1 << 20 | 3 << 30), (0.1, RGB10A2_I2F, 1 | 1023 << 10 | 1 << 30)] {
                let v = quad(x, -0.9, x + 0.8, 0.9, 0.0, [0.0; 4]);
                let bytes: Vec<u8> = v.iter().flat_map(|v| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), v[3].to_bits(), n]).flat_map(u32::to_le_bytes).collect();
                let addr = e.data(&bytes, 0x100);
                let attribs = e.alloc(0x40) as *mut state::VertexAttribState;
                for (i, format, at) in [(0, RGBA32F, 0), (1, format, 16)] {
                    let a = attribs.add(i);
                    state::hle_nvnVertexAttribStateSetDefaults(a);
                    state::hle_nvnVertexAttribStateSetFormat(a, format, at);
                    state::hle_nvnVertexAttribStateSetStreamIndex(a, 0);
                }
                cmd::hle_nvnCommandBufferBindVertexAttribState(e.cmd, 2, attribs as *const u32);
                let stream = e.alloc(0x40) as *mut state::VertexStreamState;
                state::hle_nvnVertexStreamStateSetDefaults(stream);
                state::hle_nvnVertexStreamStateSetStride(stream, 20);
                cmd::hle_nvnCommandBufferBindVertexStreamState(e.cmd, 1, stream as *const u64);
                cmd::hle_nvnCommandBufferBindVertexBuffer(e.cmd, 0, addr as u64, bytes.len());
                cmd::hle_nvnCommandBufferDrawArrays(e.cmd, TRIANGLES, 0, 6);
            }
            e.end();
            (t, vec![])
        }
        // Depth / stencil textures the CPU filled: sampled, then tested against as the depth target. Per texel a rising
        // depth and a checkerboard of stencil 1; the test passes where the depth is above a half and the stencil, if the
        // format has one, is 1.
        "depth_stencil_data" => {
            let sample = e.program(&passthrough_vs(), &texture_fs());
            let flat = e.program(&passthrough_vs(), &varying_fs());
            let mut first = 0;
            for fmt in [DEPTH24_STENCIL8, DEPTH32F_STENCIL8, DEPTH24, DEPTH32F, DEPTH16] {
                let ds = e.texture(8, 8, fmt, 0);
                let texels: Vec<u8> = (0..64u32)
                    .flat_map(|i| {
                        let stencil = (i % 8 + i / 8) % 2;
                        let float = (i as f32 / 63.0).to_le_bytes();
                        match fmt {
                            DEPTH16 => ((i << 10 | i << 4 | i >> 2) as u16).to_le_bytes().to_vec(),
                            DEPTH32F => float.to_vec(),
                            DEPTH32F_STENCIL8 => [float, stencil.to_le_bytes()].concat(),
                            _ => ((i << 18 | i << 12 | i << 6 | i) << 8 | stencil).to_le_bytes().to_vec(),
                        }
                    })
                    .collect();
                e.fill(ds, &texels);
                let handle = e.sampled(ds);
                let shown = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
                let tested = e.texture(8, 8, RGBA8, TEXTURE_COMPRESSIBLE);
                if first == 0 {
                    first = shown;
                }
                e.begin();
                e.targets(&[shown], 0);
                e.viewport(0, 0, size, size);
                e.default_state();
                e.clear(0, [0.0, 0.0, 0.5, 1.0]);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(sample, &uv_quad(-0.75, -0.75, 0.75, 0.75));
                e.targets(&[tested], ds);
                e.viewport(0, 0, 8, 8);
                e.clear(0, [0.0, 0.0, 0.5, 1.0]);
                let s = e.alloc(0x40) as *mut state::DepthStencilState;
                state::hle_nvnDepthStencilStateSetDefaults(s);
                state::hle_nvnDepthStencilStateSetDepthTestEnable(s, 1);
                state::hle_nvnDepthStencilStateSetDepthWriteEnable(s, 0);
                state::hle_nvnDepthStencilStateSetDepthFunc(s, DEPTH_LESS);
                state::hle_nvnDepthStencilStateSetStencilTestEnable(s, matches!(fmt, DEPTH24_STENCIL8 | DEPTH32F_STENCIL8) as u32);
                state::hle_nvnDepthStencilStateSetStencilFunc(s, 3, STENCIL_EQUAL);
                cmd::hle_nvnCommandBufferBindDepthStencilState(e.cmd, s as *const u64);
                cmd::hle_typed_cb_SetStencilRef(e.cmd, 3, 1);
                cmd::hle_typed_cb_SetStencilValueMask(e.cmd, 3, 0xFF);
                e.draw(flat, &quad(-1.0, -1.0, 1.0, 1.0, 0.0, [1.0, 0.5, 0.0, 1.0]));
                e.end();
            }
            (first, vec![])
        }
        // Stencil sampled as the texture asks and as a view asks; then a view that asks for a stencil texture's depth.
        "stencil_sampling" => {
            let fs = mx::fragment(
                &[mx::ipa(4, attr(0)), mx::ipa(5, attr(0) + 4), mx::texs_2d(0, 2, 4, 5, 8), mx::u2f(0, 0), mx::movf(1, 0.5), mx::movf(2, 0.0), mx::movf(3, 1.0), mx::exit()],
                &[(0, mx::IMAP_PERSPECTIVE)],
                0xF,
            );
            let stencil = e.program(&passthrough_vs(), &fs);
            let depth = e.program(&passthrough_vs(), &texture_fs());
            let rt = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[rt], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            for (fmt, y) in [(DEPTH24_STENCIL8, -0.9), (DEPTH32F_STENCIL8, 0.1)] {
                for (texture_mode, view_mode, x) in [(1, None, -0.9), (0, Some(1), -0.3), (1, Some(0), 0.3)] {
                    let ds = e.texture_mode(8, 8, fmt, 0, 1, texture_mode);
                    let texels: Vec<u8> = (0..64u32)
                        .flat_map(|i| {
                            let s = (i % 8 + i / 8) % 2;
                            match fmt {
                                DEPTH32F_STENCIL8 => [(i as f32 / 63.0).to_le_bytes(), s.to_le_bytes()].concat(),
                                _ => ((i << 18 | i << 12 | i << 6 | i) << 8 | s).to_le_bytes().to_vec(),
                            }
                        })
                        .collect();
                    e.fill(ds, &texels);
                    let handle = e.sampled_as(ds, view_mode);
                    cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                    let program = if view_mode == Some(0) { depth } else { stencil };
                    e.draw(program, &uv_quad(x, y, x + 0.5, y + 0.75));
                }
            }
            e.end();
            (rt, vec![])
        }
        // Image atomics from compute: every operation on a row of an R32 integer image, then the old values and the final
        // values written to two pictures (red = value / 32) that a draw shows side by side. Rows, top to bottom: add of one
        // texel by all eight threads (old values unordered, not shown), add 3, min 7, max 7, increment and decrement wrapping at 9
        // (final 5 6 7 8 9 0 0 0 and 3 4 5 6 7 8 9 9), and 6, or 16, xor 5, exchange 20, compare-exchange (comparator 6, new
        // value 30). Texel x of every row starts at x + 4.
        "image_atomics" => {
            const R32I: i32 = 12;
            const IMAGE: i32 = 0x4;
            let rows: [(u64, u32, bool, bool); 11] = [
                (mx::ATOM_ADD, 1, true, false),
                (mx::ATOM_ADD, 3, false, false),
                (mx::ATOM_MIN, 7, false, false),
                (mx::ATOM_MAX, 7, false, false),
                (mx::ATOM_INC, 9, false, false),
                (mx::ATOM_DEC, 9, false, false),
                (mx::ATOM_AND, 6, false, false),
                (mx::ATOM_OR, 16, false, false),
                (mx::ATOM_XOR, 5, false, false),
                (mx::ATOM_EXCH, 20, false, false),
                (0, 30, false, true),
            ];
            let n = rows.len() as i32;
            let counters = e.texture(8, n, R32I, IMAGE);
            let texels: Vec<u8> = (0..8 * n as u32).flat_map(|i| (i % 8 + 4).to_le_bytes()).collect();
            e.fill(counters, &texels);
            let olds = e.texture(8, n, RGBA8, IMAGE);
            let finals = e.texture(8, n, RGBA8, IMAGE);
            let (c, o, f) = (e.image(counters), e.image(olds), e.image(finals));
            let (c_handle, o_handle) = (mx::IMAGE_HANDLE, mx::IMAGE_HANDLE + 2);
            // R0, R1: the texel; R3: the old value; R4..R7: its picture texel (value / 32, 0, 0, 1).
            let store = |tail: u64| [mx::u2f(4, tail), mx::fmul32i(4, 4, 1.0 / 32.0), mx::movf(5, 0.0), mx::movf(6, 0.0), mx::movf(7, 1.0)];
            let programs: Vec<usize> = rows
                .iter()
                .enumerate()
                .map(|(row, &(op, operand, contended, cas))| {
                    let mut code = vec![if contended { mx::mov32i(0, 0) } else { mx::s2r(0, mx::SR_TID_X) }, mx::mov32i(1, row as u32)];
                    if cas {
                        code.extend([mx::mov32i(2, 6), mx::mov32i(3, operand), mx::suatom_cas_2d(3, 0, 2, c_handle)]);
                    } else {
                        code.extend([mx::mov32i(2, operand), mx::suatom_2d(op, 3, 0, 2, c_handle)]);
                    }
                    if !contended {
                        code.extend(store(3));
                        code.push(mx::sust_2d(4, 0, 0xF, o_handle));
                    }
                    code.push(mx::exit());
                    e.compute_program(&mx::compute(&code), &mx::compute_control([8, 1, 1]))
                })
                .collect();
            // The final values: every texel read through an atomic add of zero.
            let read = {
                let code = [
                    mx::s2r(0, mx::SR_TID_X),
                    mx::s2r(1, mx::SR_TID_Y),
                    mx::mov32i(2, 0),
                    mx::suatom_2d(mx::ATOM_ADD, 3, 0, 2, c_handle),
                    store(3)[0],
                    store(3)[1],
                    store(3)[2],
                    store(3)[3],
                    store(3)[4],
                    mx::sust_2d(4, 0, 0xF, o_handle),
                    mx::exit(),
                ];
                e.compute_program(&mx::compute(&code), &mx::compute_control([8, n as u32, 1]))
            };
            let shown = e.sampled(olds);
            let final_shown = e.sampled(finals);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 0, c);
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 1, o);
            for &program in &programs {
                cmd::hle_nvnCommandBufferBindProgram(e.cmd, program, STAGE_BITS_COMPUTE);
                cmd::hle_typed_cb_DispatchCompute(e.cmd, 1, 1, 1);
            }
            cmd::hle_typed_cb_Barrier(e.cmd, BARRIER_ALL);
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 1, f);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, read, STAGE_BITS_COMPUTE);
            cmd::hle_typed_cb_DispatchCompute(e.cmd, 1, 1, 1);
            cmd::hle_typed_cb_Barrier(e.cmd, BARRIER_ALL);
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, shown);
            e.draw(p, &uv_quad(-0.95, -0.95, -0.05, 0.95));
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, final_shown);
            e.draw(p, &uv_quad(0.05, -0.95, 0.95, 0.95));
            e.end();
            (t, vec![])
        }
        // A rectangle texture is read with coordinates in texels, one level, and wrap modes that clamp: nearest and linear
        // filtering, repeat and mirrored repeat (clamp), a mip filter (none), the border.
        "buffer_textures" => {
            const R32UI: i32 = 0x0B;
            const RGB32F: i32 = 0x22;
            let buffer = |e: &mut Env, texels: i32, format: i32, bytes: &[u8]| {
                let t = e.texture_with(texels, 1, format, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (*(t as *const nvn::NvnTexture)).storage as *mut u8, bytes.len());
                t
            };
            let words = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
            let floats = |w: &[f32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
            let bytes4: Vec<u8> = (0..4u8).flat_map(|i| [i * 60, 255 - i * 60, i * 20, 255]).collect();
            let rgba8 = buffer(e, 4, RGBA8, &bytes4);
            let uints = buffer(e, 4, R32UI, &words(&[10, 20, 30, 40]));
            let triples = buffer(e, 3, RGB32F, &floats(&[1.0, 0.5, 0.25, 0.0, 1.0, 0.5, 0.25, 0.5, 1.0]));
            // (texture, index, 1 / scale of an unsigned integer result)
            let cases = [(rgba8, 2, false), (rgba8, 99, false), (uints, 2, true), (uints, 7, true), (triples, 1, false), (triples, 3, false)];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            for (i, &(tex, index, integer)) in cases.iter().enumerate() {
                let mut code = vec![mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8)];
                if integer {
                    code.extend([mx::u2f(0, 0), mx::fmul32i(0, 0, 1.0 / 40.0), mx::movf(1, 0.0), mx::movf(2, 0.0), mx::movf(3, 1.0)]);
                }
                code.push(mx::exit());
                let p = e.program(&passthrough_vs(), &mx::fragment(&code, &[], 0xF));
                let handle = e.sampled(tex);
                let (x, y) = (-0.95 + (i % 3) as f32 * 0.65, -0.9 + (i / 3) as f32 * 0.95);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(p, &quad_uv(x, y, x + 0.6, y + 0.85, 0.0, 1.0));
            }
            e.end();
            (t, vec![])
        }
        // A buffer texture whose memory GPU work writes in the same submit: point draws (rasterizer discard) store a float per
        // vertex into it, then fragments fetch the texels (each of four quads one texel; the memory held 0.9 before).
        "buffer_texture_writes" => {
            const POINTS: i32 = 0;
            const ORDER_PRIMITIVES: i32 = 0x2;
            const R32F_FORMAT: i32 = 0x0A;
            let texture = e.texture_with(8, 1, R32F_FORMAT, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            std::ptr::copy_nonoverlapping([0.9f32; 8].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>().as_ptr(), storage as *mut u8, 32);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let mut code = vec![mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ldc(8, 0, mx::sb_desc(0, 0), mx::B64), mx::ald(10, mx::VERTEX_ID, 1), mx::iscadd(11, 10, mx::ZERO, 2)];
            code.extend(mx::iadd_wide(8, 8, 11));
            code.extend([mx::stg(4, 8, 0, mx::B32), mx::ast(POSITION, 0, 4), mx::exit()]);
            let writes = e.program(&mx::vertex(&code), &varying_fs());
            let points: Vec<[f32; 8]> = [0.25, 0.5, 0.75, 1.0].iter().map(|&v| vtx(0.0, 0.0, 0.0, [v, 0.0, 0.0, 1.0])).collect();
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, writes, STAGES_VERTEX_FRAGMENT);
            e.vertices(&points);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 1);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 0, storage as u64, 16);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, POINTS, 0, 4);
            // The second half through a binding of its own: the fetch below spans both bindings' ranges.
            let second: Vec<[f32; 8]> = [0.125, 0.375, 0.625, 0.875].iter().map(|&v| vtx(0.0, 0.0, 0.0, [v, 0.0, 0.0, 1.0])).collect();
            e.vertices(&second);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 0, storage as u64 + 16, 16);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, POINTS, 0, 4);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 0);
            cmd::hle_typed_cb_Barrier(e.cmd, ORDER_PRIMITIVES);
            let handle = e.sampled(texture);
            for index in 0..8 {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8), mx::exit()], &[], 0xF));
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                let x = -0.95 + index as f32 * 0.24;
                e.draw(p, &quad_uv(x, -0.5, x + 0.22, 0.5, 0.0, 1.0));
            }
            e.end();
            (t, vec![])
        }
        // Two queues: one has rendering disabled while the other draws, and the other way round.
        "queues" => {
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &varying_fs());
            let quads = [(-0.9, -0.9, [1.0, 0.0, 0.0, 1.0]), (0.1, -0.9, [0.0, 1.0, 0.0, 1.0]), (-0.9, 0.1, [1.0, 1.0, 0.0, 1.0]), (0.1, 0.1, [0.0, 1.0, 1.0, 1.0])];
            let draw = |e: &mut Env, queue: u64, i: usize| {
                e.queue = queue;
                e.begin();
                let (x, y, c) = quads[i];
                e.draw(p, &quad(x, y, x + 0.8, y + 0.8, 0.0, c));
                e.end();
            };
            let render_enable = |e: &mut Env, queue: u64, enable: u8| {
                e.queue = queue;
                e.begin();
                cmd::hle_typed_cb_SetRenderEnable(e.cmd, enable as u32);
                e.end();
            };
            e.queue = 1;
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_typed_cb_SetRenderEnable(e.cmd, 0);
            e.end();
            // Queue 2 starts with rendering enabled: red. Queue 1 still has it disabled: no green.
            draw(e, 2, 0);
            draw(e, 1, 1);
            render_enable(e, 2, 0);
            // Queue 1 enables: yellow. Queue 2 disabled: no cyan.
            render_enable(e, 1, 1);
            draw(e, 1, 2);
            draw(e, 2, 3);
            (t, vec![])
        }
        "rectangle" => {
            let src = e.texture_with(8, 8, RGBA8, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_RECTANGLE));
            let texels: Vec<u8> = (0..64u32)
                .flat_map(|i| [(i % 8 * 32) as u8, (i / 8 * 32) as u8, if (i % 8 + i / 8) % 2 == 0 { 255 } else { 0 }, 255])
                .collect();
            e.fill(src, &texels);
            // One of the three border colors every API has (MoltenVK has no others).
            let border = [0.0, 0.0, 0.0, 1.0];
            // (wrap, filters, texel range)
            let cases = [
                ([0, 0, 0], (0, 0), (0.0, 8.0)),
                ([7, 7, 7], (1, 1), (-2.0, 10.0)),
                ([1, 1, 1], (0, 0), (-2.0, 10.0)),
                ([6, 6, 6], (0, 0), (-2.0, 10.0)),
                ([7, 7, 7], (5, 1), (0.0, 8.0)),
                ([5, 5, 5], (0, 0), (-2.0, 10.0)),
            ];
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            for (i, &(wrap, filters, (a, b))) in cases.iter().enumerate() {
                let handle = e.sampled_filtered(src, wrap, border, filters);
                let (x, y) = (-0.95 + (i % 3) as f32 * 0.65, -0.9 + (i / 3) as f32 * 0.95);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(p, &quad_uv(x, y, x + 0.6, y + 0.85, a, b));
            }
            e.end();
            (t, vec![])
        }
        // Buffer to texture copies mirrored in x, y and both: each a quadrant of one texture, from the same 8x8 texels.
        "copy_mirror" => {
            let texels: Vec<u8> = (0..64u32)
                .flat_map(|i| [(i % 8 * 32) as u8, (i / 8 * 32) as u8, if (i % 8 + i / 8) % 3 == 0 { 255 } else { 0 }, 255])
                .collect();
            let buffer = e.data(&texels, 0x100);
            let dst = e.texture(16, 16, RGBA8, 0);
            let handle = e.sampled(dst);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            for (i, flags) in [0x0, 0x4, 0x8, 0xC].into_iter().enumerate() {
                let region = [(i % 2 * 8) as i32, (i / 2 * 8) as i32, 0, 8, 8, 1];
                cmd::hle_typed_cb_CopyBufferToTexture(e.cmd, buffer as u64, dst, std::ptr::null(), region.as_ptr(), flags);
            }
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
            e.draw(p, &uv_quad(-0.9, -0.9, 0.9, 0.9));
            e.end();
            (t, vec![])
        }
        // Texture to texture copies between formats: one source in other color encodings and channel counts, scaled and
        // mirrored into a float format, and a float format back.
        "copy_formats" => {
            const RG8: i32 = 13;
            let src = e.texture(8, 8, RGBA8, 0);
            let texels: Vec<u8> = (0..64u32)
                .flat_map(|i| [(i % 8 * 32) as u8, (i / 8 * 32) as u8, if (i % 8 + i / 8) % 3 == 0 { 255 } else { 64 }, 255])
                .collect();
            e.fill(src, &texels);
            // (format, size, flags, copy from the previous destination)
            let cases = [(RGBA8_SRGB, 8, 0, false), (RGBA16F, 8, 0, false), (RGB10A2, 8, 0, false), (RG8, 8, 0, false), (RGBA16F, 16, 0x5, false), (RGBA8, 8, 0, true)];
            let dsts: Vec<usize> = cases.iter().map(|&(f, n, _, _)| e.texture(n, n, f, 0)).collect();
            let handles: Vec<u64> = dsts.iter().map(|&d| e.sampled(d)).collect();
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let p = e.program(&passthrough_vs(), &texture_fs());
            e.begin();
            for (i, &(_, n, flags, chained)) in cases.iter().enumerate() {
                let from = if chained { dsts[1] } else { src };
                let (sn, region) = (if chained { 8 } else { 8 }, [0, 0, 0, n, n, 1]);
                let sregion = [0, 0, 0, sn, sn, 1];
                cmd::hle_typed_cb_CopyTextureToTexture(e.cmd, from, std::ptr::null(), sregion.as_ptr(), dsts[i], std::ptr::null(), region.as_ptr(), flags);
            }
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            for (i, &handle) in handles.iter().enumerate() {
                let (x, y) = (-0.95 + (i % 3) as f32 * 0.65, -0.9 + (i / 3) as f32 * 0.95);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(p, &uv_quad(x, y, x + 0.6, y + 0.85));
            }
            e.end();
            (t, vec![])
        }
        // Scaled and mirrored copies of integer and depth textures, each shown through its own shader.
        "copy_integer_depth" => {
            const RGBA8UI: i32 = 0x27;
            const RGBA8I: i32 = 0x28;
            let integers = e.program(
                &passthrough_vs(),
                &mx::fragment(
                    &[mx::ipa(4, attr(0)), mx::ipa(5, attr(0) + 4), mx::texs_2d(0, 2, 4, 5, 8), mx::u2f(0, 0), mx::u2f(1, 1), mx::u2f(2, 2), mx::fmul32i(0, 0, 1.0 / 255.0), mx::fmul32i(1, 1, 1.0 / 255.0), mx::fmul32i(2, 2, 1.0 / 255.0), mx::movf(3, 1.0), mx::exit()],
                    &[(0, mx::IMAP_PERSPECTIVE)],
                    0xF,
                ),
            );
            let depth = e.program(&passthrough_vs(), &texture_fs());
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            // (format, source texels, destination size, copy flags, shader)
            let color: Vec<u8> = (0..64u32).flat_map(|i| [(i % 8 * 16) as u8, (i / 8 * 16) as u8, if (i % 8 + i / 8) % 3 == 0 { 120 } else { 40 }, 255]).collect();
            let d32: Vec<u8> = (0..64u32).flat_map(|i| (i as f32 / 63.0).to_le_bytes()).collect();
            let d16: Vec<u8> = (0..64u32).flat_map(|i| ((i * 1040) as u16).to_le_bytes()).collect();
            let cases = [(RGBA8UI, &color, 16, 0, integers), (RGBA8I, &color, 8, 4, integers), (DEPTH32F, &d32, 16, 0, depth), (DEPTH16, &d16, 8, 8, depth)];
            let mut shown = Vec::new();
            e.begin();
            for &(fmt, texels, n, flags, _) in &cases {
                let src = e.texture(8, 8, fmt, 0);
                e.fill(src, texels);
                let dst = e.texture(n, n, fmt, 0);
                let (sregion, region) = ([0, 0, 0, 8, 8, 1], [0, 0, 0, n, n, 1]);
                cmd::hle_typed_cb_CopyTextureToTexture(e.cmd, src, std::ptr::null(), sregion.as_ptr(), dst, std::ptr::null(), region.as_ptr(), flags);
                shown.push(e.sampled(dst));
            }
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.0, 1.0]);
            for (i, &handle) in shown.iter().enumerate() {
                let (x, y) = (-0.95 + (i % 2) as f32 * 0.98, -0.95 + (i / 2) as f32 * 0.98);
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                e.draw(cases[i].4, &uv_quad(x, y, x + 0.92, y + 0.92));
            }
            e.end();
            (t, vec![])
        }
        // One draw with two storage bindings, the second covering part of the first: writes through both reach the
        // memory a later draw reads.
        "storage_overlap" => {
            const POINTS: i32 = 0;
            const ORDER_PRIMITIVES: i32 = 0x2;
            const R32F_FORMAT: i32 = 0x0A;
            let texture = e.texture_with(128, 1, R32F_FORMAT, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            std::ptr::copy_nonoverlapping([0.9f32; 128].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>().as_ptr(), storage as *mut u8, 512);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let mut code = vec![mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ldc(8, 0, mx::sb_desc(0, 0), mx::B64), mx::ldc(12, 0, mx::sb_desc(0, 1), mx::B64), mx::ald(10, mx::VERTEX_ID, 1), mx::iscadd(11, 10, mx::ZERO, 2)];
            code.extend(mx::iadd_wide(8, 8, 11));
            code.extend(mx::iadd_wide(12, 12, 11));
            code.extend([mx::stg(4, 8, 0, mx::B32), mx::stg(5, 12, 128, mx::B32), mx::ast(POSITION, 0, 4), mx::exit()]);
            let writes = e.program(&mx::vertex(&code), &varying_fs());
            let points: Vec<[f32; 8]> = [(0.25, 0.125), (0.5, 0.375), (0.75, 0.625), (1.0, 0.875)].iter().map(|&(v, w)| vtx(0.0, 0.0, 0.0, [v, w, 0.0, 1.0])).collect();
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, writes, STAGES_VERTEX_FRAGMENT);
            e.vertices(&points);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 1);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 0, storage as u64, 384);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 1, storage as u64 + 256, 256);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, POINTS, 0, 4);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 0);
            cmd::hle_typed_cb_Barrier(e.cmd, ORDER_PRIMITIVES);
            let handle = e.sampled(texture);
            for index in [0, 1, 2, 3, 96, 97, 98, 99] {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8), mx::exit()], &[], 0xF));
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                let x = -0.95 + (if index < 96 { index } else { index - 92 }) as f32 * 0.24;
                e.draw(p, &quad_uv(x, -0.5, x + 0.22, 0.5, 0.0, 1.0));
            }
            e.end();
            (t, vec![])
        }
        // Two storage bindings of one draw whose union is past what a shadow slot can be (Vulkan): the draw still resolves,
        // and what the first writes reaches the memory a later draw reads.
        "storage_union_limit" => {
            const POINTS: i32 = 0;
            const ORDER_PRIMITIVES: i32 = 0x2;
            const R32F_FORMAT: i32 = 0x0A;
            let texture = e.texture_with(4, 1, R32F_FORMAT, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            std::ptr::copy_nonoverlapping([0.9f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>().as_ptr(), storage as *mut u8, 16);
            // Memory behind it for the bindings.
            e.texture_with(32768, 1, R32F_FORMAT, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let mut code = vec![mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ldc(8, 0, mx::sb_desc(0, 0), mx::B64), mx::ldc(12, 0, mx::sb_desc(0, 1), mx::B64), mx::ald(10, mx::VERTEX_ID, 1), mx::iscadd(11, 10, mx::ZERO, 2)];
            code.extend(mx::iadd_wide(8, 8, 11));
            code.extend(mx::iadd_wide(12, 12, 11));
            code.extend([mx::stg(4, 8, 0, mx::B32), mx::stg(5, 12, 128, mx::B32), mx::ast(POSITION, 0, 4), mx::exit()]);
            let writes = e.program(&mx::vertex(&code), &varying_fs());
            let points: Vec<[f32; 8]> = [(0.25, 0.125), (0.5, 0.375), (0.75, 0.625), (1.0, 0.875)].iter().map(|&(v, w)| vtx(0.0, 0.0, 0.0, [v, w, 0.0, 1.0])).collect();
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, writes, STAGES_VERTEX_FRAGMENT);
            e.vertices(&points);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 1);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 0, storage as u64, 40960);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 1, storage as u64 + 32768, 65536);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, POINTS, 0, 4);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 0);
            cmd::hle_typed_cb_Barrier(e.cmd, ORDER_PRIMITIVES);
            let handle = e.sampled(texture);
            for index in 0..4 {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8), mx::exit()], &[], 0xF));
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                let x = -0.95 + index as f32 * 0.5;
                e.draw(p, &quad_uv(x, -0.5, x + 0.45, 0.5, 0.0, 1.0));
            }
            e.end();
            (t, vec![])
        }
        // Storage bindings of a virtual pool: its mapped half takes the writes, its unmapped half reads zero and drops them.
        "virtual_unmapped" => {
            const POINTS: i32 = 0;
            const ORDER_PRIMITIVES: i32 = 0x2;
            const VIRTUAL: i32 = 0x200;
            const CPU_NO_ACCESS: i32 = 0x1;
            const HALF: usize = 0x4000;
            let (physical_offset, physical) = e.pool_alloc(HALF, HALF);
            std::ptr::write_bytes(physical as *mut u8, 0, HALF);
            let builder = e.alloc(0x100) as *mut nvn::NvnMemoryPoolBuilder;
            nvn::hle_nvnMemoryPoolBuilderSetDefaults(builder);
            nvn::hle_nvnMemoryPoolBuilderSetDevice(builder, e.device);
            nvn::hle_nvnMemoryPoolBuilderSetStorage(builder, 0, 2 * HALF);
            nvn::hle_nvnMemoryPoolBuilderSetFlags(builder, VIRTUAL | CPU_NO_ACCESS);
            let virtual_pool = e.alloc(0x100) as *mut nvn::NvnMemoryPool;
            assert!(nvn::hle_nvnMemoryPoolInitialize(virtual_pool, builder) != 0, "virtual pool");
            let base = (*virtual_pool).memory as u64;
            let request = e.alloc(0x40) as *mut nvn::NvnMappingRequest;
            *request = nvn::NvnMappingRequest {
                physical_pool: e.pool as *const nvn::NvnMemoryPool,
                physical_offset: physical_offset as i64,
                virtual_offset: 0,
                size: HALF as u64,
                storage_class: 0,
            };
            assert!(nvn::hle_nvnMemoryPoolMapVirtual(virtual_pool, 1, request) != 0, "map virtual");
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            let write_code = vec![mx::ald(0, attr(0), 4), mx::ald(4, attr(1), 4), mx::ldc(8, 0, mx::sb_desc(0, 0), mx::B64), mx::ldc(12, 0, mx::sb_desc(0, 1), mx::B64), mx::stg(4, 8, 0, mx::B32), mx::stg(5, 12, 0, mx::B32), mx::ast(POSITION, 0, 4), mx::exit()];
            let writes = e.program(&mx::vertex(&write_code), &varying_fs());
            let read_code = vec![mx::ald(0, attr(0), 4), mx::ldc(8, 0, mx::sb_desc(0, 0), mx::B64), mx::ldc(12, 0, mx::sb_desc(0, 1), mx::B64), mx::ldg(4, 8, 0, mx::B32), mx::ldg(5, 12, 0, mx::B32), mx::movf(6, 0.0), mx::movf(7, 1.0), mx::ast(POSITION, 0, 4), mx::ast(attr(0), 4, 4), mx::exit()];
            let reads = e.program(&mx::vertex(&read_code), &varying_fs());
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 1.0, 1.0]);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 0, base, HALF);
            cmd::hle_typed_cb_BindStorageBuffer(e.cmd, 0, 1, base + HALF as u64, HALF);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, writes, STAGES_VERTEX_FRAGMENT);
            e.vertices(&[vtx(0.0, 0.0, 0.0, [0.5, 0.75, 0.0, 1.0])]);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 1);
            cmd::hle_nvnCommandBufferDrawArrays(e.cmd, POINTS, 0, 1);
            cmd::hle_nvnCommandBufferSetRasterizerDiscard(e.cmd, 0);
            cmd::hle_typed_cb_Barrier(e.cmd, ORDER_PRIMITIVES);
            e.draw(reads, &quad(-0.5, -0.5, 0.5, 0.5, 0.0, [0.0; 4]));
            e.end();
            (t, vec![])
        }
        // A compute stage stores into a buffer texture through an image; later draws fetch its texels.
        "image_buffer_compute" => {
            const IMAGE: i32 = 0x4;
            let texture = e.texture_with(8, 1, RGBA8, IMAGE, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            std::ptr::write_bytes(storage as *mut u8, 0x40, 32);
            let image = e.image(texture);
            // Texel x = (x / 8, 0.5, 0.25, 1).
            let code = [mx::s2r(0, mx::SR_TID_X), mx::u2f(4, 0), mx::fmul32i(4, 4, 1.0 / 8.0), mx::movf(5, 0.5), mx::movf(6, 0.25), mx::movf(7, 1.0), mx::sust_buffer(4, 0, 0xF, mx::IMAGE_HANDLE), mx::exit()];
            let store = e.compute_program(&mx::compute(&code), &mx::compute_control([8, 1, 1]));
            let handle = e.sampled(texture);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 0, image);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, store, STAGE_BITS_COMPUTE);
            cmd::hle_typed_cb_DispatchCompute(e.cmd, 1, 1, 1);
            cmd::hle_typed_cb_Barrier(e.cmd, BARRIER_ALL);
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            for index in 0..8 {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::tlds_1d(0, 2, 4, 8), mx::exit()], &[], 0xF));
                cmd::hle_nvnCommandBufferBindTexture(e.cmd, STAGE_FRAGMENT, 0, handle);
                let x = -0.95 + index as f32 * 0.24;
                e.draw(p, &quad_uv(x, -0.5, x + 0.22, 0.5, 0.0, 1.0));
            }
            e.end();
            (t, vec![])
        }
        // A fragment stage loads texels of a buffer texture through an image.
        "image_buffer_fragment" => {
            const IMAGE: i32 = 0x4;
            let texture = e.texture_with(8, 1, RGBA8, IMAGE, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            let texels: Vec<u8> = (0..8u32).flat_map(|i| [(i * 32) as u8, (255 - i * 32) as u8, 128, 255]).collect();
            std::ptr::copy_nonoverlapping(texels.as_ptr(), storage as *mut u8, texels.len());
            let image = e.image(texture);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_FRAGMENT, 0, image);
            for index in 0..8 {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::suld_buffer(0, 4, 0xF, mx::IMAGE_HANDLE), mx::exit()], &[], 0xF));
                let x = -0.95 + index as f32 * 0.24;
                e.draw(p, &quad(x, -0.5, x + 0.22, 0.5, 0.0, [1.0, 1.0, 1.0, 1.0]));
            }
            e.end();
            (t, vec![])
        }
        // Atomic adds on texels of an integer buffer texture from a compute stage.
        "image_buffer_atomic" => {
            const R32I: i32 = 12;
            const IMAGE: i32 = 0x4;
            let texture = e.texture_with(4, 1, R32I, IMAGE, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            let init: Vec<u8> = [4u32, 5, 6, 7].iter().flat_map(|v| v.to_le_bytes()).collect();
            std::ptr::copy_nonoverlapping(init.as_ptr(), storage as *mut u8, 16);
            let image = e.image(texture);
            // Every invocation adds 3 to texel 1 and its own index to texel 2, two atomics in one program.
            let code = [
                mx::s2r(0, mx::SR_TID_X),
                mx::mov32i(1, 1),
                mx::mov32i(2, 3),
                mx::suatom_buffer(mx::ATOM_ADD, 3, 1, 2, mx::IMAGE_HANDLE),
                mx::mov32i(4, 2),
                mx::suatom_buffer(mx::ATOM_ADD, 5, 4, 0, mx::IMAGE_HANDLE),
                mx::exit(),
            ];
            let program = e.compute_program(&mx::compute(&code), &mx::compute_control([8, 1, 1]));
            let handle = e.sampled(texture);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 0, image);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, program, STAGE_BITS_COMPUTE);
            cmd::hle_typed_cb_DispatchCompute(e.cmd, 1, 1, 1);
            cmd::hle_typed_cb_Barrier(e.cmd, BARRIER_ALL);
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            show_buffer_texels(e, handle, &[0, 1, 2, 3], true);
            e.end();
            (t, vec![])
        }
        // A one-component buffer texture written and read through images: only its component exists.
        "image_buffer_components" => {
            const IMAGE: i32 = 0x4;
            let texture = e.texture_with(8, 1, R32F, IMAGE, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(texture as *const nvn::NvnTexture)).storage;
            std::ptr::write_bytes(storage as *mut u8, 0, 32);
            let image = e.image(texture);
            let code = [mx::s2r(0, mx::SR_TID_X), mx::u2f(4, 0), mx::fmul32i(4, 4, 1.0 / 8.0), mx::movf(5, 0.5), mx::movf(6, 0.25), mx::movf(7, 1.0), mx::sust_buffer(4, 0, 0xF, mx::IMAGE_HANDLE), mx::exit()];
            let store = e.compute_program(&mx::compute(&code), &mx::compute_control([8, 1, 1]));
            let handle = e.sampled(texture);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 0, image);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, store, STAGE_BITS_COMPUTE);
            cmd::hle_typed_cb_DispatchCompute(e.cmd, 1, 1, 1);
            cmd::hle_typed_cb_Barrier(e.cmd, BARRIER_ALL);
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            // The texels through the sampled view, and through an image load (fragment).
            show_buffer_texels(e, handle, &[0, 1, 2, 3, 4, 5, 6, 7], false);
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_FRAGMENT, 0, image);
            for index in [2u32, 6] {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::suld_buffer(0, 4, 0xF, mx::IMAGE_HANDLE), mx::exit()], &[], 0xF));
                let x = if index == 2 { -0.9 } else { 0.1 };
                e.draw(p, &quad(x, 0.6, x + 0.8, 0.9, 0.0, [1.0, 1.0, 1.0, 1.0]));
            }
            e.end();
            (t, vec![])
        }
        // A buffer texture whose memory starts four bytes past a boundary no host texel view can start at.
        "buffer_texture_unaligned" => {
            let texture = e.texture_with(8, 1, RGBA8, 0, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let aligned = (*(texture as *const nvn::NvnTexture)).storage;
            let texels: Vec<u8> = (0..8u32).flat_map(|i| [(i * 32) as u8, (255 - i * 32) as u8, 128, 255]).collect();
            std::ptr::copy_nonoverlapping(texels.as_ptr(), (aligned + 4) as *mut u8, texels.len());
            (*(texture as *mut nvn::NvnTexture)).storage = aligned + 4;
            let handle = e.sampled(texture);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            show_buffer_texels(e, handle, &[0, 1, 2, 3, 4, 5, 6, 7], false);
            e.end();
            (t, vec![])
        }
        // Stores past the end of a buffer image: ignored (the instructions' clamp mode); the memory behind keeps its bytes.
        "image_buffer_bounds" => {
            const IMAGE: i32 = 0x4;
            let whole = e.texture_with(16, 1, RGBA8, IMAGE, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            let storage = (*(whole as *const nvn::NvnTexture)).storage;
            std::ptr::write_bytes(storage as *mut u8, 0x40, 64);
            // The first eight texels of the same memory.
            let part = e.texture_with(8, 1, RGBA8, IMAGE, 1, |b| nvn::hle_nvnTextureBuilderSetTarget(b, TARGET_BUFFER));
            (*(part as *mut nvn::NvnTexture)).storage = storage;
            let image = e.image(part);
            let code = [mx::s2r(0, mx::SR_TID_X), mx::u2f(4, 0), mx::fmul32i(4, 4, 1.0 / 16.0), mx::movf(5, 1.0), mx::movf(6, 0.0), mx::movf(7, 1.0), mx::sust_buffer(4, 0, 0xF, mx::IMAGE_HANDLE), mx::exit()];
            let store = e.compute_program(&mx::compute(&code), &mx::compute_control([16, 1, 1]));
            let handle = e.sampled(whole);
            let t = e.texture(size, size, RGBA8, TEXTURE_COMPRESSIBLE);
            e.begin();
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_COMPUTE, 0, image);
            cmd::hle_nvnCommandBufferBindProgram(e.cmd, store, STAGE_BITS_COMPUTE);
            cmd::hle_typed_cb_DispatchCompute(e.cmd, 1, 1, 1);
            cmd::hle_typed_cb_Barrier(e.cmd, BARRIER_ALL);
            e.targets(&[t], 0);
            e.viewport(0, 0, size, size);
            e.default_state();
            e.clear(0, [0.0, 0.0, 0.5, 1.0]);
            // Loads past the end read zero: a fragment loads texels 6..9 of the eight-texel image.
            show_buffer_texels(e, handle, &[0, 4, 7, 8, 11, 15], false);
            cmd::hle_typed_cb_BindImage(e.cmd, STAGE_FRAGMENT, 0, image);
            for (n, index) in [6u32, 7, 8, 9].into_iter().enumerate() {
                let p = e.program(&passthrough_vs(), &mx::fragment(&[mx::mov32i(4, index), mx::suld_buffer(0, 4, 0xF, mx::IMAGE_HANDLE), mx::exit()], &[], 0xF));
                let x = -0.9 + n as f32 * 0.46;
                e.draw(p, &quad(x, 0.6, x + 0.4, 0.9, 0.0, [1.0, 1.0, 1.0, 1.0]));
            }
            e.end();
            (t, vec![])
        }
        _ => return Err(format!("no scenario {name} (scenarios: {})", NAMES.join(", "))),
    })
}

/// Records scenario `name` and writes it as a capture to `dir`. Once per process (it reserves its memory at a fixed
/// address); the null backend and settings must be installed.
pub fn write(name: &str, dir: &Path) -> Result<(), String> {
    let mut e = unsafe { Env::new()? };
    let (present, _) = unsafe { build(name, &mut e)? };
    let extra = [(BASE as u64, (BASE + OBJECTS) as u64)];
    let submits: Vec<Vec<u64>> = e.handles.iter().map(|&h| vec![h]).collect();
    let summary = super::record::write_capture(dir, 1, &submits, present, [0; 4], &extra)?;
    println!("[gpu-scenario] {name} written to {}: {summary}", dir.display());
    Ok(())
}
