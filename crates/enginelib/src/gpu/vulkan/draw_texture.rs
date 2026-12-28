// nvnCommandBufferDrawTexture: a textured rectangle drawn into color target 0, with the current blend state, channel
// mask and scissor; depth and stencil tests off, level 0 of the texture through its handle's sampler.

use super::*;

static VERT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/draw_texture_vert.spv"));
static FRAG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/draw_texture_frag.spv"));

/// The shaders' push constants.
#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    dst: [f32; 4],
    src: [f32; 4],
    target: [f32; 2],
}

const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::VERTEX;

/// The shaders and their layout, and the pipelines by what they are made from (attachment formats, samples, target 0's
/// blend word, whether it blends, its channel mask).
pub(super) struct Painter {
    vert: vk::ShaderModule,
    frag: vk::ShaderModule,
    layout: vk::PipelineLayout,
    pipes: rustc_hash::FxHashMap<Key, vk::Pipeline>,
}

type Key = (Vec<i32>, i32, u32, u64, bool, u32);

impl Painter {
    unsafe fn new(dev: &Dev) -> Option<Painter> {
        let d = &dev.device;
        let module = |spv: &[u8]| {
            let words: Vec<u32> = spv.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).ok()
        };
        let binding = |b: u32, ty: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(ty).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let bindings = [binding(0, vk::DescriptorType::SAMPLED_IMAGE), binding(1, vk::DescriptorType::SAMPLER)];
        let info = vk::DescriptorSetLayoutCreateInfo::default().flags(vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR).bindings(&bindings);
        let set_layouts = [d.create_descriptor_set_layout(&info, None).ok()?];
        let ranges = [vk::PushConstantRange::default().stage_flags(STAGES).size(std::mem::size_of::<Params>() as u32)];
        let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&ranges), None).ok()?;
        Some(Painter { vert: module(VERT)?, frag: module(FRAG)?, layout, pipes: Default::default() })
    }

    unsafe fn pipeline(&mut self, dev: &Dev, key: Key, cache: vk::PipelineCache) -> Option<vk::Pipeline> {
        if let Some(&p) = self.pipes.get(&key) {
            return Some(p);
        }
        let (colors, depth, samples, blend, blending, mask) = &key;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(self.vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(self.frag).name(c"main"),
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::from_raw(*samples));
        let depth_stencil = vk::PipelineDepthStencilStateCreateInfo::default();
        let formats: Vec<vk::Format> = colors.iter().map(|&f| vk::Format::from_raw(f)).collect();
        // Target 0 as its state says; nothing is written to the others.
        let attachments: Vec<_> = (0..formats.len()).map(|i| if i == 0 { state::attachment(0, *blend, *blending as u32, *mask) } else { Default::default() }).collect();
        let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR, vk::DynamicState::BLEND_CONSTANTS];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        let depth = vk::Format::from_raw(*depth);
        if depth != vk::Format::UNDEFINED {
            let aspects = format::aspects(depth);
            if aspects.contains(vk::ImageAspectFlags::DEPTH) {
                rendering = rendering.depth_attachment_format(depth);
            }
            if aspects.contains(vk::ImageAspectFlags::STENCIL) {
                rendering = rendering.stencil_attachment_format(depth);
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
        self.pipes.insert(key, p);
        Some(p)
    }
}

impl Ctx {
    pub(super) unsafe fn draw_texture(&mut self, handle: u64, dst: [f32; 4], src: [f32; 4]) {
        if self.st.render_disabled || !self.begin_pass() {
            return;
        }
        let Some(Some((_, _, nvn_fmt))) = self.pass.as_ref().and_then(|p| p.colors.first()).copied() else { return };
        if format::kind(nvn_fmt) != format::Kind::Float {
            self.warn(format!("DrawTexture into NVN format {nvn_fmt} is not drawable"));
            return;
        }
        if self.dev.push_ext.is_none() {
            self.warn("DrawTexture needs push descriptors, which this device lacks");
            return;
        }
        let (view, sampler) = self.texture_binding(Some(handle), vk::ImageViewType::TYPE_2D, false, true, None);
        // The texture's own first level, whichever its view begins with.
        let first = crate::nvn::api::lookup_pool_texture((handle & 0xFFFFF) as i32).and_then(|(obj, v)| {
            let mut v = v.filter(|v| v.min_level > 0)?;
            (v.min_level, v.num_levels) = (0, 1);
            let (_, t) = crate::nvn::api::texture_snapshot(obj)?;
            self.tex.sampled_view(&self.dev, &t, Some(&v), vk::ImageViewType::TYPE_2D)
        });
        let view = if view == vk::ImageView::null() { view } else { first.unwrap_or(view) };
        // A feedback copy ended the pass: it resumes (loading what was rendered).
        if view == vk::ImageView::null() || !self.begin_pass() {
            return;
        }
        let p = self.pass.as_ref().unwrap();
        let (w, h) = p.extent;
        let key = (
            p.colors.iter().map(|c| c.map_or(vk::Format::UNDEFINED, |c| c.1).as_raw()).collect(),
            p.depth.map_or(vk::Format::UNDEFINED, |d| d.1).as_raw(),
            p.samples.as_raw(),
            self.st.blend[0],
            self.st.color_state & 1 != 0,
            self.st.channel_mask.unwrap_or(u32::MAX) & 0xF,
        );
        let Some((scissor, _)) = self.clear_rect(w, h) else { return };
        let cache = self.pipeline_cache();
        if self.draw_texture.is_none() {
            self.draw_texture = Painter::new(&self.dev);
        }
        let made = self.draw_texture.as_mut().and_then(|t| Some((t.pipeline(&self.dev, key, cache)?, t.layout)));
        let Some((pipe, layout)) = made else {
            self.warn("DrawTexture: no pipeline");
            return;
        };
        self.ensure_begun();
        crate::gpu::history::journal_fmt(format_args!("draw texture {handle:#x} {src:?} -> {dst:?}"));
        let params = Params { dst, src, target: [w as f32, h as f32] };
        let constants = self.st.blend_color;
        self.rec.cmd(move |dev, cb| {
            let d = &dev.device;
            let Some(push) = dev.push_ext.as_ref() else { return };
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe);
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cb, 0, &[scissor]);
            d.cmd_set_blend_constants(cb, &constants);
            let image = [vk::DescriptorImageInfo::default().image_view(view).image_layout(vk::ImageLayout::GENERAL)];
            let smp = [vk::DescriptorImageInfo::default().sampler(sampler)];
            let writes = [
                vk::WriteDescriptorSet::default().dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&image),
                vk::WriteDescriptorSet::default().dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&smp),
            ];
            push.cmd_push_descriptor_set(cb, vk::PipelineBindPoint::GRAPHICS, layout, 0, &writes);
            let bytes = std::slice::from_raw_parts(&params as *const Params as *const u8, std::mem::size_of::<Params>());
            d.cmd_push_constants(cb, layout, STAGES, 0, bytes);
            d.cmd_draw(cb, 4, 1, 0, 0);
        });
        self.engine_drew();
        // What a later draw samples of an attachment copied in this feedback epoch is copied again.
        if !self.fb_taken.is_empty() {
            self.fb_epoch += 1;
            self.fb_taken.clear();
            self.fb_dirty = None;
        }
        if let Some(p) = self.pass.as_mut() {
            p.draws += 1;
        }
    }
}
