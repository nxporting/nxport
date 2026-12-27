// NVN's copy and clear commands (nvnCommandBufferCopy*, ClearBuffer, ClearTexture) as Vulkan transfers, in stream
// order with everything around them.

use super::*;
use crate::nvn::cmd::{Region, TexRef};

/// Where in an image a copy lands, and the buffer side's layout.
struct Geometry {
    level: u32,
    base_layer: u32,
    layers: u32,
    offset: vk::Offset3D,
    extent: vk::Extent3D,
    /// Buffer row length and image height in texels (0: tightly packed).
    row_texels: u32,
    image_rows: u32,
    bytes_per_image: usize,
    aspect: vk::ImageAspectFlags,
}

/// `at`: the level / layer texture `t` starts at in `img` (an alias of a larger texture).
fn geometry(t: &NvnTexture, img: &texture::Image, at: (u32, u32), r: &TexRef, region: &Region, row_stride: isize, image_stride: isize) -> Option<Geometry> {
    let info = crate::nvn::layout::format_info(t.format)?;
    let level = (r.level as u32 + at.0).min(img.levels - 1);
    let (lw, lh) = ((img.extent.width >> level).max(1), (img.extent.height >> level).max(1));
    // A zero-sized region means the whole level.
    let w = if region.w > 0 { region.w as u32 } else { lw };
    let h = if region.h > 0 { region.h as u32 } else { lh };
    let d = region.d.max(1) as u32;
    let is3d = img.extent.depth > 1;
    let (wb, hb) = (w.div_ceil(info.block_w), h.div_ceil(info.block_h));
    let tight = wb as usize * info.bytes as usize;
    let row = if row_stride > 0 { row_stride as usize } else { tight };
    let bytes_per_image = if image_stride > 0 { image_stride as usize } else { row * hb as usize };
    if row % info.bytes as usize != 0 {
        return None;
    }
    let row_texels = (row / info.bytes as usize) as u32 * info.block_w;
    let image_rows = (bytes_per_image / row) as u32 * info.block_h;
    Some(Geometry {
        level,
        base_layer: if is3d { 0 } else { at.1 + r.layer as u32 + region.z.max(0) as u32 },
        layers: if is3d { 1 } else { d },
        offset: vk::Offset3D { x: region.x.max(0), y: region.y.max(0), z: if is3d { region.z.max(0) } else { 0 } },
        extent: vk::Extent3D { width: w, height: h, depth: if is3d { d } else { 1 } },
        row_texels,
        image_rows,
        bytes_per_image,
        aspect: format::aspects(img.format),
    })
}

/// A copy from NVN format `s` (Vulkan `s_own`) to `d` (`d_own`) converts texels rather than copying bits: other colour
/// encodings, both blittable (not integer, depth or compressed). sRGB and linear variants of one encoding copy as bits.
fn converts(s: i32, s_own: vk::Format, d: i32, d_own: vk::Format) -> bool {
    let plain = |f: vk::Format| match f {
        vk::Format::R8G8B8A8_SRGB => vk::Format::R8G8B8A8_UNORM,
        vk::Format::B8G8R8A8_SRGB => vk::Format::B8G8R8A8_UNORM,
        vk::Format::A8B8G8R8_SRGB_PACK32 => vk::Format::A8B8G8R8_UNORM_PACK32,
        f => f,
    };
    let blittable = |n: i32, f: vk::Format| {
        matches!(format::kind(n), format::Kind::Float)
            && !format::is_depth(f)
            && !crate::nvn::layout::format_info(n).is_some_and(|i| i.block_w > 1)
    };
    plain(s_own) != plain(d_own) && blittable(s, s_own) && blittable(d, d_own)
}

