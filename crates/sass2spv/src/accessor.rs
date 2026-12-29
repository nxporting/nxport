// What the translator asks about the GPU and the guest: the stage's code and constant bank, and fixed answers for
// state only known at draw time. The answers are the ones the engine's shader cache is built with.

use std::cell::Cell;

use crate::types::{AlphaTestOp, AttributeType, InputTopology, SamplerType, SetBindingPair, TessPatchType, TessSpacing, TextureFormat};

/// Binding numbers go to spirv-cross verbatim (--msl-decoration-binding), so each Metal resource class gets its own
/// range: buffer(0..17) constant buffers, buffer(18..) storage buffers, texture(0..) sampled textures,
/// texture(IMAGE_BASE..) storage images.
pub const STORAGE_BUFFER_BASE: i32 = 18;
pub const IMAGE_BASE: i32 = 96;
/// Binding 0 is the translator's support buffer; the game's driver constant buffer 0 moves to the unused 17.
pub const DRIVER_CBUF_BINDING: i32 = 17;

/// What the translation targets, where its output depends on it. The default is the engine's Metal path (MSL, and the
/// SPIR-V it was checked against).
#[derive(Clone, Debug)]
pub struct Host {
    /// The host maps NVN's -1..1 depth range itself; without it a GL depth mode is converted in the vertex stage.
    pub depth_clip_control: bool,
    pub shader_float64: bool,
    pub fragment_shader_interlock: bool,
    /// Vertex fetches convert *_UI2F / *_I2F data to float; without them the vertex stage does.
    pub scaled_vertex_formats: bool,
    pub image_gather_extended: bool,
    /// gl_BaseVertex and friends (DrawParameters): unused while draw parameters come from the driver constant buffer.
    pub draw_parameters: bool,
    /// A fragment stage that can discard writes its depth (FragCoord.z, a promise of depth greater or equal) when the
    /// pipeline has a depth target: on Apple GPUs the depth such a shader leaves is not always bit-identical to the depth
    /// a later draw of the same triangle is tested with (the Metal path's msl_specialize does the same).
    pub discard_writes_depth: bool,
    /// Constant buffer reads beyond the bound size return zero (as on the GPU) by a check in the shader, against sizes the
    /// host writes into the support buffer (properties::SUPPORT_CBUF_LIMITS_OFFSET): for hosts whose bounds checking does
    /// not cover uniform buffers (MoltenVK). SPIR-V only; the Metal path's msl_specialize does its own.
    pub cbuf_limits: bool,
    /// No NoContraction on floating-point results except those a position output depends on (transforms::
    /// position_precise), invariant positions: for hosts whose shader compiler turns NoContraction into unoptimized calls
    /// (MoltenVK's SPIRV-Cross, one call per add or multiply: several times the GPU time).
    pub reduced_precision: bool,
    /// Every resource of the stage in this descriptor set, textures numbered from TEXTURE_BASE_ONE_SET (Vulkan, one set
    /// per stage). None: Ryujinx's sets (uniform buffers 0, images 1, storage buffers 2, textures 3).
    pub stage_set: Option<i32>,
    /// Added to every binding the module declares (the manifest keeps the unshifted numbers): stages sharing one
    /// descriptor set keep their bindings apart.
    pub binding_base: i32,
    /// Fragment stages: the user locations the vertex stage paired with it writes (bit N = location N). Inputs at other
    /// locations read zero (the Metal path's function constants 48 + N do the same): Metal refuses to link a fragment
    /// function reading a varying its vertex function does not write, while the Switch GPU leaves it undefined. None:
    /// every input is linked.
    pub fragment_inputs: Option<u32>,
    /// Samplers a stage may bind (0: no limit). A stage needing more samples its textures through a sampler table
    /// (properties::sampler_table_plan): Metal without argument buffers (MoltenVK) has 16 per stage.
    pub sampler_slots: u32,
    /// MSL: sampled textures whose handles are in the bound texture table read their texture and sampler from the
    /// host's descriptor heaps (TEXTURE_HEAP_* in the driver constant buffer) instead of bound slots.
    pub texture_heap: bool,
    /// Graphics stages sample their textures through the host's global arrays (BINDLESS_SET) instead of a binding
    /// each: the push constants hold one word per texture (properties::bindless_plan), an index into the array of its
    /// view type (low 20 bits) and one into the sampler array (high 12 bits), as NVN packs a handle. Not with
    /// sampler_slots.
    pub bindless_textures: bool,
    /// Texture and image arrays get descriptor set 4 (one set for every array of the stage); without (Vulkan, MSL),
    /// they take `length` consecutive bindings like other textures (MSL: an array<> parameter over that many texture /
    /// sampler slots; Vulkan: one binding of descriptor count `length` in the stage's set).
    pub array_sets: bool,
    /// MSL: the array an indexed fragment input reads already holds the plane values (perspective varyings times
    /// gl_FragCoord.w, others as they are), so IPA does not scale them again.
    pub scaled_indexed_inputs: bool,
    /// Sampled textures the bound texture of which is a buffer texture (texel fetches from memory): the stage is translated
    /// for them, as the descriptor the game binds there decides the type, which the code does not say.
    pub buffer_textures: Vec<BufferTexture>,
}

