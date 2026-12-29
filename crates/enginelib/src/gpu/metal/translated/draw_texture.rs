// nvnCommandBufferDrawTexture: a textured rectangle drawn into color target 0, with the current blend state, channel
// mask and scissor; depth and stencil tests off, level 0 of the texture through its handle's sampler.

use super::*;

/// Shader parameters: destination rectangle (window pixels), source rectangle (texels), target size, texture size.
#[repr(C)]
struct Params {
    dst: [f32; 4],
    src: [f32; 4],
    target: [f32; 2],
    texture: [f32; 2],
}

const SRC: &str = "#include <metal_stdlib>\nusing namespace metal;\n\
struct P { float4 dst; float4 src; float2 target; float2 tex; };\n\
struct V { float4 pos [[position]]; float2 uv; };\n\
vertex V draw_texture_vs(uint i [[vertex_id]], constant P& p [[buffer(0)]]) {\n\
  float2 t = float2(i & 1, i >> 1);\n\
  float2 w = mix(p.dst.xy, p.dst.zw, t);\n\
  V o; o.pos = float4(w.x / p.target.x * 2.0 - 1.0, 1.0 - w.y / p.target.y * 2.0, 0.0, 1.0);\n\
  o.uv = mix(p.src.xy, p.src.zw, t) / p.tex; return o; }\n\
fragment float4 draw_texture_fs(V in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {\n\
  return t.sample(s, in.uv, level(0)); }\n";

