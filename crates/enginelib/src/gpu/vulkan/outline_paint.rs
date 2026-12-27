// The editor's selection outline, painted over the presented picture (outline.frag): what the frame's draws of the
// selected one left (exec/outline.rs) against the world's depth target.

use ash::vk;

use super::device::Dev;

static VERT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/outline_vert.spv"));
static FRAG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/outline_frag.spv"));

/// The swapchain's format (window.rs).
const COLOR_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;

/// The outline's colour (as the Metal backend paints it).

/// What a frame has to outline: its selected one's depth and the world's (depth views, GENERAL layout), the world's view
/// in that target (x, y, width, height), the value the first was cleared to, and whether its rows run bottom-up.
pub struct OutlinePaint {
    pub sel: vk::ImageView,
    pub world: vk::ImageView,
    pub view: [f32; 4],
    pub far: f32,
    pub flip: bool,
}

/// outline.frag's push constants.
#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    picture: [f32; 4],
    view: [f32; 4],
    color: [f32; 4],
    far: f32,
    flip: f32,
    reach: f32,
    pad: f32,
}

pub(super) struct Painter {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    sampler: vk::Sampler,
    /// The swapchain images' views, by image.
    views: Vec<(vk::Image, vk::ImageView)>,
}

impl Painter {
    /// None without push descriptors.
    pub(super) unsafe fn new(dev: &Dev) -> Option<Painter> {
        dev.push_ext.as_ref()?;
        let d = &dev.device;
        let module = |spv: &[u8]| {
            let words: Vec<u32> = spv.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).ok()
        };
        let (vert, frag) = (module(VERT)?, module(FRAG)?);
        let binding = |b: u32, ty: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(ty).descriptor_count(1).stage_flags(vk::ShaderStageFlags::FRAGMENT)
        };
        let bindings = [binding(0, vk::DescriptorType::SAMPLED_IMAGE), binding(1, vk::DescriptorType::SAMPLED_IMAGE), binding(2, vk::DescriptorType::SAMPLER)];
        let set_layout = d
            .create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().flags(vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR_KHR).bindings(&bindings),
                None,
            )
            .ok()?;
        let ranges = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).size(std::mem::size_of::<Params>() as u32)];
        let set_layouts = [set_layout];
        let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&ranges), None).ok()?;
        let sampler = d
            .create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::NEAREST)
                    .min_filter(vk::Filter::NEAREST)
                    .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                None,
            )
            .ok()?;
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().polygon_mode(vk::PolygonMode::FILL).cull_mode(vk::CullModeFlags::NONE).line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let blend = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
        let blend_state = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend);
        let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
        let formats = [COLOR_FORMAT];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&multisample)
            .color_blend_state(&blend_state)
            .dynamic_state(&dynamic)
            .layout(layout)
            .push_next(&mut rendering);
        let made = d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
        d.destroy_shader_module(vert, None);
        d.destroy_shader_module(frag, None);
        let pipeline = match made {
            Ok(p) => p[0],
            Err((_, e)) => {
                println!("[vulkan] outline shader: {e}");
                return None;
            }
        };
        Some(Painter { layout, pipeline, sampler, views: Vec::new() })
    }

    /// Paints `paint` over `image` (a swapchain image in TRANSFER_DST_OPTIMAL, which it is left in), where the picture is
    /// `picture` (x, y, width, height).
    pub(super) unsafe fn record(&mut self, dev: &Dev, cb: vk::CommandBuffer, image: vk::Image, extent: vk::Extent2D, picture: [i32; 4], paint: &OutlinePaint) {
        let d = &dev.device;
        let Some(push) = dev.push_ext.as_ref() else { return };
        let view = match self.views.iter().find(|v| v.0 == image) {
            Some(v) => v.1,
            None => {
                let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
                let info = vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(COLOR_FORMAT).subresource_range(range);
                let Ok(v) = d.create_image_view(&info, None) else { return };
                self.views.push((image, v));
                v
            }
        };
        let range = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
        let layout_barrier = |old: vk::ImageLayout, new: vk::ImageLayout, src: vk::AccessFlags, dst: vk::AccessFlags| {
            vk::ImageMemoryBarrier::default().image(image).old_layout(old).new_layout(new).src_access_mask(src).dst_access_mask(dst).subresource_range(range)
        };
        // The depths were written by work submitted before: their writes first.
        let depths = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::MEMORY_WRITE).dst_access_mask(vk::AccessFlags::SHADER_READ)];
        let to_color = [layout_barrier(
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
        )];
        d.cmd_pipeline_barrier(
            cb,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::DependencyFlags::empty(),
            &depths,
            &[],
            &to_color,
        );
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE)];
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent };
        d.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&attachments));
        d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
        d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: extent.width as f32, height: extent.height as f32, min_depth: 0.0, max_depth: 1.0 }]);
        d.cmd_set_scissor(cb, 0, &[area]);
        let images = [
            [vk::DescriptorImageInfo::default().image_view(paint.sel).image_layout(vk::ImageLayout::GENERAL)],
            [vk::DescriptorImageInfo::default().image_view(paint.world).image_layout(vk::ImageLayout::GENERAL)],
        ];
        let samplers = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
        let writes = [
            vk::WriteDescriptorSet::default().dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&images[0]),
            vk::WriteDescriptorSet::default().dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&images[1]),
            vk::WriteDescriptorSet::default().dst_binding(2).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&samplers),
        ];
        push.cmd_push_descriptor_set(cb, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &writes);
        crate::gpu::set_picture_width(picture[2].max(0) as u32);
        // gpu::outline_width() pixels of the picture, in texels of the view.
        let scale = (paint.view[2] / picture[2].max(1) as f32).max(paint.view[3] / picture[3].max(1) as f32);
        let reach = (crate::gpu::outline_width() * scale).ceil().max(1.0);
        let params = Params {
            picture: picture.map(|v| v as f32),
            view: paint.view,
            color: *super::exec::outline::COLOR.lock().unwrap(),
            far: paint.far,
            flip: paint.flip as u32 as f32,
            reach,
            pad: 0.0,
        };
        let bytes = std::slice::from_raw_parts(&params as *const Params as *const u8, std::mem::size_of::<Params>());
        d.cmd_push_constants(cb, self.layout, vk::ShaderStageFlags::FRAGMENT, 0, bytes);
        d.cmd_draw(cb, 3, 1, 0, 0);
        d.cmd_end_rendering(cb);
        let back = [layout_barrier(
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
        )];
        d.cmd_pipeline_barrier(
            cb,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &back,
        );
    }
}
