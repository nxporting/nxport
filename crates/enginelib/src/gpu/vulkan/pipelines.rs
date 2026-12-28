// Graphics pipelines by what selects them (Desc), and those the pipeline list's workers made (listed.rs).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ash::vk;

use super::device::Dev;
use super::shader::{Stage, StageId};
use super::{format, state};

/// Attribute stream for attributes a vertex stage reads but the game leaves unbound.
pub const ZERO_STREAM: u32 = 16;

/// A vertex stream: binding, stride, per-instance, attributes (location, VkFormat, offset).
pub type Stream = (u32, u32, bool, Vec<(u32, i32, u32)>);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Desc {
    pub vs: StageId,
    pub gs: Option<StageId>,
    pub fs: Option<StageId>,
    pub topology: i32,
    pub restart: bool,
    pub streams: Vec<Stream>,
    pub blend: [u64; 8],
    pub color_state: u32,
    pub channel_mask: Option<u32>,
    pub depth_stencil: Option<u64>,
    pub polygon: u32,
    pub multisample: u64,
    pub depth_clamp: bool,
    /// Flat inputs come from a primitive's first vertex, not its last.
    pub first_provokes: bool,
    pub colors: Vec<i32>,
    pub depth: i32,
    pub samples: u32,
    pub upper_left: bool,
    pub gl_depth: bool,
    /// No fragments: only the vertex stage runs.
    pub rasterizer_discard: bool,
    /// nvnCommandBufferSetSampleMask.
    pub sample_mask: u32,
    /// The colour state's logic operation (NVNlogicOp; 3 is COPY, none), where the device has logic operations.
    pub logic_op: u32,
    /// nvnCommandBufferSetDepthBounds enabled, where the device has the test (the bounds are dynamic).
    pub depth_bounds: bool,
    /// 16 viewports and scissors, where the game set more than the first and the device has them.
    pub several_viewports: bool,
}

/// The parts of the blend state, blend enables, channel mask and depth-stencil state a pipeline for these targets
/// is made from (state.rs reads no other bits).
pub fn normalize(
    blend: &[u64; 8],
    color_state: u32,
    channel_mask: Option<u32>,
    depth_stencil: Option<u64>,
    colors: &[vk::Format],
    depth: vk::Format,
) -> ([u64; 8], u32, Option<u32>, Option<u64>) {
    let bound = |i: usize| colors.get(i).is_some_and(|&f| f != vk::Format::UNDEFINED);
    let mut b = [0u64; 8];
    let mut enables = 0;
    for i in 0..8 {
        if bound(i) && color_state >> i & 1 != 0 {
            enables |= 1 << i;
            // Zero means the default blend (state::attachment): a nonzero word stays nonzero.
            b[i] = if blend[i] == 0 { 0 } else { blend[i] & 0xF_FFFF_FFFF | 1 << 63 };
        }
    }
    let m = channel_mask.unwrap_or(u32::MAX);
    let mask = Some((0..8).filter(|&i| bound(i)).fold(0, |a, i| a | m & 0xF << (i * 4)));
    let aspects = if depth == vk::Format::UNDEFINED { vk::ImageAspectFlags::empty() } else { format::aspects(depth) };
    let ds = depth_stencil.unwrap_or_else(state::default_depth_stencil);
    let mut used = 0u64;
    if aspects.contains(vk::ImageAspectFlags::DEPTH) {
        used |= 0x3F;
    }
    if aspects.contains(vk::ImageAspectFlags::STENCIL) {
        used |= 0x7F_FFFF_FFC0;
    }
    (b, enables, mask, Some(ds & used))
}

/// A descriptor set layout for both stages and its pipeline layout; whether the set is pushed.
pub type Layout = (vk::DescriptorSetLayout, vk::PipelineLayout, bool);

