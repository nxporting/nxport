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
    #[cfg(target_os = "macos")]
    crate::host::display::window_shape(w as f64 / h as f64);
    // The share of the picture shown.
    let mut shown = [1.0f32, 1.0];
    let shape = crate::profile::presented_aspect();
    if let Some([x, y, aw, ah]) = crate::host::workspace::picture_area() {
        // As in the window (present.rs): over the workspace's Game window, or fitted into it with bars.
        let [aw, ah] = [aw * tw, ah * th];
        let picture = shape.map_or(tw / th, |a| a as f32);
        let mut fit = [1.0f32, 1.0];
        if crate::profile::renders_screen_shape() {
            shown = crate::host::workspace::cover(aw / ah, picture);
        } else {
            fit = crate::host::workspace::cover(picture, aw / ah);
        }
        let [sx, sy] = fit;
        crate::host::workspace::set_picture_fit([(1.0 - sx) / 2.0, (1.0 - sy) / 2.0, sx, sy]);
        let [x, y, w, h] = [x * tw + aw * (1.0 - sx) / 2.0, y * th + ah * (1.0 - sy) / 2.0, aw * sx, ah * sy].map(f64::from);
        enc.setViewport(MTLViewport { originX: x, originY: y, width: w, height: h, znear: 0.0, zfar: 1.0 });
    }
    enc.setRenderPipelineState(&g.blit);
    let uv: [f32; 4] = if crate::nvn::api::window_origin_mode() == 0 { [0.0, 1.0, 1.0, -1.0] } else { [0.0, 0.0, 1.0, 1.0] };
    let [sx, sy] = shown;
    let uv = [uv[0] + uv[2] * (1.0 - sx) / 2.0, uv[1] + uv[3] * (1.0 - sy) / 2.0, uv[2] * sx, uv[3] * sy];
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
