// Executes NVN's GPU copy and clear commands (nvnCommandBufferCopy*, Clear*) with Metal blits.
//
// Metal textures are the source of truth once created (guest storage only seeds them, see `texture` in gpu/metal), so
// copies run on the Metal side. Blit encoders keep them ordered with the render passes around them in the command
// buffer, which a CPU-side replaceRegion would not. Buffers are the guest's own memory, wrapped zero-copy from the
// memory pools (metal::translated `guest_buffer`).
//
// Not handled (logged once): buffer <-> texture copies of depth / stencil textures, drawn texture copies between
// integer, depth, multisample or 3D textures, Downsample between formats.

use super::*;

use objc2::Message as _;
use objc2_foundation::NSRange;
use objc2_metal::MTLBlitCommandEncoder;

use crate::nvn::cmd::{Region, TexRef};

pub(super) fn warn_once(key: &'static str, msg: String) {
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut s = SEEN.lock().unwrap();
    if !s.contains(&key) {
        s.push(key);
        println!("[!] Gfx: {}", msg);
    }
}

/// Where in a Metal texture a copy lands, and how big one blit is.
struct Subresource {
    level: usize,
    /// Metal array slice for layer `i` of the region is `slice0 + i` (array / cube targets only).
    slice0: usize,
    origin: MTLOrigin,
    /// Size of one blit (depth 1 except for 3D textures).
    size: MTLSize,
    /// Number of array layers the region covers (1 for non-array targets).
    layers: usize,
    /// Bytes per row / per image in the linear buffer side.
    bytes_per_row: usize,
    bytes_per_image: usize,
}

unsafe fn geometry(
    t: &NvnTexture,
    tex: &Tex,
    r: &TexRef,
    region: &Region,
    row_stride: isize,
    image_stride: isize,
) -> Option<Subresource> {
    let info = crate::nvn::layout::format_info(t.format)?;
    let level = (r.level as usize).min(tex.mipmapLevelCount().saturating_sub(1));
    let (lw, lh) = (
        ((t.width as usize) >> level).max(1),
        ((t.height as usize) >> level).max(1),
    );
    // A zero-sized region means "the whole level" for callers that only fill in offsets.
    let w = if region.w > 0 { region.w as usize } else { lw };
    let h = if region.h > 0 { region.h as usize } else { lh };
    let d = region.d.max(1) as usize;
    let tt = tex.textureType();
    let arrayed = matches!(
        tt,
        MTLTextureType::Type1DArray
            | MTLTextureType::Type2DArray
            | MTLTextureType::TypeCube
            | MTLTextureType::TypeCubeArray
    );
    let is_3d = tt == MTLTextureType::Type3D;
    let (wb, hb) = (
        (w + info.block_w as usize - 1) / info.block_w as usize,
        (h + info.block_h as usize - 1) / info.block_h as usize,
    );
    let tight_row = wb * info.bytes as usize;
    let bytes_per_row = if row_stride > 0 {
        row_stride as usize
    } else {
        tight_row
    };
    let bytes_per_image = if image_stride > 0 {
        image_stride as usize
    } else {
        bytes_per_row * hb
    };
    Some(Subresource {
        level,
        slice0: if arrayed {
            r.layer as usize + region.z.max(0) as usize
        } else {
            0
        },
        origin: MTLOrigin {
            x: region.x.max(0) as usize,
            y: region.y.max(0) as usize,
            z: if is_3d { region.z.max(0) as usize } else { 0 },
        },
        size: MTLSize {
            width: w,
            height: h,
            depth: if is_3d { d } else { 1 },
        },
        layers: if arrayed { d } else { 1 },
        bytes_per_row,
        bytes_per_image,
    })
}

pub(super) fn is_depth_stencil(pf: MTLPixelFormat) -> bool {
    matches!(
        pf,
        MTLPixelFormat::Depth16Unorm
            | MTLPixelFormat::Depth32Float
            | MTLPixelFormat::Depth32Float_Stencil8
            | MTLPixelFormat::Stencil8
    )
}

/// The array slices a region of a texture covers (slice 0 for a texture without).
fn array_layers(tex: &Tex, layer: u16, region: &Region) -> std::ops::Range<usize> {
    let arrayed = matches!(
        tex.textureType(),
        MTLTextureType::Type1DArray | MTLTextureType::Type2DArray | MTLTextureType::TypeCube | MTLTextureType::TypeCubeArray
    );
    if !arrayed {
        return 0..1;
    }
    let first = layer as usize + region.z.max(0) as usize;
    first..first + region.d.max(1) as usize
}

