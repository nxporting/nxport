// Clears of some of a target's channels or stencil bits: vkCmdClearAttachments ignores write masks, so these are drawn,
// as a triangle with the clear's masks for its write masks.

use super::*;

static VERT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/masked_clear_vert.spv"));
static FLOAT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/masked_clear_float_frag.spv"));
static UINT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/masked_clear_uint_frag.spv"));
static INT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/masked_clear_int_frag.spv"));

const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw());

/// The shaders' push constants: the clear value's words, and the depth.
#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    color: [u32; 4],
    depth: f32,
}

/// What a clear writes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Part {
    /// Channels (NVNclearColorMask: R 1, G 2, B 4, A 8) of a colour target of this kind.
    Color { target: usize, channels: u32, kind: format::Kind },
    /// The depth, or not, and stencil bits.
    DepthStencil { depth: bool },
}

/// The value it writes: a colour's words, or a depth, stencil value and stencil mask.
#[derive(Clone, Copy)]
pub(super) enum Value {
    Color([u32; 4]),
    DepthStencil(f32, u32, u32),
}

/// The attachments a pipeline draws into: their formats (UNDEFINED: none) and samples.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Into {
    pub(super) colors: Vec<vk::Format>,
    pub(super) depth: vk::Format,
    pub(super) samples: vk::SampleCountFlags,
}

pub(super) struct Painter {
    vert: vk::ShaderModule,
    /// Float, uint, int.
    frags: [vk::ShaderModule; 3],
    layout: vk::PipelineLayout,
    pipes: rustc_hash::FxHashMap<(Into, Part), vk::Pipeline>,
}

impl Painter {
    unsafe fn new(dev: &Dev) -> Option<Painter> {
        let d = &dev.device;
        let module = |spv: &[u8]| {
            let words: Vec<u32> = spv.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).ok()
        };
        let ranges = [vk::PushConstantRange::default().stage_flags(STAGES).size(std::mem::size_of::<Params>() as u32)];
        let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges), None).ok()?;
        Some(Painter { vert: module(VERT)?, frags: [module(FLOAT)?, module(UINT)?, module(INT)?], layout, pipes: Default::default() })
    }

    unsafe fn pipeline(&mut self, dev: &Dev, into: &Into, part: Part, cache: vk::PipelineCache) -> Option<vk::Pipeline> {
        if let Some(&p) = self.pipes.get(&(into.clone(), part)) {
            return Some(p);
        }
        let mut stages = vec![vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(self.vert).name(c"main")];
        if let Part::Color { kind, .. } = part {
            let frag = match kind {
                format::Kind::Float => self.frags[0],
                format::Kind::Uint => self.frags[1],
                format::Kind::Sint => self.frags[2],
            };
            stages.push(vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"));
        }
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(into.samples);
        // The stencil write mask and reference are set with the draw.
        let replace = vk::StencilOpState::default()
            .compare_op(vk::CompareOp::ALWAYS)
            .fail_op(vk::StencilOp::REPLACE)
            .pass_op(vk::StencilOp::REPLACE)
            .depth_fail_op(vk::StencilOp::REPLACE)
            .compare_mask(0xFF);
        let depth_stencil = match part {
            Part::Color { .. } => vk::PipelineDepthStencilStateCreateInfo::default(),
            Part::DepthStencil { depth } => vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(depth)
                .depth_write_enable(depth)
                .depth_compare_op(vk::CompareOp::ALWAYS)
                .stencil_test_enable(true)
                .front(replace)
                .back(replace),
        };
        let attachments: Vec<_> = (0..into.colors.len())
            .map(|i| {
                let channels = match part {
                    Part::Color { target, channels, .. } if target == i => channels & 0xF,
                    _ => 0,
                };
                // NVNclearColorMask's bits are Vulkan's.
                vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::from_raw(channels))
            })
            .collect();
        let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR, vk::DynamicState::STENCIL_REFERENCE, vk::DynamicState::STENCIL_WRITE_MASK];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&into.colors);
        if into.depth != vk::Format::UNDEFINED {
            let aspects = format::aspects(into.depth);
            if aspects.contains(vk::ImageAspectFlags::DEPTH) {
                rendering = rendering.depth_attachment_format(into.depth);
            }
            if aspects.contains(vk::ImageAspectFlags::STENCIL) {
                rendering = rendering.stencil_attachment_format(into.depth);
            }
        }
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&multisample)
            .depth_stencil_state(&depth_stencil)
            .color_blend_state(&blend_state)
            .dynamic_state(&dynamic)
            .layout(self.layout)
            .push_next(&mut rendering);
        let p = dev.device.create_graphics_pipelines(cache, &[info], None).ok()?[0];
        self.pipes.insert((into.clone(), part), p);
        Some(p)
    }
}

impl Ctx {
    /// Draws a clear of `part` over `rect`, into attachments `into` of a rendering that has begun.
    pub(super) unsafe fn masked_clear(&mut self, into: &Into, part: Part, value: Value, rect: vk::Rect2D) {
        let cache = self.pipeline_cache();
        if self.masked_clear.is_none() {
            self.masked_clear = Painter::new(&self.dev);
        }
        let made = self.masked_clear.as_mut().and_then(|p| Some((p.pipeline(&self.dev, into, part, cache)?, p.layout)));
        let Some((pipe, layout)) = made else {
            self.warn("masked clear: no pipeline");
            return;
        };
        let (color, depth, stencil, bits) = match value {
            Value::Color(c) => (c, 0.0, 0, 0),
            Value::DepthStencil(d, s, bits) => ([0; 4], d, s, bits),
        };
        // The triangle is clipped outside the depth range.
        let params = Params { color, depth: depth.clamp(0.0, 1.0) };
        // Clears count no samples: a counter of the game's goes on in a query of its own after this.
        let counting = self.occl.active.is_some();
        if counting {
            self.end_query();
        }
        self.rec.cmd(move |dev, cb| {
            let d = &dev.device;
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe);
            let (x, y, w, h) = (rect.offset.x as f32, rect.offset.y as f32, rect.extent.width as f32, rect.extent.height as f32);
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x, y, width: w, height: h, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cb, 0, &[rect]);
            d.cmd_set_stencil_reference(cb, vk::StencilFaceFlags::FRONT_AND_BACK, stencil);
            d.cmd_set_stencil_write_mask(cb, vk::StencilFaceFlags::FRONT_AND_BACK, bits);
            let bytes = std::slice::from_raw_parts(&params as *const Params as *const u8, std::mem::size_of::<Params>());
            d.cmd_push_constants(cb, layout, STAGES, 0, bytes);
            d.cmd_draw(cb, 3, 1, 0, 0);
        });
        self.engine_drew();
        if counting {
            self.begin_query();
        }
    }

    /// The current pass's attachments, for masked_clear.
    pub(super) fn pass_attachments(&self) -> Option<Into> {
        let p = self.pass.as_ref()?;
        Some(Into {
            colors: p.colors.iter().map(|c| c.map_or(vk::Format::UNDEFINED, |c| c.1)).collect(),
            depth: p.depth.map_or(vk::Format::UNDEFINED, |d| d.1),
            samples: p.samples,
        })
    }

    /// After a draw of the engine's own: the game's next one binds and sets everything of its own again.
    pub(super) fn engine_drew(&mut self) {
        self.bound = Bound::default();
        self.rec.op(record::Op::Unbound);
        self.dynamic_memo = None;
        self.dynamic_seen = None;
    }
}
