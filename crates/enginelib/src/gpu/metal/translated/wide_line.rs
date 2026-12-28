// Wide lines: Metal rasterizes lines one pixel wide, so line primitives of nvnCommandBufferSetLineWidth > 1 draw through
// a mesh pipeline instead. Its mesh function (tiny_kernels::wide_line_mesh) runs the vertex stage for both ends of each
// segment and emits the segment's rectangle; the fragment stage is the draw's own. The issuer turns the draw's vertex
// bindings into mesh bindings and its line draws into mesh draws (Op::MeshPipeline).

use super::*;
use crate::gpu::metal::issuer::MeshLines;
use objc2_metal::{MTLGPUFamily, MTLMeshRenderPipelineDescriptor, MTLPipelineOption};

type MeshPipe = Retained<ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>>;
type MeshLib = Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>;

struct Shared<T>(T);
// SAFETY: Metal pipeline and library objects are immutable and thread-safe once made.
unsafe impl<T> Send for Shared<T> {}

/// The attribute table of tk_VParams (stream, format, offset, stride per location) for a mesh function, which reads streams
/// 0 and 1 (buffers VB_BASE and VB_BASE - 1). None: the draw has more, or steps one by instance.
pub(crate) fn mesh_attributes(attr_descs: &[(u32, MTLVertexFormat, usize, usize, i32)], streams_eff: &[u64]) -> Option<[u32; 64]> {
    let mut attrs = [0u32; 64];
    for (loc, fmt, buf, off, _) in attr_descs {
        if *loc >= 16 {
            return None;
        }
        let o = 4 * *loc as usize;
        if *buf == DEFAULT_ATTR_BUFFER {
            continue; // format 0: the default attribute (0, 0, 0, 1)
        }
        if *buf > VB_BASE || VB_BASE - *buf > 1 {
            return None;
        }
        let stream = VB_BASE - *buf;
        let bits = streams_eff.get(stream).copied().unwrap_or(0);
        if bits >> 32 != 0 {
            return None;
        }
        attrs[o] = stream as u32;
        attrs[o + 1] = fmt.0 as u32;
        attrs[o + 2] = *off as u32;
        attrs[o + 3] = (bits & 0xFFFF_FFFF) as u32;
    }
    Some(attrs)
}