impl Gfx {
    pub(super) unsafe fn exec_copy(
        &self,
        st: &mut State,
        cb: &ProtocolObject<dyn MTLCommandBuffer>,
        cmd: &Cmd,
    ) {
        let shm = st.sh.clone();
        self.end_encoder(st);
        match cmd {
            Cmd::CopyBufferToBuffer { src, dst, size } => {
                if *size == 0 {
                    return;
                }
                super::note_gpu_guest_write(super::GuestWrite::Copy, *dst, *size as usize);
                // The caches' lock is never held while this thread waits on the issuer (its worker may need it).
                let pair = {
                    let mut g = shm.lock().unwrap();
                    (
                        self.guest_buffer_ro(&mut g, &mut st.cx, *src, *size),
                        self.guest_buffer(&mut g, &mut st.cx, *dst, *size),
                    )
                };
                let (Some((sb, so)), Some((db, d_off))) = pair else {
                    warn_once("b2b", format!("CopyBufferToBuffer 0x{:x} -> 0x{:x} ({} bytes): an address is outside every memory pool", src, dst, size));
                    return;
                };
                // Debug: --log-texcopy reports buffer copies whose destination overlaps a texture's storage.
                if crate::settings::get().log.log_texcopy {
                    let (d0, d1) = (*dst as usize, *dst as usize + *size as usize);
                    let hits: Vec<String> = crate::nvn::api::textures_near_storage(
                        d1.saturating_sub(1),
                        *size as usize + (64 << 20),
                    )
                    .into_iter()
                    .filter(|(_, _, t)| {
                        let len = crate::nvn::layout::compute_layout(&super::texture_params(t))
                            .total as usize;
                        (t.storage as usize) < d1 && t.storage as usize + len > d0
                    })
                    .map(|(a, _, t)| format!("{:#x}:{}x{} fmt {}", a, t.width, t.height, t.format))
                    .collect();
                    if !hits.is_empty() {
                        println!("[texcopy] f{} copy {:#x} -> {:#x} ({:#x} bytes) overlaps {} textures: {}", super::presented_frames() + 1, src, dst, size, hits.len(), hits.iter().take(4).cloned().collect::<Vec<_>>().join(" "));
                    }
                }
                // Queued in order (metal/issuer.rs, Op::Blit): no wait for the encode pipeline to drain.
                let size = *size as usize;
                st.issuer.push(super::issuer::Op::Blit {
                    cb: cb.retain(),
                    label: "copy buffer",
                    f: Box::new(move |blit| {
                        blit.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                            &sb, so, &db, d_off, size,
                        );
                    }),
                });
                self.note_encoder(st, "copy (blit)");
                super::mark_gpu_dirty(st, *dst, *dst + size as u64);
                crate::guest::dirty_track::release_for_gpu(*dst as usize, size);
            }
            Cmd::ClearBuffer { dst, size, value } => {
                if *size == 0 {
                    return;
                }
                super::mark_gpu_dirty(st, *dst, *dst + *size as u64);
                crate::guest::dirty_track::release_for_gpu(*dst as usize, *size as usize);
                let b = value.to_le_bytes();
                if b.iter().all(|&x| x == b[0]) {
                    super::note_gpu_guest_write(super::GuestWrite::Copy, *dst, *size as usize);
                    let r = {
                        let mut g = shm.lock().unwrap();
                        self.guest_buffer(&mut g, &mut st.cx, *dst, *size)
                    };
                    let Some((db, off)) = r else {
                        warn_once(
                            "clearbuf",
                            format!(
                                "ClearBuffer 0x{:x} ({} bytes) is outside every memory pool",
                                dst, size
                            ),
                        );
                        return;
                    };
                    let (size, v) = (*size, b[0]);
                    st.issuer.push(super::issuer::Op::Blit {
                        cb: cb.retain(),
                        label: "fill buffer",
                        f: Box::new(move |blit| {
                            blit.fillBuffer_range_value(&db, NSRange::new(off, size), v);
                        }),
                    });
                    self.note_encoder(st, "copy (blit)");
                } else {
                    // A repeating 32-bit pattern: copies of one block of it, blitted in stream order like the fill above.
                    super::note_gpu_guest_write(super::GuestWrite::Copy, *dst, *size);
                    let size = *size & !3;
                    let r = {
                        let mut g = shm.lock().unwrap();
                        self.guest_buffer(&mut g, &mut st.cx, *dst, size)
                    };
                    let Some((db, off)) = r else {
                        warn_once(
                            "clearbuf",
                            format!("ClearBuffer 0x{:x} ({} bytes) is outside every memory pool", dst, size),
                        );
                        return;
                    };
                    let block = size.min(0x10000);
                    if block == 0 {
                        return;
                    }
                    let pattern = value.to_le_bytes();
                    let Some((pb, poff)) = st.cx.arena.alloc_with(&self.device, block, |d| {
                        for c in d.chunks_exact_mut(4) {
                            c.copy_from_slice(&pattern);
                        }
                    }) else {
                        return;
                    };
                    st.issuer.push(super::issuer::Op::Blit {
                        cb: cb.retain(),
                        label: "fill buffer (pattern)",
                        f: Box::new(move |blit| {
                            let mut at = 0;
                            while at < size {
                                let n = block.min(size - at);
                                blit.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(&pb, poff, &db, off + at, n);
                                at += n;
                            }
                        }),
                    });
                    self.note_encoder(st, "copy (blit)");
                }
            }
            Cmd::CopyBufferToTexture {
                src,
                dst,
                region,
                row_stride,
                image_stride,
            } => {
                let dst = &resolved(dst);
                let Some(tex) = self.texture(&mut st.tc, dst.texture) else {
                    return;
                };
                st.tc.mark_gpu_written(super::storage_id(&tex)); // contents now differ from guest memory
                let Some((_, t)) = tex_info(dst.texture) else {
                    return;
                };
                let t = &t;
                if is_depth_stencil(tex.pixelFormat()) {
                    warn_once(
                        "b2t-depth",
                        "CopyBufferToTexture into a depth/stencil texture is not supported"
                            .to_string(),
                    );
                    return;
                }
                let Some(g) = geometry(t, &tex, dst, region, *row_stride, *image_stride) else {
                    return;
                };
                let total = g.bytes_per_image * g.size.depth.max(g.layers);
                journal(|| {
                    format!(
                        "  copy buffer {:#x}+{:#x} -> {:x}@{:#x} l{}s{}+{} {}x{}",
                        src, total, tex_id(&tex), t.storage, g.level, g.slice0, g.layers, g.size.width, g.size.height
                    )
                });
                let r = {
                    let mut g = shm.lock().unwrap();
                    self.guest_buffer_ro(&mut g, &mut st.cx, *src, total)
                };
                let Some((sb, so)) = r else {
                    warn_once("b2t-src", format!("CopyBufferToTexture source 0x{:x} ({} bytes) is outside every memory pool", src, total));
                    return;
                };
                st.issuer.push(super::issuer::Op::Blit { cb: cb.retain(), label: "copy buffer->texture", f: Box::new(move |blit| {
                    if super::pass_graph::on() {
                        super::pass_graph::blit("buffer->texture", None, Some(&tex));
                    }
                    for i in 0..g.layers {
                        blit.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                            &sb, so + i * g.bytes_per_image, g.bytes_per_row, g.bytes_per_image, g.size, &tex, g.slice0 + i, g.level, g.origin,
                        );
                    }
                }) });
                self.note_encoder(st, "copy (blit)");
                st.stats.copies += 1;
            }
            Cmd::CopyTextureToBuffer {
                src,
                region,
                dst,
                row_stride,
                image_stride,
            } => {
                let src = &resolved(src);
                let Some(mut tex) = self.texture(&mut st.tc, src.texture) else {
                    return;
                };
                let Some((_, t)) = tex_info(src.texture) else {
                    return;
                };
                let t = &t;
                // Guest memory takes the game's size (gpu::scale).
                if super::tex_scale(&tex) > 1 {
                    super::demote_scaled(&mut st.tc, &tex, t.storage as usize, "copied to a buffer");
                    let Some(d) = self.texture(&mut st.tc, src.texture) else {
                        return;
                    };
                    tex = d;
                    if !st.tc.downscale_pending.is_empty() {
                        self.run_downscales(st);
                    }
                }
                if is_depth_stencil(tex.pixelFormat()) {
                    warn_once(
                        "t2b-depth",
                        "CopyTextureToBuffer from a depth/stencil texture is not supported"
                            .to_string(),
                    );
                    return;
                }
                let Some(g) = geometry(t, &tex, src, region, *row_stride, *image_stride) else {
                    return;
                };
                let total = g.bytes_per_image * g.size.depth.max(g.layers);
                super::note_gpu_guest_write(super::GuestWrite::Copy, *dst, total);
                let r = {
                    let mut g = shm.lock().unwrap();
                    self.guest_buffer(&mut g, &mut st.cx, *dst, total)
                };
                let Some((db, d_off)) = r else {
                    warn_once("t2b-dst", format!("CopyTextureToBuffer destination 0x{:x} ({} bytes) is outside every memory pool", dst, total));
                    return;
                };
                st.issuer.push(super::issuer::Op::Blit { cb: cb.retain(), label: "copy texture->buffer", f: Box::new(move |blit| {
                    if super::pass_graph::on() {
                        super::pass_graph::blit("texture->buffer", Some(&tex), None);
                    }
                    for i in 0..g.layers {
                        blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                            &tex, g.slice0 + i, g.level, g.origin, g.size, &db, d_off + i * g.bytes_per_image, g.bytes_per_row, g.bytes_per_image,
                        );
                    }
                }) });
                self.note_encoder(st, "copy (blit)");
                st.stats.copies += 1;
            }
            Cmd::CopyTextureToTexture(p) => {
                let (src, src_region, dst, dst_region) =
                    (&resolved(&p.src), &p.src_region, &resolved(&p.dst), &p.dst_region);
                let (Some(mut stex), Some(mut dtex)) = (
                    self.texture(&mut st.tc, src.texture),
                    self.texture(&mut st.tc, dst.texture),
                ) else {
                    return;
                };
                let (Some((_, st_)), Some((_, dt_))) =
                    (tex_info(src.texture), tex_info(dst.texture))
                else {
                    return;
                };
                let (st_, dt_) = (&st_, &dt_);
                // Scaled textures (gpu::scale): across scales the copy needs the game's size on both sides; within one
                // scale regions are in game texels, times the scale.
                if super::tex_scale(&stex) != super::tex_scale(&dtex) {
                    super::demote_scaled(&mut st.tc, &stex, st_.storage as usize, "copy source, other scale");
                    super::demote_scaled(&mut st.tc, &dtex, dt_.storage as usize, "copy target, other scale");
                    let (Some(s), Some(d)) = (
                        self.texture(&mut st.tc, src.texture),
                        self.texture(&mut st.tc, dst.texture),
                    ) else {
                        return;
                    };
                    (stex, dtex) = (s, d);
                    if !st.tc.downscale_pending.is_empty() {
                        self.run_downscales(st);
                    }
                }
                st.tc.mark_gpu_written(super::storage_id(&dtex)); // contents now differ from guest memory
                let (Some(mut sg), Some(mut dg)) = (
                    geometry(st_, &stex, src, src_region, 0, 0),
                    geometry(dt_, &dtex, dst, dst_region, 0, 0),
                ) else {
                    return;
                };
                // In the frame history's journal: which texture, level and layers a copy wrote (texture -> texture copies
                // fill arrays and cube arrays layer by layer).
                journal(|| {
                    format!(
                        "  copy {:x}@{:#x} l{}s{}+{} {}x{} -> {:x}@{:#x} l{}s{}+{} {}x{}",
                        tex_id(&stex), st_.storage, sg.level, sg.slice0, sg.layers, sg.size.width, sg.size.height,
                        tex_id(&dtex), dt_.storage, dg.level, dg.slice0, dg.layers, dg.size.width, dg.size.height
                    )
                });
                let ks = super::tex_scale(&stex);
                if ks > 1 {
                    for g in [&mut sg, &mut dg] {
                        g.origin.x *= ks as usize;
                        g.origin.y *= ks as usize;
                        g.size.width *= ks as usize;
                        g.size.height *= ks as usize;
                    }
                }
                // The copy engine converts formats, scales (nearest, or averaged with LINEAR_FILTER) and mirrors: a blit
                // only copies texels as they are.
                let scaled = sg.size.width != dg.size.width || sg.size.height != dg.size.height;
                // Formats that differ only in sRGB-ness hold one encoding: an unscaled copy moves the bits, which the
                // source seen as the destination's format does (a view Metal makes without PixelFormatView usage).
                if !scaled && p.flags & 0x1c == 0 && super::srgb_pair(stex.pixelFormat(), dtex.pixelFormat()) {
                    if let Some(view) = stex.newTextureViewWithPixelFormat(dtex.pixelFormat()) {
                        stex = view;
                    }
                }
                if stex.pixelFormat() != dtex.pixelFormat() || scaled || p.flags & 0x1c != 0 {
                    self.copy_by_draw(st, cb, &stex, &sg, &dtex, &dg, p.flags);
                    return;
                }
                st.issuer.push(super::issuer::Op::Blit { cb: cb.retain(), label: "copy texture->texture", f: Box::new(move |blit| {
                    if super::pass_graph::on() {
                        super::pass_graph::blit("texture->texture", Some(&stex), Some(&dtex));
                    }
                    for i in 0..sg.layers.min(dg.layers) {
                        blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                            &stex, sg.slice0 + i, sg.level, sg.origin, sg.size, &dtex, dg.slice0 + i, dg.level, dg.origin,
                        );
                    }
                }) });
                self.note_encoder(st, "copy (blit)");
                st.stats.copies += 1;
            }
            Cmd::ClearTexture(p) => {
                let (dst, region, color, mask) = (&resolved(&p.dst), &p.region, &p.color, p.mask);
                let Some(tex) = self.texture(&mut st.tc, dst.texture) else {
                    return;
                };
                st.tc.mark_gpu_written(super::storage_id(&tex)); // contents now differ from guest memory
                let Some((_, t)) = tex_info(dst.texture) else {
                    return;
                };
                let t = &t;
                let pf = tex.pixelFormat();
                let level = (dst.level as usize).min(tex.mipmapLevelCount().saturating_sub(1));
                // In game texels; a scaled texture (gpu::scale) has k times as many.
                let k = super::tex_scale(&tex) as usize;
                let (lw, lh) = (
                    ((t.width as usize * k) >> level).max(1),
                    ((t.height as usize * k) >> level).max(1),
                );
                let scaled_region;
                let region = if k > 1 {
                    let mut r = *region;
                    r.x *= k as i32;
                    r.y *= k as i32;
                    r.w *= k as i32;
                    r.h *= k as i32;
                    scaled_region = r;
                    &scaled_region
                } else {
                    region
                };
                let full = (region.w <= 0 || region.w as usize >= lw)
                    && (region.h <= 0 || region.h as usize >= lh)
                    && region.x <= 0
                    && region.y <= 0;
                let layers = array_layers(&tex, dst.layer, region);
                if is_depth_stencil(pf) {
                    let end = |at: i32, size: i32, all: usize| if size <= 0 { all } else { (at as i64 + size as i64).clamp(0, all as i64) as usize };
                    let rect = (region.x.max(0) as usize, region.y.max(0) as usize, end(region.x, region.w, lw), end(region.y, region.h, lh));
                    for slice in layers {
                        self.clear_depth_region(st, cb, &tex, level, slice, rect, Some(f32::from_bits(color[0])), Some((color[1], 0xff)));
                    }
                    return;
                }
                if let Some(info) = crate::nvn::layout::format_info(t.format).filter(|i| i.block_w > 1) {
                    self.clear_blocks(st, cb, &tex, &info, layers, region, color, level, (lw, lh));
                    return;
                }
                // (A render pass takes its clear color as floats: raw integers are drawn.)
                let plain = !matches!(tex.textureType(), MTLTextureType::Type3D) && super::translated::pf_kind(pf) == 0 && layers.len() == 1;
                if !full || !plain || (mask & 0xF) != 0xF && mask != 0 {
                    self.clear_region(st, cb, &tex, dst, region, color, mask, level, (lw, lh));
                    return;
                }
                let pass = MTLRenderPassDescriptor::renderPassDescriptor();
                let att = pass.colorAttachments().objectAtIndexedSubscript(0);
                att.setTexture(Some(&tex));
                att.setLevel(level);
                att.setSlice(dst.layer as usize);
                att.setLoadAction(MTLLoadAction::Clear);
                att.setStoreAction(MTLStoreAction::Store);
                let f = |i: usize| f32::from_bits(color[i]) as f64;
                att.setClearColor(MTLClearColor {
                    red: f(0),
                    green: f(1),
                    blue: f(2),
                    alpha: f(3),
                });
                if super::tracing_frame() {
                    println!("[ftrace] CLEAR TEXTURE nvn {:#x} {}x{} {:?} level {} layer {} rgba=[{}, {}, {}, {}] mask {:#x}",
                        dst.texture, tex.width(), tex.height(), pf, level, dst.layer, f(0), f(1), f(2), f(3), mask);
                }
                st.issuer.push(super::issuer::Op::Begin {
                    cb: cb.retain(),
                    desc: pass,
                    label: "clear texture".to_string(),
                });
                st.issuer.push(super::issuer::Op::End);
                self.note_encoder(st, "clear texture");
            }
            Cmd::Downsample(p) => {
                // nvnCommandBufferDownsample: resolve a multisample texture into a single-sample one (MSAA resolve).
                let (src, dst) = (&resolved(&p.src), &resolved(&p.dst));
                let (Some(stex), Some(dtex)) = (
                    self.texture(&mut st.tc, src.texture),
                    self.texture(&mut st.tc, dst.texture),
                ) else {
                    return;
                };
                if stex.sampleCount() <= 1 {
                    return; // single-sample source: nothing to resolve
                }
                if stex.pixelFormat() != dtex.pixelFormat() {
                    warn_once(
                        "downsample-format",
                        format!(
                            "Downsample between formats {:?} and {:?} (skipped)",
                            stex.pixelFormat(),
                            dtex.pixelFormat()
                        ),
                    );
                    return;
                }
                st.tc.mark_gpu_written(super::storage_id(&dtex));
                let pass = MTLRenderPassDescriptor::renderPassDescriptor();
                let att = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
                att.setTexture(Some(&stex));
                att.setLoadAction(MTLLoadAction::Load);
                att.setStoreAction(MTLStoreAction::MultisampleResolve);
                att.setResolveTexture(Some(&dtex));
                st.issuer.push(super::issuer::Op::Begin {
                    cb: cb.retain(),
                    desc: pass,
                    label: "downsample resolve".to_string(),
                });
                st.issuer.push(super::issuer::Op::End);
                self.note_encoder(st, "downsample resolve");
            }
            _ => {}
        }
    }
}