/// The layout of graphics stages (one set: vertex, geometry, then fragment bindings).
pub unsafe fn layout(
    dev: &Dev,
    vstage: &Stage,
    gstage: Option<&Stage>,
    fstage: Option<&Stage>,
) -> Option<Layout> {
    let mut lb: Vec<vk::DescriptorSetLayoutBinding> = Vec::new();
    for st in std::iter::once(vstage).chain(gstage).chain(fstage) {
        lb.extend(st.bindings.iter().filter(|b| !matches!(b.feed, super::shader::Feed::Bindless { .. })).map(|b| {
            vk::DescriptorSetLayoutBinding::default().binding(b.binding).descriptor_type(b.ty).descriptor_count(b.count).stage_flags(st.stage_flags)
        }));
    }
    let demoted = demote_uniform_buffers(dev.limits.max_descriptor_set_uniform_buffers_dynamic, &mut lb);
    let total: u32 = lb.iter().map(|b| b.descriptor_count).sum();
    // Vertex streams (up to 16, and the zero stream) share the vertex stage's buffer slots.
    let push = dev.push.as_ref().is_some_and(|p| {
        total <= p.max
            && vstage.samplers <= p.samplers
            && gstage.is_none_or(|g| g.samplers <= p.samplers && g.buffers <= p.buffers)
            && fstage.is_none_or(|f| f.samplers <= p.samplers && f.buffers <= p.buffers)
            && vstage.buffers + 17 <= p.buffers
    });
    let flags = if push { vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR } else { vk::DescriptorSetLayoutCreateFlags::empty() };
    let dsl = dev.device.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().flags(flags).bindings(&lb), None).ok()?;
    // Bindless textures: the global set first (the same in every graphics layout, so it stays bound across them),
    // then the stages' own; the textures' words in the push constants.
    let layout = match &dev.bindless {
        Some(g) => {
            let sl = [g.set_layout, dsl];
            let pr = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::ALL_GRAPHICS)
                .offset(0)
                .size(4 * sass2spv::accessor::BINDLESS_PUSH_WORDS)];
            dev.device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sl).push_constant_ranges(&pr), None).ok()?
        }
        None => {
            let sl = [dsl];
            dev.device.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sl), None).ok()?
        }
    };
    note_demoted(dsl, demoted);
    Some((dsl, layout, push))
}

/// Every stage's uniform buffers are dynamic (shader.rs), but a layout may hold only `limit` of them across its stages
/// (maxDescriptorSetUniformBuffersDynamic: 15 on NVIDIA, 8 on AMD). The rest become plain uniform buffers, their offsets
/// written into the set (demoted_uniform_buffers): their bindings, for note_demoted.
pub(super) fn demote_uniform_buffers(limit: u32, bindings: &mut [vk::DescriptorSetLayoutBinding]) -> Vec<u32> {
    let mut dynamic = 0u32;
    let mut demoted = Vec::new();
    for b in bindings.iter_mut().filter(|b| b.descriptor_type == vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC) {
        dynamic += b.descriptor_count;
        if dynamic > limit {
            b.descriptor_type = vk::DescriptorType::UNIFORM_BUFFER;
            demoted.push(b.binding);
        }
    }
    demoted
}