impl Ctx {
    /// A scaled or converting CopyTextureToTexture between textures whose images hold another format of the same texel
    /// size (images are shared across format::alias_compatible formats): a blit filters and converts in the images'
    /// formats, which would mix the bits of the textures' own ones (Captain Toad's title-to-book swipe: RGB10A2 texels
    /// in RGBA8 images, filtered as bytes). The texels go bit for bit into images of the textures' own formats, are
    /// blitted there and come back.
    unsafe fn copy_in_format(
        &mut self,
        st: &NvnTexture,
        si: vk::Image,
        sg: &Geometry,
        dt: &NvnTexture,
        di: vk::Image,
        dg: &Geometry,
        flags: i32,
    ) {
        let (Some(ts), Some(td)) = (self.scale_temp(st, sg.extent), self.scale_temp(dt, dg.extent)) else { return };
        let color = |level, layer| {
            vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(level).base_array_layer(layer).layer_count(1)
        };
        let zero = vk::Offset3D::default();
        let to_temp = vk::ImageCopy::default()
            .src_subresource(color(sg.level, sg.base_layer))
            .src_offset(sg.offset)
            .dst_subresource(color(0, 0))
            .dst_offset(zero)
            .extent(sg.extent);
        let end = |e: vk::Extent3D| vk::Offset3D { x: e.width as i32, y: e.height as i32, z: 1 };
        // NVNcopyFlags MIRROR_X / Y: the destination's corners swapped on that axis (the temporaries are 2D).
        let mut dc = [zero, end(dg.extent)];
        if flags & 4 != 0 {
            (dc[0].x, dc[1].x) = (dc[1].x, dc[0].x);
        }
        if flags & 8 != 0 {
            (dc[0].y, dc[1].y) = (dc[1].y, dc[0].y);
        }
        let blit = vk::ImageBlit::default()
            .src_subresource(color(0, 0))
            .src_offsets([zero, end(sg.extent)])
            .dst_subresource(color(0, 0))
            .dst_offsets(dc);
        let from_temp = vk::ImageCopy::default()
            .src_subresource(color(0, 0))
            .src_offset(zero)
            .dst_subresource(color(dg.level, dg.base_layer))
            .dst_offset(dg.offset)
            .extent(dg.extent);
        let float = |f| matches!(format::kind(f), format::Kind::Float);
        // A scaled copy averages only with NVN_COPY_FLAGS_LINEAR_FILTER_BIT; else it takes the nearest texel.
        let linear = flags & 1 != 0 && float(st.format) && float(dt.format) && sg.extent != dg.extent;
        let filter = if linear { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
        self.rec.cmd(move |d, cb| {
            let g = vk::ImageLayout::GENERAL;
            d.device.cmd_copy_image(cb, si, g, ts, g, &[to_temp]);
            d.full_barrier(cb);
            d.device.cmd_blit_image(cb, ts, g, td, g, &[blit], filter);
            d.full_barrier(cb);
            d.device.cmd_copy_image(cb, td, g, di, g, &[from_temp]);
        });
    }

    /// A single-level 2D image of texture `t`'s own format and `extent`, for copy_in_format; made once per
    /// (format, size).
    unsafe fn scale_temp(&mut self, t: &NvnTexture, extent: vk::Extent3D) -> Option<vk::Image> {
        let key = (t.format, extent.width, extent.height);
        if let Some(&i) = self.scale_temps.get(&key) {
            return Some(i);
        }
        let mut d = texture::Desc::of(t);
        d.storage = 0;
        d.params.target = crate::nvn::layout::NVN_TARGET_2D;
        d.params.width = extent.width as i32;
        d.params.height = extent.height as i32;
        d.params.depth = 1;
        d.params.levels = 1;
        d.params.samples = 1;
        d.params.flags = 0;
        d.params.stride = 0;
        let img = self.tex.create(&self.dev, &d)?;
        let i = img.image;
        // Kept for the life of the device (a few per game at most).
        std::mem::forget(img);
        self.scale_temps.insert(key, i);
        Some(i)
    }

    /// The image a recorded texture reference names: the texture, its image's description, image and where the
    /// texture starts in it.
    unsafe fn tex_ref(&mut self, r: &TexRef) -> Option<(NvnTexture, texture::Desc, vk::Image, (u32, u32))> {
        let addr = crate::nvn::api::resolve_texture_ref(r.texture, r.gen);
        let (_, t) = crate::nvn::api::texture_snapshot(addr)?;
        let (d, level, layer) = self.tex.locate(&t);
        let img = self.tex.get_desc(&self.dev, &d)?;
        Some((t, d, img.image, (level, layer)))
    }

    /// Guest memory [addr, addr + len) as a buffer range: in place when its pool is imported, else a copy (written back
    /// after the submit when the GPU writes it).
    pub(super) unsafe fn guest_range(&mut self, addr: u64, len: usize, write: bool) -> Option<(vk::Buffer, u64)> {
        let a = crate::nvn::api::translate_virtual(addr as usize);
        if a < 0x10000 || len == 0 {
            return None;
        }
        if write {
            // Vertex data taken from this memory earlier in the submit is taken again (gpu_written_vertices).
            if !self.vb_memo.is_empty() {
                self.vb_memo.retain(|&(va, vs), _| va + vs <= a || va >= a + len);
            }
            self.gpu_write_added(a, a + len);
            crate::guest::dirty_track::release_for_gpu(a, len);
            crate::gpu::vulkan::guard::note_write(a, len);
        }
        // Memory with a shadow (GPU work wrote it): the copy reads or writes the shadow, in GPU order with those writes.
        // Other copy destinations stay in place (copies write host memory fast enough; a shadow each would fill the
        // mapped device memory with readbacks).
        if self.shadows.shadowed(a, len, crate::gpu::vulkan::inflight::completed()) {
            if let Some(x) = self.shadow(a, len, write) {
                return Some(x);
            }
        }
        // A source only the CPU writes is copied now with the early fence (Ctx::ram_snapshot), and not imported for it:
        // textures in imported memory lose their write tracking.
        let imported = if write || !self.ram_snapshot(a, len) { self.imports.find(&self.dev, a, len) } else { None };
        if let Some(x) = imported {
            if !write {
                crate::gpu::vulkan::guard::note_read(a, len);
            }
            return Some(x);
        }
        let (buf, off, p) = self.arena.alloc(&self.dev, len)?;
        crate::gpu::report_guard::engine_copy(std::slice::from_raw_parts_mut(p, len), a as *const u8);
        crate::gpu::vulkan::guard::patch(a, p, len);
        if write {
            self.writebacks.push((a, p, len));
        }
        Some((buf, off))
    }

    /// The frame history's journal: a copy, clear or downsample, with the images it reads and writes named as draws'
    /// samples name them (a texture filled by a copy is otherwise written by nothing the journal shows).
    unsafe fn journal_copy(&mut self, what: &str, c: &Cmd) {
        let image = |s: &mut Self, r: &crate::nvn::cmd::TexRef| -> String {
            let Some((_, t)) = crate::nvn::api::texture_snapshot(r.texture) else { return "?".into() };
            let (d, level, layer) = s.tex.locate(&t);
            match s.tex.images.get(&d) {
                Some(i) => format!("{:x}:{} {}x{} at {}/{}", vk::Handle::as_raw(i.image), t.format, t.width, t.height, level + r.level as u32, layer + r.layer as u32),
                None => format!("(no image):{} {}x{}", t.format, t.width, t.height),
            }
        };
        let l = match c {
            Cmd::CopyTextureToTexture(p) => format!("{what}: {} -> {}", image(&mut *self, &p.src), image(&mut *self, &p.dst)),
            Cmd::Downsample(p) => format!("{what}: {} -> {}", image(&mut *self, &p.src), image(&mut *self, &p.dst)),
            Cmd::ClearTexture(p) => format!("{what}: {}", image(&mut *self, &p.dst)),
            Cmd::CopyBufferToTexture { src, dst, .. } => format!("{what}: {src:#x} -> {}", image(&mut *self, dst)),
            Cmd::CopyTextureToBuffer { src, dst, .. } => format!("{what}: {} -> {dst:#x}", image(&mut *self, src)),
            _ => what.to_string(),
        };
        crate::gpu::history::journal(|| l);
    }

    pub(super) unsafe fn exec_copy(&mut self, c: &Cmd) {
        self.end_pass();
        // Always marked, not only with --gpu-checkpoints-each: copies and clears run between passes, where the coarse
        // checkpoints (pass begin and end) cannot tell one that never finishes from idle.
        let (what, args): (&'static str, [u64; 4]) = match c {
            Cmd::CopyBufferToBuffer { src, dst, size } => ("copy buffer (source, destination, bytes)", [*src, *dst, *size as u64, 0]),
            Cmd::ClearBuffer { dst, size, .. } => ("clear buffer (destination, bytes)", [*dst, *size as u64, 0, 0]),
            Cmd::CopyBufferToTexture { src, .. } => ("copy buffer to texture (source)", [*src, 0, 0, 0]),
            Cmd::CopyTextureToBuffer { dst, .. } => ("copy texture to buffer (destination)", [*dst, 0, 0, 0]),
            Cmd::CopyTextureToTexture(_) => ("copy texture to texture", [0; 4]),
            Cmd::ClearTexture(_) => ("clear texture", [0; 4]),
            Cmd::Downsample(_) => ("downsample", [0; 4]),
            _ => ("copy", [0; 4]),
        };
        self.checkpoint(what, args);
        if crate::gpu::history::journal_on() {
            self.journal_copy(what, c);
        }
        match c {
            Cmd::CopyBufferToBuffer { src, dst, size } => {
                let (Some((sb, so)), Some((db, d_off))) = (self.guest_range(*src, *size, false), self.guest_range(*dst, *size, true)) else {
                    return;
                };
                let region = vk::BufferCopy { src_offset: so, dst_offset: d_off, size: *size as u64 };
                self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer(cb, sb, db, &[region]));
            }
            Cmd::ClearBuffer { dst, size, value } => {
                let Some((db, off)) = self.guest_range(*dst, *size, true) else { return };
                if off % 4 != 0 || size % 4 != 0 {
                    self.warn("ClearBuffer of an unaligned range");
                    return;
                }
                let (size, value) = (*size as u64, *value);
                self.rec.cmd(move |d, cb| d.device.cmd_fill_buffer(cb, db, off, size, value));
            }
            Cmd::CopyBufferToTexture { src, dst, region, row_stride, image_stride } => {
                let Some((t, d, image, at)) = self.tex_ref(dst) else { return };
                let img = self.tex.images.get_mut(&d).unwrap();
                img.mark_gpu_write();
                let Some(g) = geometry(&t, img, at, dst, region, *row_stride, *image_stride) else {
                    self.warn("CopyBufferToTexture with a row stride that is not whole texels");
                    return;
                };
                let total = g.bytes_per_image * g.layers.max(g.extent.depth) as usize;
                let Some((sb, so)) = self.guest_range(*src, total, false) else { return };
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(so)
                    .buffer_row_length(g.row_texels)
                    .buffer_image_height(g.image_rows)
                    .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(g.aspect).mip_level(g.level).base_array_layer(g.base_layer).layer_count(g.layers))
                    .image_offset(g.offset)
                    .image_extent(g.extent);
                self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer_to_image(cb, sb, image, vk::ImageLayout::GENERAL, &[region]));
            }
            Cmd::CopyTextureToBuffer { src, region, dst, row_stride, image_stride } => {
                let Some((t, d, image, at)) = self.tex_ref(src) else { return };
                let img = &self.tex.images[&d];
                let Some(g) = geometry(&t, img, at, src, region, *row_stride, *image_stride) else { return };
                let total = g.bytes_per_image * g.layers.max(g.extent.depth) as usize;
                let Some((db, d_off)) = self.guest_range(*dst, total, true) else { return };
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(d_off)
                    .buffer_row_length(g.row_texels)
                    .buffer_image_height(g.image_rows)
                    .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(g.aspect).mip_level(g.level).base_array_layer(g.base_layer).layer_count(g.layers))
                    .image_offset(g.offset)
                    .image_extent(g.extent);
                self.rec.cmd(move |d, cb| d.device.cmd_copy_image_to_buffer(cb, image, vk::ImageLayout::GENERAL, db, &[region]));
            }
            Cmd::CopyTextureToTexture(p) => {
                let (Some((st_, sd, si, sat)), Some((dt, dd, di, dat))) = (self.tex_ref(&p.src), self.tex_ref(&p.dst)) else { return };
                let simg = &self.tex.images[&sd];
                let (sfmt, saspect) = (simg.format, format::aspects(simg.format));
                let Some(sg) = geometry(&st_, simg, sat, &p.src, &p.src_region, 0, 0) else { return };
                let dimg = self.tex.images.get_mut(&dd).unwrap();
                dimg.mark_gpu_write();
                let dfmt = dimg.format;
                let Some(dg) = geometry(&dt, dimg, dat, &p.dst, &p.dst_region, 0, 0) else { return };
                let sub = |g: &Geometry, aspect| {
                    vk::ImageSubresourceLayers::default().aspect_mask(aspect).mip_level(g.level).base_array_layer(g.base_layer).layer_count(g.layers.min(sg.layers))
                };
                // The texels' own formats: an image may be shared with another format of the same size
                // (format::alias_compatible), and a blit filters in the image's format.
                let s_own = texture::device_format(&self.dev, st_.format).unwrap_or(sfmt);
                let d_own = texture::device_format(&self.dev, dt.format).unwrap_or(dfmt);
                // Copies between colour formats of other encodings convert, as the console's copy engine does (Captain Toad
                // copies its RGB10A2 course renders into RGBA8 thumbnails); a bit-for-bit copy left RGB10A2 bits in RGBA8.
                let convert = converts(st_.format, s_own, dt.format, d_own);
                if (sg.extent != dg.extent || convert) && (s_own != sfmt || d_own != dfmt) && !format::is_depth(sfmt) {
                    self.copy_in_format(&st_, si, &sg, &dt, di, &dg, p.flags);
                } else if sg.extent == dg.extent && !convert && p.flags & 0x1c == 0 && (sfmt == dfmt || format::aspects(dfmt) == saspect) {
                    let r = vk::ImageCopy::default()
                        .src_subresource(sub(&sg, saspect))
                        .src_offset(sg.offset)
                        .dst_subresource(sub(&dg, format::aspects(dfmt)))
                        .dst_offset(dg.offset)
                        .extent(sg.extent);
                    self.rec.cmd(move |d, cb| d.device.cmd_copy_image(cb, si, vk::ImageLayout::GENERAL, di, vk::ImageLayout::GENERAL, &[r]));
                } else {
                    // Different sizes (a scaled copy), formats (a converting one) or a mirrored copy (NVNcopyFlags
                    // MIRROR_X / Y / Z: the destination's corners swapped on that axis).
                    let corners = |g: &Geometry| {
                        [g.offset, vk::Offset3D { x: g.offset.x + g.extent.width as i32, y: g.offset.y + g.extent.height as i32, z: g.offset.z + g.extent.depth as i32 }]
                    };
                    let mut dc = corners(&dg);
                    if p.flags & 4 != 0 {
                        (dc[0].x, dc[1].x) = (dc[1].x, dc[0].x);
                    }
                    if p.flags & 8 != 0 {
                        (dc[0].y, dc[1].y) = (dc[1].y, dc[0].y);
                    }
                    if p.flags & 0x10 != 0 {
                        (dc[0].z, dc[1].z) = (dc[1].z, dc[0].z);
                    }
                    let r = vk::ImageBlit::default()
                        .src_subresource(sub(&sg, saspect))
                        .src_offsets(corners(&sg))
                        .dst_subresource(sub(&dg, format::aspects(dfmt)))
                        .dst_offsets(dc);
                    // A scaled copy averages only with NVN_COPY_FLAGS_LINEAR_FILTER_BIT; else it takes the nearest texel.
                    let linear = p.flags & 1 != 0 && sg.extent != dg.extent && !format::is_depth(sfmt);
                    let filter = if linear { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
                    self.rec.cmd(move |d, cb| d.device.cmd_blit_image(cb, si, vk::ImageLayout::GENERAL, di, vk::ImageLayout::GENERAL, &[r], filter));
                }
            }
            Cmd::Downsample(p) => self.resolve(p),
            Cmd::ClearTexture(p) => {
                let Some((t, d, image, at)) = self.tex_ref(&p.dst) else { return };
                let img = self.tex.images.get_mut(&d).unwrap();
                img.mark_gpu_write();
                let (fmt, levels, layers, extent, samples) = (img.format, img.levels, img.layers, img.extent, img.samples);
                let Some(g) = geometry(&t, img, at, &p.dst, &p.region, 0, 0) else { return };
                let level_extent = ((extent.width >> g.level).max(1), (extent.height >> g.level).max(1));
                let whole = g.offset.x == 0 && g.offset.y == 0 && (g.extent.width, g.extent.height) == level_extent;
                // No channel named: all of them, as on Metal.
                let channels = if p.mask & 0xF == 0 { 0xF } else { p.mask as u32 & 0xF };
                // A region, or some channels, go through a view: a pass clears its render area alone.
                let blocks = crate::nvn::layout::format_info(t.format).is_some_and(|i| i.block_w > 1);
                let region = (!whole || channels != 0xF) && !blocks && !format::is_depth(fmt);
                // A depth region is drawn; a block-compressed one is filled with the clear value as an encoded block. A
                // compressed format the device decodes into another (ASTC) has no such block to fill.
                let depth_region = !whole && format::is_depth(fmt);
                let block_region = !whole && blocks && format::texture(t.format) == Some(fmt);
                if !whole && !region && !depth_region && !block_region {
                    self.warn("compressed texture clears of a region clear the whole level");
                }
                let range = vk::ImageSubresourceRange::default()
                    .aspect_mask(format::aspects(fmt))
                    .base_mip_level(g.level)
                    .level_count(1.min(levels))
                    .base_array_layer(g.base_layer.min(layers - 1))
                    .layer_count(g.layers.min(layers - g.base_layer.min(layers - 1)));
                if depth_region {
                    let (x, y) = ((g.offset.x as u32).min(level_extent.0), (g.offset.y as u32).min(level_extent.1));
                    let (w, h) = (g.extent.width.min(level_extent.0 - x), g.extent.height.min(level_extent.1 - y));
                    if w == 0 || h == 0 {
                        return;
                    }
                    let (depth, stencil) = (f32::from_bits(p.color[0]), p.color[1]);
                    let has_stencil = format::aspects(fmt).contains(vk::ImageAspectFlags::STENCIL);
                    let area = vk::Rect2D { offset: vk::Offset2D { x: x as i32, y: y as i32 }, extent: vk::Extent2D { width: w, height: h } };
                    let into = masked_clear::Into { colors: vec![], depth: fmt, samples };
                    for layer in range.base_array_layer..range.base_array_layer + range.layer_count {
                        let img = self.tex.images.get_mut(&d).unwrap();
                        let Some(view) = Textures::view(&self.dev, img, vk::ImageViewType::TYPE_2D, fmt, g.level, 1, layer, 1, [2, 3, 4, 5], false) else { continue };
                        self.rec.cmd(move |d, cb| {
                            let attach = vk::RenderingAttachmentInfo::default()
                                .image_view(view)
                                .image_layout(vk::ImageLayout::GENERAL)
                                .load_op(vk::AttachmentLoadOp::LOAD)
                                .store_op(vk::AttachmentStoreOp::STORE);
                            let info = vk::RenderingInfo::default().render_area(area).layer_count(1).depth_attachment(&attach);
                            if has_stencil {
                                d.device.cmd_begin_rendering(cb, &info.stencil_attachment(&attach));
                            } else {
                                d.device.cmd_begin_rendering(cb, &info);
                            }
                        });
                        self.masked_clear(&into, masked_clear::Part::DepthStencil { depth: true }, masked_clear::Value::DepthStencil(depth, stencil & 0xFF, 0xFF), area);
                        self.rec.cmd(move |d, cb| d.device.cmd_end_rendering(cb));
                    }
                } else if block_region {
                    // The region's blocks, each the clear value's first bytes; the edge blocks of a level that is not a whole
                    // number of them are clipped by the level.
                    let Some(info) = crate::nvn::layout::format_info(t.format) else { return };
                    let (bw, bh) = (info.block_w, info.block_h);
                    let x0 = (g.offset.x as u32 / bw * bw).min(level_extent.0);
                    let y0 = (g.offset.y as u32 / bh * bh).min(level_extent.1);
                    let x1 = ((g.offset.x as u32).saturating_add(g.extent.width).div_ceil(bw) * bw).min(level_extent.0.div_ceil(bw) * bw);
                    let y1 = ((g.offset.y as u32).saturating_add(g.extent.height).div_ceil(bh) * bh).min(level_extent.1.div_ceil(bh) * bh);
                    if x1 <= x0 || y1 <= y0 {
                        return;
                    }
                    let (nx, ny) = ((x1 - x0) / bw, (y1 - y0) / bh);
                    let slices = if extent.depth > 1 { g.extent.depth.min((extent.depth >> g.level).max(1)) } else { range.layer_count };
                    let block: Vec<u8> = p.color.iter().flat_map(|w| w.to_le_bytes()).take(info.bytes as usize).collect();
                    let len = (nx * ny * slices) as usize * block.len();
                    let Some((buf, off, ptr)) = self.arena.alloc(&self.dev, len) else { return };
                    for chunk in std::slice::from_raw_parts_mut(ptr, len).chunks_exact_mut(block.len()) {
                        chunk.copy_from_slice(&block);
                    }
                    let (z, layer0, layers, depth) = if extent.depth > 1 { (g.offset.z, 0, 1, slices) } else { (0, range.base_array_layer, slices, 1) };
                    let copy = vk::BufferImageCopy::default()
                        .buffer_offset(off)
                        .buffer_row_length(nx * bw)
                        .buffer_image_height(ny * bh)
                        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(g.level).base_array_layer(layer0).layer_count(layers))
                        .image_offset(vk::Offset3D { x: x0 as i32, y: y0 as i32, z })
                        .image_extent(vk::Extent3D { width: x1.min(level_extent.0) - x0, height: y1.min(level_extent.1) - y0, depth });
                    self.rec.cmd(move |d, cb| d.device.cmd_copy_buffer_to_image(cb, buf, image, vk::ImageLayout::GENERAL, &[copy]));
                } else if format::is_depth(fmt) {
                    let v = vk::ClearDepthStencilValue { depth: f32::from_bits(p.color[0]), stencil: p.color[1] };
                    self.rec.cmd(move |d, cb| d.device.cmd_clear_depth_stencil_image(cb, image, vk::ImageLayout::GENERAL, &v, &[range]));
                } else if let Some(view_fmt) = texture::device_format(&self.dev, t.format).filter(|v| *v != fmt || region) {
                    // An image shared with another format (format::alias_compatible): the value is in the texture's format,
                    // so the clear goes through a view in it.
                    let v = vk::ClearValue { color: vk::ClearColorValue { uint32: p.color } };
                    // A 3D image's depth slices are its views' layers.
                    let (first, count) = if extent.depth > 1 {
                        let depth = (extent.depth >> g.level).max(1);
                        let first = (g.offset.z as u32).min(depth - 1);
                        (first, g.extent.depth.min(depth - first))
                    } else {
                        (range.base_array_layer, range.layer_count)
                    };
                    let (x, y) = ((g.offset.x as u32).min(level_extent.0), (g.offset.y as u32).min(level_extent.1));
                    let (w, h) = (g.extent.width.min(level_extent.0 - x), g.extent.height.min(level_extent.1 - y));
                    if w == 0 || h == 0 {
                        return;
                    }
                    for layer in first..first + count {
                        let img = self.tex.images.get_mut(&d).unwrap();
                        let Some(view) = Textures::view(&self.dev, img, vk::ImageViewType::TYPE_2D, view_fmt, g.level, 1, layer, 1, [2, 3, 4, 5], false) else { continue };
                        let area = vk::Rect2D { offset: vk::Offset2D { x: x as i32, y: y as i32 }, extent: vk::Extent2D { width: w, height: h } };
                        let load = if channels == 0xF { vk::AttachmentLoadOp::CLEAR } else { vk::AttachmentLoadOp::LOAD };
                        self.rec.cmd(move |d, cb| {
                            let a = [vk::RenderingAttachmentInfo::default()
                                .image_view(view)
                                .image_layout(vk::ImageLayout::GENERAL)
                                .load_op(load)
                                .store_op(vk::AttachmentStoreOp::STORE)
                                .clear_value(v)];
                            d.device.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&a));
                        });
                        if channels != 0xF {
                            let into = masked_clear::Into { colors: vec![view_fmt], depth: vk::Format::UNDEFINED, samples };
                            let part = masked_clear::Part::Color { target: 0, channels, kind: format::kind(t.format) };
                            self.masked_clear(&into, part, masked_clear::Value::Color(p.color), area);
                        }
                        self.rec.cmd(move |d, cb| d.device.cmd_end_rendering(cb));
                    }
                } else {
                    // The raw words of the float / int / uint value.
                    let v = vk::ClearColorValue { uint32: p.color };
                    self.rec.cmd(move |d, cb| d.device.cmd_clear_color_image(cb, image, vk::ImageLayout::GENERAL, &v, &[range]));
                }
            }
            _ => {}
        }
        self.barrier();
    }

    /// nvnCommandBufferDownsample: a multisample texture averaged into a single-sample one, as a pass that draws nothing
    /// and resolves at its end. Through views in the textures' own formats: the images may be shared with another format
    /// (format::alias_compatible), which vkCmdResolveImage does not allow for.
    unsafe fn resolve(&mut self, p: &crate::nvn::cmd::DownsampleParams) {
        let (Some((st_, sd, _, sat)), Some((dt, dd, _, dat))) = (self.tex_ref(&p.src), self.tex_ref(&p.dst)) else { return };
        let level_of = |img: &texture::Image, r: &TexRef, at: (u32, u32)| {
            let level = r.level as u32 + at.0;
            (level, r.layer as u32 + at.1, ((img.extent.width >> level).max(1), (img.extent.height >> level).max(1)))
        };
        let (simg, dimg) = (&self.tex.images[&sd], &self.tex.images[&dd]);
        let (slevel, slayer, sext) = level_of(simg, &p.src, sat);
        let (dlevel, dlayer, dext) = level_of(dimg, &p.dst, dat);
        let (ssamples, dsamples) = (simg.samples, dimg.samples);
        let (sfmt, dfmt) = (
            texture::device_format(&self.dev, st_.format).unwrap_or(simg.format),
            texture::device_format(&self.dev, dt.format).unwrap_or(dimg.format),
        );
        if ssamples == vk::SampleCountFlags::TYPE_1 || dsamples != vk::SampleCountFlags::TYPE_1 {
            self.warn("Downsample that is not from a multisample to a single-sample texture (skipped)");
            return;
        }
        if sfmt != dfmt || sext != dext || format::is_depth(sfmt) || !matches!(format::kind(st_.format), format::Kind::Float) {
            self.warn(format!("Downsample from {sfmt:?} {sext:?} to {dfmt:?} {dext:?} is not implemented"));
            return;
        }
        let view = |dev: &Dev, img: &mut texture::Image, level, layer| {
            Textures::view(dev, img, vk::ImageViewType::TYPE_2D, sfmt, level, 1, layer, 1, [2, 3, 4, 5], false)
        };
        let Some(sv) = view(&self.dev, self.tex.images.get_mut(&sd).unwrap(), slevel, slayer) else { return };
        let dimg = self.tex.images.get_mut(&dd).unwrap();
        let Some(dv) = view(&self.dev, dimg, dlevel, dlayer) else { return };
        dimg.mark_gpu_write();
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: sext.0, height: sext.1 } };
        self.rec.cmd(move |d, cb| {
            let a = [vk::RenderingAttachmentInfo::default()
                .image_view(sv)
                .image_layout(vk::ImageLayout::GENERAL)
                .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                .resolve_image_view(dv)
                .resolve_image_layout(vk::ImageLayout::GENERAL)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)];
            d.device.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&a));
            d.device.cmd_end_rendering(cb);
        });
    }
}
