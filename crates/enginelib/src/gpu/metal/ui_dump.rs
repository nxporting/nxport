// --dump-overlay: in a run without a window, the presented picture as the window would show it, with the overlays and the
// workspace over it, for --dump-frame. Drawn at every present: Dear ImGui lays its windows out over several frames.

use super::*;

/// The picture `src` and what the overlay draws over it, in the window's row order.
pub(super) fn draw(g: &Gfx, src: &Tex) -> Option<Tex> {
    if !crate::settings::get().dump.dump_overlay || !crate::host::display::headless() {
        return None;
    }
    let (w, h) = (src.width(), src.height());
    let d = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::BGRA8Unorm, w, h, false) };
    d.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    d.setStorageMode(MTLStorageMode::Shared);
    let target = g.device.newTextureWithDescriptor(&d)?;
    let pass = MTLRenderPassDescriptor::renderPassDescriptor();
    let att = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
    att.setTexture(Some(&target));
    att.setLoadAction(MTLLoadAction::Clear);
    att.setClearColor(MTLClearColor { red: 0.1, green: 0.1, blue: 0.1, alpha: 1.0 });
    att.setStoreAction(MTLStoreAction::Store);
    let cb = g.queue.commandBuffer()?;
    let enc = cb.renderCommandEncoderWithDescriptor(&pass)?;
    let (tw, th) = (w as f32, h as f32);
    if let Some([x, y, aw, ah]) = crate::host::workspace::picture_area() {
        // Fitted into the workspace's Game window with bars.
        let [aw, ah] = [aw * tw, ah * th];
        let [sx, sy] = crate::host::workspace::cover(tw / th, aw / ah);
        crate::host::workspace::set_picture_fit([(1.0 - sx) / 2.0, (1.0 - sy) / 2.0, sx, sy]);
        let [x, y, w, h] = [x * tw + aw * (1.0 - sx) / 2.0, y * th + ah * (1.0 - sy) / 2.0, aw * sx, ah * sy].map(f64::from);
        enc.setViewport(MTLViewport { originX: x, originY: y, width: w, height: h, znear: 0.0, zfar: 1.0 });
    }
    enc.setRenderPipelineState(&g.blit);
    let uv: [f32; 4] = if crate::nvn::api::window_origin_mode() == 0 { [0.0, 1.0, 1.0, -1.0] } else { [0.0, 0.0, 1.0, 1.0] };
    unsafe {
        enc.setFragmentTexture_atIndex(Some(src), 0);
        enc.setFragmentBytes_length_atIndex(std::ptr::NonNull::from(&uv).cast(), 16, 0);
        enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
    }
    enc.endEncoding();
    crate::host::overlay::render(&g.device, &cb, &target);
    cb.commit();
    Some(target)
}