/// Set layout `set_layout` was made with these bindings demoted.
pub(super) fn note_demoted(set_layout: vk::DescriptorSetLayout, demoted: Vec<u32>) {
    if !demoted.is_empty() {
        DEMOTED.lock().unwrap().insert(vk::Handle::as_raw(set_layout), demoted);
        ANY_DEMOTED.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(test)]
mod demote_tests {
    use super::{demote_uniform_buffers, vk};

    #[test]
    fn only_uniform_buffers_past_the_limit_are_demoted() {
        let b = |i: u32, ty| vk::DescriptorSetLayoutBinding::default().binding(i).descriptor_type(ty).descriptor_count(1);
        let (dynamic, plain) = (vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, vk::DescriptorType::UNIFORM_BUFFER);
        let mut l = vec![b(0, dynamic), b(1, vk::DescriptorType::STORAGE_BUFFER), b(2, dynamic), b(3, dynamic)];
        assert_eq!(demote_uniform_buffers(2, &mut l), [3]);
        assert_eq!(l.iter().map(|b| b.descriptor_type).collect::<Vec<_>>(), [dynamic, vk::DescriptorType::STORAGE_BUFFER, dynamic, plain]);
        assert!(demote_uniform_buffers(2, &mut l).is_empty(), "within the limit now");
    }
}

/// Uniform buffer bindings of a set layout that are plain rather than dynamic (demote_uniform_buffers), by the set
/// layout's handle.
static DEMOTED: std::sync::Mutex<rustc_hash::FxHashMap<u64, Vec<u32>>> = std::sync::Mutex::new(rustc_hash::FxHashMap::with_hasher(rustc_hash::FxBuildHasher));
static ANY_DEMOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Gives the writes of set layout `set_layout`'s demoted bindings the plain uniform buffer type (their offsets then go
/// into the set instead of being bound with it).
pub fn demoted_uniform_buffers(set_layout: vk::DescriptorSetLayout, buffers: &mut [(u32, vk::DescriptorType, vk::DescriptorBufferInfo)]) {
    if !ANY_DEMOTED.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let map = DEMOTED.lock().unwrap();
    let Some(d) = map.get(&vk::Handle::as_raw(set_layout)) else { return };
    for b in buffers.iter_mut().filter(|b| b.1 == vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC && d.contains(&b.0)) {
        b.1 = vk::DescriptorType::UNIFORM_BUFFER;
    }
}

/// The pipeline `d` describes.
pub unsafe fn create(
    dev: &Dev,
    d: &Desc,
    vstage: &Stage,
    gstage: Option<&Stage>,
    fstage: Option<&Stage>,
    layout: vk::PipelineLayout,
    cache: vk::PipelineCache,
) -> Result<vk::Pipeline, vk::Result> {
    // Held until the pipeline is made, when these go (Module's Drop).
    let vmodule = vstage.module(dev)?;
    let gmodule = gstage.map(|g| g.module(dev)).transpose()?;
    let fmodule = fstage.map(|f| f.module(dev)).transpose()?;
    let (mut vreq, mut greq, mut freq) = Default::default();
    let mut stages = vec![vmodule.stage(vk::ShaderStageFlags::VERTEX, &mut vreq)];
    if let Some(g) = &gmodule {
        stages.push(g.stage(vk::ShaderStageFlags::GEOMETRY, &mut greq));
    }
    if let Some(f) = &fmodule {
        stages.push(f.stage(vk::ShaderStageFlags::FRAGMENT, &mut freq));
    }
    let mut vb: Vec<vk::VertexInputBindingDescription> = d
        .streams
        .iter()
        .map(|&(stream, stride, per_instance, _)| {
            vk::VertexInputBindingDescription::default()
                .binding(stream)
                .stride(stride)
                .input_rate(if per_instance { vk::VertexInputRate::INSTANCE } else { vk::VertexInputRate::VERTEX })
        })
        .collect();
    let mut va: Vec<vk::VertexInputAttributeDescription> = d
        .streams
        .iter()
        .flat_map(|(stream, _, _, attrs)| {
            attrs.iter().map(move |&(location, format, offset)| {
                vk::VertexInputAttributeDescription::default().location(location).binding(*stream).format(vk::Format::from_raw(format)).offset(offset)
            })
        })
        .collect();
    // Attributes the vertex stage reads but the game leaves unbound read zeros (NVN), from a buffer of zeros.
    let missing: Vec<u32> = vstage.inputs.iter().copied().filter(|l| !va.iter().any(|a| a.location == *l)).collect();
    if !missing.is_empty() {
        vb.push(vk::VertexInputBindingDescription::default().binding(ZERO_STREAM).stride(0).input_rate(vk::VertexInputRate::VERTEX));
        for l in missing {
            // One component: the fetch gives the others 0, 0, 1.
            va.push(vk::VertexInputAttributeDescription::default().location(l).binding(ZERO_STREAM).format(vk::Format::R32_SFLOAT).offset(0));
        }
    }
    let vi = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&vb).vertex_attribute_descriptions(&va);
    let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::from_raw(d.topology)).primitive_restart_enable(d.restart);
    let mut dcc = vk::PipelineViewportDepthClipControlCreateInfoEXT::default().negative_one_to_one(true);
    let viewports = if d.several_viewports { 16 } else { 1 };
    let mut vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(viewports).scissor_count(viewports);
    if d.gl_depth && dev.depth_clip_control {
        vp = vp.push_next(&mut dcc);
    }
    let (cull, front, pm, bias) = state::polygon(d.polygon, d.upper_left);
    let mut last = vk::PipelineRasterizationProvokingVertexStateCreateInfoEXT::default().provoking_vertex_mode(vk::ProvokingVertexModeEXT::LAST_VERTEX);
    let mut rs = vk::PipelineRasterizationStateCreateInfo::default()
        .depth_clamp_enable(d.depth_clamp)
        .rasterizer_discard_enable(d.rasterizer_discard)
        .polygon_mode(pm)
        .cull_mode(cull)
        .front_face(front)
        .depth_bias_enable(bias)
        .line_width(1.0);
    if dev.last_vertex_provokes && !d.first_provokes {
        rs = rs.push_next(&mut last);
    }
    let samples = vk::SampleCountFlags::from_raw(d.samples);
    let sample_mask = [d.sample_mask];
    let ms = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(samples)
        .alpha_to_coverage_enable(d.multisample >> 1 & 1 != 0)
        .sample_mask(&sample_mask);
    let depth_fmt = vk::Format::from_raw(d.depth);
    let has_depth = depth_fmt != vk::Format::UNDEFINED && format::aspects(depth_fmt).contains(vk::ImageAspectFlags::DEPTH);
    let has_stencil = depth_fmt != vk::Format::UNDEFINED && format::aspects(depth_fmt).contains(vk::ImageAspectFlags::STENCIL);
    let ds = state::depth_stencil(d.depth_stencil.unwrap_or_else(state::default_depth_stencil), has_depth, has_stencil)
        .depth_bounds_test_enable(d.depth_bounds && has_depth);
    let mask = d.channel_mask.unwrap_or(u32::MAX);
    let color_fmts: Vec<vk::Format> = d.colors.iter().map(|&f| vk::Format::from_raw(f)).collect();
    // Targets the fragment stage does not write keep their contents (Apple GPUs store zeros there: write mask 0).
    let written = fstage.map_or(u32::MAX, |f| f.outputs);
    let att: Vec<vk::PipelineColorBlendAttachmentState> = color_fmts
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let a = state::attachment(i, d.blend[i], d.color_state, mask);
            let blends = f != vk::Format::UNDEFINED
                && dev.instance.get_physical_device_format_properties(dev.pdev, f).optimal_tiling_features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND);
            let a = if written >> i & 1 != 0 { a } else { a.color_write_mask(vk::ColorComponentFlags::empty()) };
            // Formats that cannot blend (integer targets) are written unblended, as the Switch GPU does.
            if blends { a } else { a.blend_enable(false) }
        })
        .collect();
    // A logic operation other than COPY replaces blending (NVN: arithmetic blending has no effect then).
    let cbs = vk::PipelineColorBlendStateCreateInfo::default()
        .attachments(&att)
        .logic_op_enable(d.logic_op != 3)
        .logic_op(vk::LogicOp::from_raw(d.logic_op as i32));
    let mut dyns = vec![
        vk::DynamicState::VIEWPORT,
        vk::DynamicState::SCISSOR,
        vk::DynamicState::STENCIL_REFERENCE,
        vk::DynamicState::STENCIL_COMPARE_MASK,
        vk::DynamicState::STENCIL_WRITE_MASK,
        vk::DynamicState::BLEND_CONSTANTS,
        vk::DynamicState::DEPTH_BIAS,
    ];
    if dev.wide_lines {
        dyns.push(vk::DynamicState::LINE_WIDTH);
    }
    if d.depth_bounds {
        dyns.push(vk::DynamicState::DEPTH_BOUNDS);
    }
    let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyns);
    let mut ri = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&color_fmts)
        .depth_attachment_format(if has_depth { depth_fmt } else { vk::Format::UNDEFINED })
        .stencil_attachment_format(if has_stencil { depth_fmt } else { vk::Format::UNDEFINED });
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vi)
        .input_assembly_state(&ia)
        .viewport_state(&vp)
        .rasterization_state(&rs)
        .multisample_state(&ms)
        .depth_stencil_state(&ds)
        .color_blend_state(&cbs)
        .dynamic_state(&dy)
        .layout(layout)
        .push_next(&mut ri);
    dev.device.create_graphics_pipelines(cache, &[info], None).map(|p| p[0]).map_err(|(_, e)| e)
}