/// What a buffer texture's texels are read as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferElement {
    Float,
    Uint,
    Sint,
}

/// A sampled buffer texture, by where its handle is (as the manifest names a texture binding). `triple`: three 32-bit
/// components per texel, which no host has as a texel buffer: the host binds the memory as single 32-bit components
/// (three times as many) and the shader reads each texel as three of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferTexture {
    pub handle: i32,
    pub cbuf_slot: i32,
    pub element: BufferElement,
    pub triple: bool,
}

impl Host {
    pub fn buffer_texture(&self, handle: i32, cbuf_slot: i32) -> Option<&BufferTexture> {
        self.buffer_textures.iter().find(|b| b.handle == handle && b.cbuf_slot == cbuf_slot)
    }
}

/// Driver constant buffer bytes used with Host::texture_heap: GPU addresses (u64) of one texture heap per
/// MTLTextureType value (0..8) and of the sampler heap (TEXTURE_HEAP_SAMPLERS), then the stage's bound texture handles
/// by handle index (one u32 each: texture heap index in the low 20 bits, sampler heap index above).
pub const TEXTURE_HEAP_ADDRESSES: i32 = 0xd00;
pub const TEXTURE_HEAP_SAMPLERS: u32 = 9;
pub const TEXTURE_HEAP_HANDLES: i32 = 0xd60;
/// Driver constant buffer bytes of the MSL backend: the LOD bias (f32) of the sampler at each texture binding
/// 0..LOD_BIAS_SLOTS, which Metal sampler states cannot carry. Every sample adds its slot's value (msl/tex.rs).
pub const LOD_BIAS_OFFSET: i32 = 0xf80;
pub const LOD_BIAS_SLOTS: i32 = 32;
/// The sampler border colors the shader applies itself (Metal has three fixed ones): per binding slot 0..LOD_BIAS_SLOTS,
/// BORDER_STRIDE bytes at BORDER_OFFSET: the RGBA color (f32), then a mode word: bits 0..2 the axes with a border wrap mode,
/// bit 3 minification and bit 4 magnification are linear, bits 5..6 the mip filter (0 none, 1 nearest, 2 linear).
pub const BORDER_OFFSET: i32 = 0x1000;
pub const BORDER_STRIDE: i32 = 32;
/// The bound size in bytes of the storage buffer at each Metal binding 0..STORAGE_SIZE_SLOTS (u32; 0 where none is bound): the MSL
/// backend drops stores past it and reads zero there (msl/ops.rs).
pub const STORAGE_SIZE_OFFSET: i32 = BORDER_OFFSET + LOD_BIAS_SLOTS * BORDER_STRIDE;
pub const STORAGE_SIZE_SLOTS: i32 = 32;
/// Size of the driver constant buffer the engine writes.
pub const DRIVER_CBUF_SIZE: i32 = STORAGE_SIZE_OFFSET + STORAGE_SIZE_SLOTS * 4;