/// A recorded texture reference with the object it names now (nvn::api::resolve_texture_ref).
fn resolved(r: &crate::nvn::cmd::TexRef) -> crate::nvn::cmd::TexRef {
    crate::nvn::cmd::TexRef { texture: crate::nvn::api::resolve_texture_ref(r.texture, r.gen), ..*r }
}

impl super::Gfx {
    /// A texture copy the blit engine cannot do (other format, other size, mirrored), drawn: per layer, a triangle over the
    /// destination region samples the source region (nearest, or linear with NVN_COPY_FLAGS_LINEAR_FILTER_BIT), and the
    /// render target's format does the conversion. Float, unorm and snorm formats (compressed sources sample as such), integers of one signedness (nearest) and
    /// single-aspect depth; others are skipped with a warning.
    #[allow(clippy::too_many_arguments)]
    fn copy_by_draw(
        &self,
        st: &mut super::State,
        cb: &ProtocolObject<dyn objc2_metal::MTLCommandBuffer>,
        stex: &Tex,
        sg: &Subresource,
        dtex: &Tex,
        dg: &Subresource,
        flags: i32,
    ) {
        use objc2_metal::{MTLDevice, MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerAddressMode};
        let (spf, dpf) = (stex.pixelFormat(), dtex.pixelFormat());
        // Float, unorm and snorm formats copy to each other; integers to the same signedness; depth to depth.
        let plain = |t: &Tex| t.sampleCount() <= 1 && t.textureType() != MTLTextureType::Type3D;
        let depth_only = |pf: MTLPixelFormat| matches!(pf, MTLPixelFormat::Depth16Unorm | MTLPixelFormat::Depth32Float);
        let kind = |pf: MTLPixelFormat| if depth_only(pf) { 3 } else { super::translated::pf_kind(pf) as usize };
        let (sk, dk) = (kind(spf), kind(dpf));
        let drawable = !is_depth_stencil(spf) && !is_depth_stencil(dpf) || depth_only(spf) && depth_only(dpf);
        if !drawable || !plain(stex) || !plain(dtex) || sk != dk || !dtex.usage().contains(MTLTextureUsage::RenderTarget) {
            warn_once(
                "t2t-draw",
                format!("CopyTextureToTexture {:?} -> {:?} (other format, size or mirrored) is not drawable here (skipped)", spf, dpf),
            );
            return;
        }
        let key = dpf.0 as usize * 4 + dk;
        if !st.copy_pipes.contains_key(&key) {
            let (ty, out, body) = match dk {
                0 => ("texture2d<float>", "float4", "t.sample(s, uv, level(0))"),
                1 => ("texture2d<uint>", "uint4", "t.read(uint2(clamp(uv * float2(t.get_width(), t.get_height()), 0.0, float2(t.get_width(), t.get_height()) - 1.0)))"),
                2 => ("texture2d<int>", "int4", "t.read(uint2(clamp(uv * float2(t.get_width(), t.get_height()), 0.0, float2(t.get_width(), t.get_height()) - 1.0)))"),
                _ => ("depth2d<float>", "D", "D{t.sample(s, uv, level(0))}"),
            };
            let src = format!(
                "#include <metal_stdlib>\nusing namespace metal;\n\
                 struct V {{ float4 pos [[position]]; float2 uv; }};\n\
                 struct D {{ float d [[depth(any)]]; }};\n\
                 vertex V copy_vs(uint i [[vertex_id]]) {{ float2 p = float2((i << 1) & 2, i & 2); \
                 V o; o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0); o.uv = float2(p.x, 1.0 - p.y); return o; }}\n\
                 fragment {out} copy_fs(V in [[stage_in]], {ty} t [[texture(0)]], sampler s [[sampler(0)]], \
                 constant float4& r [[buffer(0)]]) {{ float2 uv = r.xy + in.uv * r.zw; return {body}; }}\n"
            );
            let Ok(lib) = self.device.newLibraryWithSource_options_error(&NSString::from_str(&src), None) else {
                return;
            };
            let desc = objc2_metal::MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("copy_vs")).as_deref());
            desc.setFragmentFunction(lib.newFunctionWithName(&NSString::from_str("copy_fs")).as_deref());
            if dk == 3 {
                desc.setDepthAttachmentPixelFormat(dpf);
            } else {
                unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) }.setPixelFormat(dpf);
            }
            let Ok(p) = self.device.newRenderPipelineStateWithDescriptor_error(&desc) else {
                warn_once("t2t-pipe", format!("CopyTextureToTexture: no copy pipeline for {:?}", dpf));
                return;
            };
            st.copy_pipes.insert(key, p);
        }
        if dk == 3 && st.copy_depth_state.is_none() {
            use objc2_metal::{MTLCompareFunction, MTLDepthStencilDescriptor, MTLDevice};
            let d = MTLDepthStencilDescriptor::new();
            d.setDepthCompareFunction(MTLCompareFunction::Always);
            d.setDepthWriteEnabled(true);
            st.copy_depth_state = self.device.newDepthStencilStateWithDescriptor(&d);
        }
        if st.copy_samplers.is_none() {
            let make = |f: MTLSamplerMinMagFilter| {
                let d = MTLSamplerDescriptor::new();
                d.setMinFilter(f);
                d.setMagFilter(f);
                d.setSAddressMode(MTLSamplerAddressMode::ClampToEdge);
                d.setTAddressMode(MTLSamplerAddressMode::ClampToEdge);
                self.device.newSamplerStateWithDescriptor(&d)
            };
            let (Some(n), Some(l)) = (make(MTLSamplerMinMagFilter::Nearest), make(MTLSamplerMinMagFilter::Linear)) else {
                return;
            };
            st.copy_samplers = Some([n, l]);
        }
        let pipe = st.copy_pipes[&key].clone();
        let sampler = st.copy_samplers.as_ref().unwrap()[(flags & 1) as usize].clone();
        // The source region in normalized coordinates of its level; a mirrored axis runs from the far edge back.
        let (lw, lh) = ((stex.width() >> sg.level).max(1) as f32, (stex.height() >> sg.level).max(1) as f32);
        let mut r = [
            sg.origin.x as f32 / lw,
            sg.origin.y as f32 / lh,
            sg.size.width as f32 / lw,
            sg.size.height as f32 / lh,
        ];
        if flags & 4 != 0 {
            r[0] += r[2];
            r[2] = -r[2];
        }
        if flags & 8 != 0 {
            r[1] += r[3];
            r[3] = -r[3];
        }
        let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
        let Some(buf) = (unsafe {
            self.device.newBufferWithBytes_length_options(
                std::ptr::NonNull::new(bytes.as_ptr() as *mut libc::c_void).unwrap(),
                bytes.len(),
                objc2_metal::MTLResourceOptions::StorageModeShared,
            )
        }) else {
            return;
        };
        let layers = sg.layers.min(dg.layers);
        for i in 0..layers {
            // One level and layer of the source as a plain 2D texture.
            let Some(view) = (unsafe {
                stex.newTextureViewWithPixelFormat_textureType_levels_slices(
                    spf,
                    MTLTextureType::Type2D,
                    NSRange::new(sg.level, 1),
                    NSRange::new(sg.slice0 + i, 1),
                )
            }) else {
                return;
            };
            let pass = MTLRenderPassDescriptor::renderPassDescriptor();
            if dk == 3 {
                let att = pass.depthAttachment();
                att.setTexture(Some(dtex));
                att.setLevel(dg.level);
                att.setSlice(dg.slice0 + i);
                att.setLoadAction(MTLLoadAction::Load);
                att.setStoreAction(MTLStoreAction::Store);
            } else {
                let att = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
                att.setTexture(Some(dtex));
                att.setLevel(dg.level);
                att.setSlice(dg.slice0 + i);
                att.setLoadAction(MTLLoadAction::Load);
                att.setStoreAction(MTLStoreAction::Store);
            }
            st.issuer.push(super::issuer::Op::Begin { cb: cb.retain(), desc: pass, label: "copy texture->texture (drawn)".to_string() });
            st.issuer.push(super::issuer::Op::Pipeline(pipe.clone()));
            if let Some(d) = st.copy_depth_state.as_ref().filter(|_| dk == 3) {
                st.issuer.push(super::issuer::Op::DepthStencil(d.clone()));
            }
            st.issuer.push(super::issuer::Op::Viewport(objc2_metal::MTLViewport {
                originX: dg.origin.x as f64,
                originY: dg.origin.y as f64,
                width: dg.size.width as f64,
                height: dg.size.height as f64,
                znear: 0.0,
                zfar: 1.0,
            }));
            st.issuer.push(super::issuer::Op::FTex(view, 0));
            st.issuer.push(super::issuer::Op::FSamp(Some(sampler.clone()), 0));
            st.issuer.push(super::issuer::Op::FBuf(buf.clone(), 0, 0));
            st.issuer.push(super::issuer::Op::Draw {
                prim: objc2_metal::MTLPrimitiveType::Triangle,
                start: 0,
                count: 3,
                instances: 1,
                base_instance: 0,
            });
            st.issuer.push(super::issuer::Op::End);
            self.note_encoder(st, "copy texture->texture (drawn)");
        }
        st.stats.copies += 1;
    }

    /// ClearTexture of a block-compressed texture: the blocks the region touches, each the clear value's first bytes.
    #[allow(clippy::too_many_arguments)]
    unsafe fn clear_blocks(
        &self,
        st: &mut State,
        cb: &ProtocolObject<dyn MTLCommandBuffer>,
        tex: &Tex,
        info: &crate::nvn::layout::FormatInfo,
        layers: std::ops::Range<usize>,
        region: &Region,
        color: &[u32; 4],
        level: usize,
        (lw, lh): (usize, usize),
    ) {
        use objc2_metal::MTLDevice;
        let (bw, bh) = (info.block_w as usize, info.block_h as usize);
        // The blocks, and the texels of them the level has.
        let span = |at: i32, size: i32, all: usize, block: usize| {
            let end = if size <= 0 { all } else { (at as i64 + size as i64).clamp(0, all as i64) as usize };
            (at.max(0) as usize / block, end.div_ceil(block))
        };
        let ((x0, x1), (y0, y1)) = (span(region.x, region.w, lw, bw), span(region.y, region.h, lh, bh));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let is_3d = tex.textureType() == MTLTextureType::Type3D;
        let slices = if is_3d {
            let (z, depth) = (region.z.max(0) as usize, (tex.depth() >> level).max(1));
            z..if region.d <= 0 { depth } else { (z + region.d as usize).min(depth) }
        } else {
            layers
        };
        let block: Vec<u8> = color.iter().flat_map(|w| w.to_le_bytes()).take(info.bytes as usize).collect();
        let row = (x1 - x0) * block.len();
        let bytes = block.repeat((x1 - x0) * (y1 - y0));
        let Some(buf) = self.device.newBufferWithBytes_length_options(
            std::ptr::NonNull::new(bytes.as_ptr() as *mut libc::c_void).unwrap(),
            bytes.len(),
            objc2_metal::MTLResourceOptions::StorageModeShared,
        ) else {
            return;
        };
        let size = MTLSize { width: (x1 * bw).min(lw) - x0 * bw, height: (y1 * bh).min(lh) - y0 * bh, depth: 1 };
        let tex = tex.clone();
        st.issuer.push(super::issuer::Op::Blit { cb: cb.retain(), label: "clear compressed texture", f: Box::new(move |blit| {
            for i in slices {
                let (slice, z) = if is_3d { (0, i) } else { (i, 0) };
                blit.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &buf, 0, row, bytes.len(), size, &tex, slice, level, MTLOrigin { x: x0 * bw, y: y0 * bh, z },
                );
            }
        }) });
        self.note_encoder(st, "clear compressed texture");
    }

    /// A clear of part of a level, some channels, or slices of a 3D texture (ClearTexture, scissored or channel-masked
    /// ClearColor): a triangle over the level, the region as scissor and the channel mask as write mask, per slice.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn clear_region(
        &self,
        st: &mut super::State,
        cb: &ProtocolObject<dyn objc2_metal::MTLCommandBuffer>,
        tex: &super::Tex,
        dst: &crate::nvn::cmd::TexRef,
        region: &crate::nvn::cmd::Region,
        color: &[u32; 4],
        mask: i32,
        level: usize,
        (lw, lh): (usize, usize),
    ) {
        use objc2_metal::MTLDevice;
        let pf = tex.pixelFormat();
        // NVNclearColorMask: R 1, G 2, B 4, A 8 (0 is treated as all channels, as the full-clear path does).
        let mask = if mask & 0xF == 0 { 0xF } else { (mask & 0xF) as u8 };
        let kind = super::translated::pf_kind(pf);
        let key = (pf.0 as usize, mask);
        if !st.clear_pipes.contains_key(&key) {
            let ty = ["float4", "uint4", "int4"][kind.clamp(0, 2) as usize];
            let src = format!(
                "#include <metal_stdlib>\nusing namespace metal;\n\
                 vertex float4 clear_vs(uint i [[vertex_id]]) {{ return float4(float((i << 1) & 2) * 2.0 - 1.0, float(i & 2) * 2.0 - 1.0, 0.0, 1.0); }}\n\
                 fragment {ty} clear_fs(constant uint4& c [[buffer(0)]]) {{ return as_type<{ty}>(c); }}\n"
            );
            let Ok(lib) = self.device.newLibraryWithSource_options_error(&NSString::from_str(&src), None) else {
                return;
            };
            let desc = objc2_metal::MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("clear_vs")).as_deref());
            desc.setFragmentFunction(lib.newFunctionWithName(&NSString::from_str("clear_fs")).as_deref());
            let att = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
            att.setPixelFormat(pf);
            let mut wm = objc2_metal::MTLColorWriteMask::empty();
            for (bit, m) in [
                (1, objc2_metal::MTLColorWriteMask::Red),
                (2, objc2_metal::MTLColorWriteMask::Green),
                (4, objc2_metal::MTLColorWriteMask::Blue),
                (8, objc2_metal::MTLColorWriteMask::Alpha),
            ] {
                if mask & bit != 0 {
                    wm |= m;
                }
            }
            att.setWriteMask(wm);
            let Ok(p) = self.device.newRenderPipelineStateWithDescriptor_error(&desc) else {
                warn_once("cleartex-pipe", format!("ClearTexture: no clear pipeline for {:?}", pf));
                return;
            };
            st.clear_pipes.insert(key, p);
        }
        let pipe = st.clear_pipes[&key].clone();
        // Float formats take the clear color as floats, integer formats as raw values: either way the bits pass through.
        let bytes: Vec<u8> = color.iter().flat_map(|c| c.to_le_bytes()).collect();
        let Some(buf) = (unsafe {
            self.device.newBufferWithBytes_length_options(
                std::ptr::NonNull::new(bytes.as_ptr() as *mut libc::c_void).unwrap(),
                bytes.len(),
                objc2_metal::MTLResourceOptions::StorageModeShared,
            )
        }) else {
            return;
        };
        let x0 = region.x.max(0) as usize;
        let y0 = region.y.max(0) as usize;
        let x1 = if region.w <= 0 { lw } else { (region.x as i64 + region.w as i64).clamp(0, lw as i64) as usize };
        let y1 = if region.h <= 0 { lh } else { (region.y as i64 + region.h as i64).clamp(0, lh as i64) as usize };
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let is_3d = tex.textureType() == MTLTextureType::Type3D;
        let slices: Vec<usize> = if is_3d {
            let depth = (tex.depth() >> level).max(1);
            let z0 = region.z.max(0) as usize;
            let z1 = if region.d <= 0 { depth } else { (z0 + region.d as usize).min(depth) };
            (z0..z1).collect()
        } else {
            array_layers(tex, dst.layer, region).collect()
        };
        for slice in slices {
            let pass = MTLRenderPassDescriptor::renderPassDescriptor();
            let att = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
            att.setTexture(Some(tex));
            att.setLevel(level);
            if is_3d {
                att.setDepthPlane(slice);
            } else {
                att.setSlice(slice);
            }
            att.setLoadAction(MTLLoadAction::Load);
            att.setStoreAction(MTLStoreAction::Store);
            st.issuer.push(super::issuer::Op::Begin { cb: cb.retain(), desc: pass, label: "clear texture region".to_string() });
            st.issuer.push(super::issuer::Op::Pipeline(pipe.clone()));
            st.issuer.push(super::issuer::Op::Scissor(objc2_metal::MTLScissorRect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            }));
            st.issuer.push(super::issuer::Op::FBuf(buf.clone(), 0, 0));
            st.issuer.push(super::issuer::Op::Draw {
                prim: objc2_metal::MTLPrimitiveType::Triangle,
                start: 0,
                count: 3,
                instances: 1,
                base_instance: 0,
            });
            st.issuer.push(super::issuer::Op::End);
            self.note_encoder(st, "clear texture region");
        }
    }

    /// A depth / stencil clear of part of a level, or of some stencil bits (scissored ClearDepthStencil, or a stencil
    /// mask other than 0xff): a triangle at the clear depth over the level, the region as scissor, the stencil value
    /// written through the mask as reference with compare Always and pass op Replace.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn clear_depth_region(
        &self,
        st: &mut super::State,
        cb: &ProtocolObject<dyn objc2_metal::MTLCommandBuffer>,
        tex: &super::Tex,
        level: usize,
        slice: usize,
        (x0, y0, x1, y1): (usize, usize, usize, usize),
        depth: Option<f32>,
        stencil: Option<(u32, u8)>,
    ) {
        use objc2_metal::MTLDevice;
        let pf = tex.pixelFormat();
        let has_stencil = matches!(pf, MTLPixelFormat::Depth32Float_Stencil8 | MTLPixelFormat::Stencil8);
        let has_depth = pf != MTLPixelFormat::Stencil8;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // Colour clear pipelines use channel masks 1..15: 0x80 marks the depth / stencil one of a format.
        let key = (pf.0 as usize, 0x80u8);
        if !st.clear_pipes.contains_key(&key) {
            let src = "#include <metal_stdlib>\nusing namespace metal;\n\
                 vertex float4 clear_ds_vs(uint i [[vertex_id]], constant float& z [[buffer(0)]]) { return float4(float((i << 1) & 2) * 2.0 - 1.0, float(i & 2) * 2.0 - 1.0, z, 1.0); }\n";
            let Ok(lib) = self.device.newLibraryWithSource_options_error(&NSString::from_str(src), None) else {
                return;
            };
            let desc = objc2_metal::MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("clear_ds_vs")).as_deref());
            if has_depth {
                desc.setDepthAttachmentPixelFormat(pf);
            }
            if has_stencil {
                desc.setStencilAttachmentPixelFormat(pf);
            }
            let Ok(p) = self.device.newRenderPipelineStateWithDescriptor_error(&desc) else {
                warn_once("cleards-pipe", format!("ClearDepthStencil: no clear pipeline for {:?}", pf));
                return;
            };
            st.clear_pipes.insert(key, p);
        }
        let pipe = st.clear_pipes[&key].clone();
        let write_depth = depth.is_some() && has_depth;
        let smask = stencil.filter(|_| has_stencil).map_or(0, |(_, m)| m);
        let ds_key = (write_depth, smask);
        if !st.clear_ds_states.contains_key(&ds_key) {
            let desc = objc2_metal::MTLDepthStencilDescriptor::new();
            desc.setDepthCompareFunction(objc2_metal::MTLCompareFunction::Always);
            desc.setDepthWriteEnabled(write_depth);
            if has_stencil {
                let sd = objc2_metal::MTLStencilDescriptor::new();
                sd.setStencilCompareFunction(objc2_metal::MTLCompareFunction::Always);
                sd.setStencilFailureOperation(objc2_metal::MTLStencilOperation::Replace);
                sd.setDepthFailureOperation(objc2_metal::MTLStencilOperation::Replace);
                sd.setDepthStencilPassOperation(objc2_metal::MTLStencilOperation::Replace);
                sd.setReadMask(0xff);
                sd.setWriteMask(smask as u32);
                desc.setFrontFaceStencil(Some(&sd));
                desc.setBackFaceStencil(Some(&sd));
            }
            let Some(d) = self.device.newDepthStencilStateWithDescriptor(&desc) else {
                return;
            };
            st.clear_ds_states.insert(ds_key, d);
        }
        let ds = st.clear_ds_states[&ds_key].clone();
        let z = super::clear_depth_value(pf, depth.unwrap_or(0.0)) as f32;
        let Some(buf) = (unsafe {
            self.device.newBufferWithBytes_length_options(
                std::ptr::NonNull::new(z.to_le_bytes().as_ptr() as *mut libc::c_void).unwrap(),
                4,
                objc2_metal::MTLResourceOptions::StorageModeShared,
            )
        }) else {
            return;
        };
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        if has_depth {
            let d = pass.depthAttachment();
            d.setTexture(Some(tex));
            d.setLevel(level);
            d.setSlice(slice);
            d.setLoadAction(MTLLoadAction::Load);
            d.setStoreAction(MTLStoreAction::Store);
        }
        if has_stencil {
            let s = pass.stencilAttachment();
            s.setTexture(Some(tex));
            s.setLevel(level);
            s.setSlice(slice);
            s.setLoadAction(MTLLoadAction::Load);
            s.setStoreAction(MTLStoreAction::Store);
        }
        let value = stencil.map_or(0, |(v, _)| v & 0xff);
        st.issuer.push(super::issuer::Op::Begin { cb: cb.retain(), desc: pass, label: "clear depth region".to_string() });
        st.issuer.push(super::issuer::Op::Pipeline(pipe));
        st.issuer.push(super::issuer::Op::DepthStencil(ds));
        st.issuer.push(super::issuer::Op::StencilRef(value, value));
        st.issuer.push(super::issuer::Op::Scissor(objc2_metal::MTLScissorRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        }));
        st.issuer.push(super::issuer::Op::VBuf(buf, 0, 0));
        st.issuer.push(super::issuer::Op::Draw {
            prim: objc2_metal::MTLPrimitiveType::Triangle,
            start: 0,
            count: 3,
            instances: 1,
            base_instance: 0,
        });
        st.issuer.push(super::issuer::Op::End);
        self.note_encoder(st, "clear depth region");
    }
}