/// Pipelines and layouts the workers made, for the context to take on a miss.
#[derive(Default)]
struct Made {
    pipelines: HashMap<u64, (vk::Pipeline, vk::PipelineLayout)>,
    layouts: HashMap<(StageId, Option<StageId>, Option<StageId>), Layout>,
}

fn made() -> &'static Mutex<Made> {
    static M: OnceLock<Mutex<Made>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// A pipeline the workers made for `key` (the hash of its Desc).
pub fn take(key: u64) -> Option<(vk::Pipeline, vk::PipelineLayout)> {
    made().lock().unwrap().pipelines.get(&key).copied()
}

/// A layout the workers made for these stages.
pub fn made_layout(vs: StageId, gs: Option<StageId>, fs: Option<StageId>) -> Option<Layout> {
    made().lock().unwrap().layouts.get(&(vs, gs, fs)).copied()
}

/// Adds a pipeline the workers made.
pub fn put(key: u64, p: vk::Pipeline, layout: vk::PipelineLayout) {
    made().lock().unwrap().pipelines.insert(key, (p, layout));
}

/// Adds a layout the workers made for these stages (or returns the one another worker added first).
pub fn put_layout(vs: StageId, gs: Option<StageId>, fs: Option<StageId>, l: Layout) -> Layout {
    *made().lock().unwrap().layouts.entry((vs, gs, fs)).or_insert(l)
}