impl Default for Host {
    fn default() -> Self {
        Host {
            depth_clip_control: true,
            shader_float64: true,
            fragment_shader_interlock: true,
            scaled_vertex_formats: true,
            image_gather_extended: true,
            draw_parameters: true,
            discard_writes_depth: false,
            cbuf_limits: false,
            reduced_precision: false,
            stage_set: None,
            binding_base: 0,
            fragment_inputs: None,
            sampler_slots: 0,
            texture_heap: false,
            bindless_textures: false,
            array_sets: true,
            scaled_indexed_inputs: false,
            buffer_textures: Vec::new(),
        }
    }
}

/// Host::bindless_textures: the set of the global arrays (the stage's own resources move to set 1). Image arrays are at
/// the binding of their VkImageViewType's value (1D 0, 2D 1, 3D 2, cube 3, 1D array 4, 2D array 5, cube array 6),
/// the samplers at BINDLESS_SAMPLERS.
pub const BINDLESS_SET: i32 = 0;
pub const BINDLESS_SAMPLERS: i32 = 7;
/// The push constant words of all stages (128 bytes, the least Vulkan guarantees).
pub const BINDLESS_PUSH_WORDS: u32 = 32;

/// Host::bindless_textures: the push constant words of a stage (first, count); graphics stages only.
pub fn bindless_words(stage: crate::types::ShaderStage) -> Option<(u32, u32)> {
    use crate::types::ShaderStage as S;
    match stage {
        S::Vertex => Some((0, 8)),
        S::Geometry => Some((8, 4)),
        S::Fragment => Some((12, 20)),
        _ => None,
    }
}

/// Textures' first binding when a stage has one set (Host::stage_set): above uniform (0..=17), storage (18..) and image
/// (96..) bindings.
pub const TEXTURE_BASE_ONE_SET: i32 = 128;

/// Draw-time state the translator assumes (GpuGraphicsState).
#[derive(Clone, Debug)]
pub struct GraphicsState {
    pub early_z_force: bool,
    pub topology: InputTopology,
    pub tess_cw: bool,
    pub tess_patch_type: TessPatchType,
    pub tess_spacing: TessSpacing,
    pub alpha_to_coverage_enable: bool,
    pub alpha_to_coverage_dither_enable: bool,
    pub viewport_transform_disable: bool,
    pub depth_mode: bool,
    pub program_point_size_enable: bool,
    pub point_size: f32,
    pub alpha_test_compare: AlphaTestOp,
    pub alpha_test_reference: f32,
    pub attribute_types: [AttributeType; 32],
    pub has_constant_buffer_draw_parameters: bool,
    pub fragment_output_types: [AttributeType; 8],
    pub dual_source_blend_enable: bool,
    pub y_negate_enabled: bool,
    pub origin_upper_left: bool,
    pub halve_primitive_id: bool,
}

impl GraphicsState {
    /// The engine's state: registers are untyped on the Switch GPU, so inputs and outputs are raw 32-bit unsigned
    /// values (msl_specialize retypes them per draw); NVN has no alpha test.
    pub fn engine() -> GraphicsState {
        GraphicsState {
            early_z_force: false,
            topology: InputTopology::Points,
            tess_cw: false,
            tess_patch_type: TessPatchType::Triangles,
            tess_spacing: TessSpacing::EqualSpacing,
            alpha_to_coverage_enable: false,
            alpha_to_coverage_dither_enable: false,
            viewport_transform_disable: false,
            depth_mode: false,
            program_point_size_enable: false,
            point_size: 1.0,
            alpha_test_compare: AlphaTestOp::Always,
            alpha_test_reference: 0.0,
            attribute_types: [AttributeType::Uint; 32],
            has_constant_buffer_draw_parameters: true,
            fragment_output_types: [AttributeType::Uint; 8],
            dual_source_blend_enable: false,
            y_negate_enabled: false,
            origin_upper_left: false,
            halve_primitive_id: false,
        }
    }