impl Gfx {
    /// The mesh pipeline and parameters that draw this packet's lines `p.line_width` pixels wide, or None when the draw
    /// stays one pixel wide (no mesh shaders on this GPU, or the vertex stage cannot run as a mesh function).
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn wide_line_plan(
        &self,
        p: &DrawPacket,
        vs: &CachedStage,
        fs: Option<&CachedStage>,
        attr_descs: &[(u32, MTLVertexFormat, usize, usize, i32)],
        streams_used: &[bool; MAX_STREAMS],
        streams_eff: &[u64],
        depth_gl: bool,
        point_size: f32,
        blends: &[u64; 8],
    ) -> Option<(MeshPipe, Box<MeshLines>)> {
        static LIBS: Mutex<Option<HashMap<String, Option<Shared<MeshLib>>>>> = Mutex::new(None);
        static PIPES: Mutex<Option<HashMap<Vec<u64>, Option<Shared<MeshPipe>>>>> = Mutex::new(None);
        let lib = self.shader_lib.as_ref()?;
        if !self.device.supportsFamily(MTLGPUFamily::Metal3) {
            warn_once("wide-lines-gpu".into(), "wide lines need mesh shaders (Metal 3): lines stay one pixel wide".into());
            return None;
        }
        let attrs = mesh_attributes(attr_descs, streams_eff)?;
        if !vs.images.is_empty() || !vs.sbuffers.is_empty() || vs.textures.len() > EXTRA_SAMPLER_BASE {
            return None;
        }
        let key = {
            let mut k = pipeline_key(
                point_size,
                vs,
                fs,
                depth_gl,
                p.color_state,
                p.channel_mask,
                p.depth_pf,
                &p.color_pfs,
                blends,
                attr_descs,
                streams_used,
                streams_eff,
                p.nvn_targets.2,
                p.alpha_ref,
                [0, 0],
            );
            k.push(0x574C); // "WL"
            k.to_vec()
        };
        let cached = PIPES.lock().unwrap().get_or_insert_with(Default::default).get(&key).map(|x| x.as_ref().map(|s| s.0.clone()));
        let pipe = match cached {
            Some(x) => x,
            None => {
                let built = self.build_wide_line_pipeline(
                    lib, &LIBS, p, vs, fs, attr_descs, streams_used, streams_eff, depth_gl, point_size, blends,
                );
                PIPES.lock().unwrap().get_or_insert_with(Default::default).insert(key, built.clone().map(Shared));
                built
            }
        }?;
        let k = p.target_scale.max(1) as f32;
        let (vw, vh) = match p.viewport {
            Some((_, _, w, h)) => (w as f32 * k, h as f32 * k),
            None => (p.target_size.0 as f32, p.target_size.1 as f32),
        };
        Some((
            pipe,
            Box::new(MeshLines {
                attrs,
                viewport: [vw, vh],
                half_width: p.line_width * k * 0.5,
            }),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn build_wide_line_pipeline(
        &self,
        lib: &ShaderLibs,
        libs: &Mutex<Option<HashMap<String, Option<Shared<MeshLib>>>>>,
        p: &DrawPacket,
        vs: &CachedStage,
        fs: Option<&CachedStage>,
        attr_descs: &[(u32, MTLVertexFormat, usize, usize, i32)],
        streams_used: &[bool; MAX_STREAMS],
        streams_eff: &[u64],
        depth_gl: bool,
        point_size: f32,
        blends: &[u64; 8],
    ) -> Option<MeshPipe> {
        // The draw's ordinary pipeline descriptor gives the fragment function and the attachments.
        let desc = pipeline_descriptor(
            &self.device,
            lib,
            vs,
            fs,
            attr_descs,
            streams_used,
            streams_eff,
            &p.color_pfs,
            p.depth_pf,
            depth_gl,
            y_negate(),
            point_size,
            p.alpha_ref,
            blends,
            p.color_state,
            p.channel_mask,
            p.nvn_targets.2,
            false,
            false,
            [0, 0],
        )?;
        let mesh_lib = {
            let mut g = libs.lock().unwrap();
            let m = g.get_or_insert_with(Default::default);
            match m.get(&vs.entry) {
                Some(l) => l.as_ref().map(|s| s.0.clone()),
                None => {
                    let l = crate::gpu::metal::shader_cache::wide_line_library(p.vs_code.data, p.vs_code.control, &vs.entry);
                    if l.is_none() {
                        warn_once(
                            format!("wide-lines-{}", vs.entry),
                            format!("wide lines: vertex stage {} cannot run as a mesh function: its lines stay one pixel wide", vs.entry),
                        );
                    }
                    m.insert(vs.entry.clone(), l.clone().map(Shared));
                    l
                }
            }
        }?;
        self.mesh_pipeline(&desc, &mesh_lib, &format!("wlm_{}", vs.entry), attr_descs, depth_gl, point_size)
    }

    /// The pipeline of the mesh function `name` with the fragment function and attachments of `desc`.
    pub(crate) unsafe fn mesh_pipeline(
        &self,
        desc: &objc2_metal::MTLRenderPipelineDescriptor,
        lib: &ProtocolObject<dyn objc2_metal::MTLLibrary>,
        name: &str,
        attr_descs: &[(u32, MTLVertexFormat, usize, usize, i32)],
        depth_gl: bool,
        point_size: f32,
    ) -> Option<MeshPipe> {
        // The vertex function's constants, as pipeline_descriptor sets them.
        let cv = MTLFunctionConstantValues::new();
        let set = |id: usize, ty: MTLDataType, v: *const libc::c_void| {
            cv.setConstantValue_type_atIndex(std::ptr::NonNull::new(v as *mut libc::c_void).unwrap(), ty, id)
        };
        for (loc, _, _, _, kind) in attr_descs {
            set(*loc as usize, MTLDataType::Int, kind as *const i32 as _);
        }
        let yn = y_negate();
        set(40, MTLDataType::Bool, &depth_gl as *const bool as _);
        set(41, MTLDataType::Bool, &yn as *const bool as _);
        set(42, MTLDataType::Float, &point_size as *const f32 as _);
        let mesh_fn = match crate::gpu::metal::pipeline_archive::function(lib, name, &cv) {
            Ok(f) => f,
            Err(e) => {
                println!("[!] Gfx: mesh function {name}: {}", e.localizedDescription());
                return None;
            }
        };
        let md = MTLMeshRenderPipelineDescriptor::new();
        md.setMeshFunction(Some(&mesh_fn));
        md.setFragmentFunction(desc.fragmentFunction().as_deref());
        md.setRasterSampleCount(desc.rasterSampleCount());
        for i in 0..8 {
            let (s, d) = (desc.colorAttachments().objectAtIndexedSubscript(i), md.colorAttachments().objectAtIndexedSubscript(i));
            if s.pixelFormat() == MTLPixelFormat::Invalid {
                continue;
            }
            d.setPixelFormat(s.pixelFormat());
            d.setBlendingEnabled(s.isBlendingEnabled());
            d.setRgbBlendOperation(s.rgbBlendOperation());
            d.setAlphaBlendOperation(s.alphaBlendOperation());
            d.setSourceRGBBlendFactor(s.sourceRGBBlendFactor());
            d.setDestinationRGBBlendFactor(s.destinationRGBBlendFactor());
            d.setSourceAlphaBlendFactor(s.sourceAlphaBlendFactor());
            d.setDestinationAlphaBlendFactor(s.destinationAlphaBlendFactor());
            d.setWriteMask(s.writeMask());
        }
        md.setDepthAttachmentPixelFormat(desc.depthAttachmentPixelFormat());
        md.setStencilAttachmentPixelFormat(desc.stencilAttachmentPixelFormat());
        match self.device.newRenderPipelineStateWithMeshDescriptor_options_reflection_error(&md, MTLPipelineOption::None, None) {
            Ok(pipe) => Some(pipe),
            Err(e) => {
                println!("[!] Gfx: mesh pipeline {name}: {}", e.localizedDescription());
                None
            }
        }
    }
}