impl Gfx {
    pub(crate) unsafe fn draw_texture(
        &self,
        st: &mut State,
        cb: &ProtocolObject<dyn MTLCommandBuffer>,
        handle: u64,
        dst: [f32; 4],
        src: [f32; 4],
    ) {
        let Some(rt) = st.colors.first().copied() else { return };
        let Some(base) = self.target_texture(&mut st.tc, rt.texture) else { return };
        // Drawn through the target's view format (an sRGB view encodes, as for draws).
        let target = self.rt_format_view(st, &base, &rt).unwrap_or_else(|| base.clone());
        let pf = target.pixelFormat();
        if pf_kind(pf) != 0 || !target.usage().contains(MTLTextureUsage::RenderTarget) {
            warn_once(format!("draw-texture-{}", pf.0), format!("DrawTexture into {pf:?} is not drawable here (skipped)"));
            return;
        }
        let tb = crate::gpu::metal::shader_cache::TexBinding {
            binding: 0,
            handle_index: 0,
            cbuf_slot: -1,
            element: 0,
            count: 1,
            ty: "Texture2D".to_string(),
            shadow: false,
            declared: MTLTextureType::Type2D.0 as usize,
        };
        // Drawn as a 2D texture: a layered handle would draw its first layer, not the one its view names.
        if let Some((addr, view)) = crate::nvn::api::lookup_pool_texture((handle & 0xFFFFF) as i32) {
            let layered = |t: i32| {
                use crate::nvn::layout::*;
                !matches!(t, NVN_TARGET_2D | NVN_TARGET_RECTANGLE)
            };
            let target = crate::nvn::api::texture_snapshot(addr).map(|(_, t)| t.target);
            if target.is_some_and(layered) && view.map_or(true, |v| v.num_layers != 1) {
                warn_once(
                    format!("draw-texture-target-{}", target.unwrap_or(-1)),
                    format!("DrawTexture of an NVN target {} texture draws its first layer", target.unwrap_or(-1)),
                );
            }
        }
        let (tex, sampler_id, _) = self.bound_texture_handle(&mut st.cx.bind_memo, &mut &mut st.tc, Some(handle), &tb);
        let Some(mut tex) = tex else { return };
        // The texture's own first level, whichever its view begins with.
        if let Some((addr, Some(mut v))) = crate::nvn::api::lookup_pool_texture((handle & 0xFFFFF) as i32) {
            if v.min_level > 0 {
                (v.min_level, v.num_levels) = (0, 1);
                let snap = crate::nvn::api::texture_snapshot(addr).map(|(_, t)| t);
                let stencil = snap.is_some_and(|s| crate::nvn::api::samples_stencil(&s, Some(&v)));
                let whole = self.texture(&mut st.tc, addr);
                if let (Some(whole), Some(s)) = (whole, snap) {
                    let first = super::binding::texture_for_binding(&mut st.tc.view_cache, &whole, Some(&v), MTLTextureType::Type2D, s.swizzle, s.format, stencil);
                    tex = first.unwrap_or(tex);
                }
            }
        }
        let sampler = {
            let shm = st.sh.clone();
            let mut g = shm.lock().unwrap();
            sampler_id.and_then(|id| self.sampler_state(&mut g, id, true, false, super::is_rectangle(&tex))).or_else(|| self.default_sampler(&mut g))
        };
        let blend = st.blend_states[0];
        let blending = st.color_state & 1 != 0;
        let mask = st.channel_mask & 0xF;
        let key = (pf.0 as usize, blend, blending, mask);
        if !st.draw_texture_pipes.contains_key(&key) {
            if st.draw_texture_lib.is_none() {
                st.draw_texture_lib = self.device.newLibraryWithSource_options_error(&NSString::from_str(SRC), None).ok();
            }
            let Some(lib) = st.draw_texture_lib.clone() else { return };
            let desc = MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("draw_texture_vs")).as_deref());
            desc.setFragmentFunction(lib.newFunctionWithName(&NSString::from_str("draw_texture_fs")).as_deref());
            let ca = desc.colorAttachments().objectAtIndexedSubscript(0);
            ca.setPixelFormat(pf);
            ca.setBlendingEnabled(blending);
            if blending {
                ca.setRgbBlendOperation(nvn_blend_op(((blend >> 28) & 0xF) as u32));
                ca.setAlphaBlendOperation(nvn_blend_op(((blend >> 32) & 0xF) as u32));
                ca.setSourceRGBBlendFactor(nvn_blend_factor(((blend >> 4) & 0x3F) as u32));
                ca.setDestinationRGBBlendFactor(nvn_blend_factor(((blend >> 10) & 0x3F) as u32));
                ca.setSourceAlphaBlendFactor(nvn_blend_factor(((blend >> 16) & 0x3F) as u32));
                ca.setDestinationAlphaBlendFactor(nvn_blend_factor(((blend >> 22) & 0x3F) as u32));
            }
            let mut wm = MTLColorWriteMask::empty();
            for (bit, m) in
                [(1, MTLColorWriteMask::Red), (2, MTLColorWriteMask::Green), (4, MTLColorWriteMask::Blue), (8, MTLColorWriteMask::Alpha)]
            {
                if mask & bit != 0 {
                    wm |= m;
                }
            }
            ca.setWriteMask(wm);
            let Ok(p) = self.device.newRenderPipelineStateWithDescriptor_error(&desc) else {
                warn_once("draw-texture-pipe".to_string(), format!("DrawTexture: no pipeline for {pf:?}"));
                return;
            };
            st.draw_texture_pipes.insert(key, p);
        }
        let pipe = st.draw_texture_pipes[&key].clone();
        let level = rt.level as usize;
        let (lw, lh) = ((target.width() >> level).max(1), (target.height() >> level).max(1));
        // Window pixels address the target's texels directly (both window origins store row 0 first); a scaled
        // target (gpu::scale) has k times as many.
        let k = tex_scale(&base) as f32;
        let params = Params {
            dst: dst.map(|v| v * k),
            src,
            target: [lw as f32, lh as f32],
            texture: [tex.width() as f32, tex.height() as f32],
        };
        let bytes = std::slice::from_raw_parts(&params as *const Params as *const u8, std::mem::size_of::<Params>());
        let Some((buf, off)) = st.cx.arena.alloc(&self.device, bytes) else { return };
        let scissor = st.scissor.map(|(x, y, w, h)| {
            let (x0, y0) = ((x as f32 * k).max(0.0) as usize, (y as f32 * k).max(0.0) as usize);
            let (x1, y1) = (((x + w) as f32 * k).max(0.0) as usize, ((y + h) as f32 * k).max(0.0) as usize);
            let (x0, y0) = (x0.min(lw), y0.min(lh));
            MTLScissorRect { x: x0, y: y0, width: x1.min(lw).saturating_sub(x0), height: y1.min(lh).saturating_sub(y0) }
        });
        if scissor.is_some_and(|s| s.width == 0 || s.height == 0) {
            return;
        }
        self.end_encoder(st);
        st.tc.mark_gpu_written(storage_id(&base));
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        let att = pass.colorAttachments().objectAtIndexedSubscript(0);
        att.setTexture(Some(&target));
        att.setLevel(level);
        if target.textureType() == MTLTextureType::Type3D {
            att.setDepthPlane(rt.layer as usize);
        } else {
            att.setSlice(rt.layer as usize);
        }
        att.setLoadAction(MTLLoadAction::Load);
        att.setStoreAction(MTLStoreAction::Store);
        st.issuer.push(super::issuer::Op::Begin { cb: cb.retain(), desc: pass, label: "draw texture".to_string() });
        st.issuer.push(super::issuer::Op::Pipeline(pipe));
        if let Some(s) = scissor {
            st.issuer.push(super::issuer::Op::Scissor(s));
        }
        st.issuer.push(super::issuer::Op::VBuf(buf.clone(), off, 0));
        st.issuer.push(super::issuer::Op::FTex(tex, 0));
        st.issuer.push(super::issuer::Op::FSamp(sampler, 0));
        st.issuer.push(super::issuer::Op::Draw {
            prim: MTLPrimitiveType::TriangleStrip,
            start: 0,
            count: 4,
            instances: 1,
            base_instance: 0,
        });
        st.issuer.push(super::issuer::Op::End);
        self.note_encoder(st, "draw texture");
    }
}