    /// default(GpuGraphicsState), what compute definitions hold.
    pub fn zeroed() -> GraphicsState {
        GraphicsState {
            point_size: 0.0,
            alpha_test_compare: AlphaTestOp::Always,
            attribute_types: [AttributeType::Float; 32],
            has_constant_buffer_draw_parameters: false,
            fragment_output_types: [AttributeType::Float; 8],
            ..GraphicsState::engine()
        }
    }
}

pub struct GpuAccessor {
    code: Vec<u64>,
    is_compute: bool,
    stage: Vec<u8>,
    cb1_offset: i32,
    next_texture: Cell<i32>,
    next_image: Cell<i32>,
    next_compute_buffer: Cell<i32>,
    pub local_size: [i32; 3],
    pub shared_memory_size: i32,
    pub local_memory_size: i32,
    pub log: bool,
    /// Draw-time state to translate for (a backend that specializes per pipeline); None: GraphicsState::engine().
    pub state: Option<GraphicsState>,
    pub host: Host,
}

impl GpuAccessor {
    /// `sass`: the code (from the shader program header for graphics stages); `stage`: the whole NVN stage data the
    /// constant bank offset refers to.
    pub fn new(sass: &[u8], is_compute: bool, stage: &[u8], cb1_offset: i32) -> GpuAccessor {
        let code = sass.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
        GpuAccessor {
            code,
            is_compute,
            stage: stage.to_vec(),
            cb1_offset,
            next_texture: Cell::new(0),
            next_image: Cell::new(0),
            next_compute_buffer: Cell::new(1),
            local_size: [1, 1, 1],
            shared_memory_size: 0,
            local_memory_size: 0,
            log: false,
            state: None,
            host: Host::default(),
        }
    }

    /// The code from byte `address` on (GetCode).
    pub fn code(&self, address: u64) -> &[u64] {
        let index = (address / 8) as usize;
        self.code.get(index..).unwrap_or(&[])
    }

    /// Reads constant buffer 1 (indirect-branch jump tables); None when the stage's bank is not known (no control section)
    /// or the read lies outside it.
    pub fn constant_buffer1_read(&self, offset: i32) -> Option<u32> {
        let at = self.cb1_offset as i64 + offset as i64;
        if self.cb1_offset < 0 || offset < 0 || at + 4 > self.stage.len() as i64 {
            return None;
        }
        Some(u32::from_le_bytes(self.stage[at as usize..at as usize + 4].try_into().unwrap()))
    }

    fn next(c: &Cell<i32>, n: i32) -> i32 {
        let v = c.get();
        c.set(v + n);
        v
    }

    /// The descriptor set for resources of Ryujinx's set `set`.
    pub fn set_for(&self, set: i32) -> i32 {
        self.host.stage_set.unwrap_or(set)
    }

    pub fn create_constant_buffer_binding(&self, index: i32) -> SetBindingPair {
        if self.is_compute {
            SetBindingPair::new(self.set_for(0), Self::next(&self.next_compute_buffer, 1))
        } else {
            SetBindingPair::new(self.set_for(0), if index == 0 { DRIVER_CBUF_BINDING } else { index })
        }
    }

    pub fn create_image_binding(&self, count: i32, _is_buffer: bool) -> SetBindingPair {
        SetBindingPair::new(self.set_for(1), IMAGE_BASE + Self::next(&self.next_image, count))
    }

    /// Compute kernels have no vertex buffers and may use up to 16 storage buffers: their constant and storage
    /// buffers are numbered compactly from 1 (0 is the support buffer) so they fit Metal's 31 buffer slots.
    pub fn create_storage_buffer_binding(&self, index: i32) -> SetBindingPair {
        if self.is_compute {
            SetBindingPair::new(self.set_for(2), Self::next(&self.next_compute_buffer, 1))
        } else {
            SetBindingPair::new(self.set_for(2), STORAGE_BUFFER_BASE + index)
        }
    }

    pub fn create_texture_binding(&self, count: i32, _is_buffer: bool) -> SetBindingPair {
        let base = if self.host.stage_set.is_some() { TEXTURE_BASE_ONE_SET } else { 0 };
        SetBindingPair::new(self.set_for(3), base + Self::next(&self.next_texture, count))
    }

    pub fn create_extra_set(&self) -> i32 {
        if self.host.array_sets {
            4
        } else {
            -1
        }
    }

    pub fn graphics_state(&self) -> GraphicsState {
        self.state.clone().unwrap_or_else(GraphicsState::engine)
    }

    pub fn log_msg(&self, message: &str) {
        if self.log {
            eprintln!("[log] {message}");
        }
    }

    // Fixed answers (IGpuAccessor queries).
    pub fn constant_buffer_use(&self) -> u32 {
        u32::MAX
    }
    pub fn has_unaligned_storage_buffer(&self) -> bool {
        false
    }
    pub fn host_gather_bias_precision(&self) -> i32 {
        0
    }
    pub fn host_reduced_precision(&self) -> bool {
        self.host.reduced_precision
    }
    pub fn host_has_front_facing_bug(&self) -> bool {
        false
    }
    pub fn host_has_vector_indexing_bug(&self) -> bool {
        false
    }
    pub fn host_storage_buffer_offset_alignment(&self) -> i32 {
        16
    }
    /// Apple Silicon SIMD width.
    pub fn host_subgroup_size(&self) -> i32 {
        32
    }
    pub fn host_supports_bgra_format(&self) -> bool {
        true
    }
    pub fn host_supports_fragment_shader_interlock(&self) -> bool {
        self.host.fragment_shader_interlock
    }
    pub fn host_supports_fragment_shader_ordering_intel(&self) -> bool {
        false
    }
    pub fn host_supports_geometry_shader(&self) -> bool {
        false
    }
    pub fn host_supports_geometry_shader_passthrough(&self) -> bool {
        false
    }
    pub fn host_supports_image_load_formatted(&self) -> bool {
        true
    }
    pub fn host_supports_layer_vertex_tessellation(&self) -> bool {
        true
    }
    pub fn host_supports_non_constant_texture_offset(&self) -> bool {
        true
    }
    pub fn host_supports_scaled_vertex_formats(&self) -> bool {
        self.host.scaled_vertex_formats
    }
    pub fn host_supports_separate_sampler(&self) -> bool {
        true
    }
    pub fn host_supports_shader_ballot(&self) -> bool {
        true
    }
    pub fn host_supports_shader_barrier_divergence(&self) -> bool {
        true
    }
    pub fn host_supports_shader_float64(&self) -> bool {
        self.host.shader_float64
    }
    /// The interface's default (the engine's accessor does not override it).
    pub fn host_supports_shader_non_uniform_indexing(&self) -> bool {
        false
    }
    pub fn host_supports_snorm_buffer_texture_format(&self) -> bool {
        true
    }
    pub fn host_supports_texture_gather_offsets(&self) -> bool {
        true
    }
    pub fn host_supports_texture_shadow_lod(&self) -> bool {
        true
    }
    pub fn host_supports_transform_feedback(&self) -> bool {
        false
    }
    pub fn host_supports_viewport_index_vertex_tessellation(&self) -> bool {
        true
    }
    pub fn host_supports_viewport_mask(&self) -> bool {
        false
    }
    pub fn host_supports_depth_clip_control(&self) -> bool {
        self.host.depth_clip_control
    }
    pub fn sampler_array_length_from_pool(&self) -> i32 {
        0
    }
    pub fn sampler_type(&self, handle: i32, cbuf_slot: i32) -> SamplerType {
        if self.host.buffer_texture(handle, cbuf_slot).is_some() {
            return SamplerType::TEXTURE_BUFFER;
        }
        SamplerType::TEXTURE_2D
    }
    pub fn texture_array_length_from_buffer(&self, _slot: i32) -> i32 {
        0
    }
    pub fn texture_array_length_from_pool(&self) -> i32 {
        0
    }
    pub fn texture_coord_normalized(&self, _handle: i32, _cbuf_slot: i32) -> bool {
        true
    }
    pub fn texture_format(&self, _handle: i32, _cbuf_slot: i32) -> TextureFormat {
        TextureFormat::R8G8B8A8Unorm
    }
    pub fn transform_feedback_enabled(&self) -> bool {
        false
    }
}
