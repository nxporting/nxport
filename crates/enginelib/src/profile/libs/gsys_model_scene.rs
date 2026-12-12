// gsys::ModelScene::drawDebug. gsys draws every 3D layer's model scene in render steps; in the DebugInfo step (after the
// scene's lighting, sky and translucent passes) it calls drawDebug, whose body retail builds leave empty. In development
// builds it bound the view's default frame buffer and ran the scene's debug drawers; that body is here again, and a
// drawer is added with add_debug_drawer.

use std::sync::Mutex;

use crate::editor::{read_cstr, read_u32, read_u64};

/// Where a version of the libraries keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// agl::lyr::RenderInfo fields.
    pub info_layer: u64,
    pub info_camera: u64,
    pub info_projection: u64,
    pub info_viewport: u64,
    pub info_draw_context: u64,
    /// agl::lyr::Layer: pointer to its name.
    pub layer_name: u64,
    /// gsys::ModelScene: its views' render contexts (count, array of render_context_size-byte contexts).
    pub scene_render_context_count: u64,
    pub scene_render_contexts: u64,
    pub render_context_size: u64,
    /// gsys::ModelRenderContext: whether it is enabled (byte), its default frame buffer (an agl::RenderBuffer).
    pub context_enabled: u64,
    pub context_frame_buffer: u64,
    /// agl::RenderBuffer's virtual bind(DrawContext*).
    pub render_buffer_bind: u64,
    /// drawDebug's body in retail, and the branch it is replaced with.
    pub ret: u32,
    pub b: u32,
}

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// gsys::ModelScene::drawDebug(scene, RenderInfo*, view).
    pub draw_debug: usize,
    /// sead::Viewport::apply(viewport, DrawContext*, frame buffer).
    pub viewport_apply: usize,
    /// The barrier after rendering into a frame buffer's targets: (frame buffer, DrawContext*).
    pub barrier_targets: usize,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();
static ADDRS: std::sync::OnceLock<Addrs> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

fn l() -> &'static Layout {
    LAYOUT.get().expect("gsys_model_scene: no layout given")
}

/// What a debug drawer draws with: the layer's draw context, camera (a sead::LookAtCamera) and projection.
pub struct DebugDraw {
    pub ctx: u64,
    pub camera: u64,
    pub projection: u64,
}

/// A debug drawer: whether it has something to draw in the layer named so, and its drawing.
pub struct Drawer {
    pub wants: fn(&str) -> bool,
    pub draw: unsafe fn(&DebugDraw),
}

static DRAWERS: Mutex<Vec<Drawer>> = Mutex::new(Vec::new());

/// Adds a debug drawer to every model scene's drawDebug.
pub fn add_debug_drawer(drawer: Drawer) {
    DRAWERS.lock().unwrap().push(drawer);
}

/// Fills in gsys::ModelScene::drawDebug.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    let site = addrs.draw_debug;
    let _ = ADDRS.set(addrs);
    let hook = crate::hle!(draw_debug(_, _, _));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &[l().ret], vec![l().b], 0, hook) {
        println!("[!] gsys::ModelScene::drawDebug: main+{site:#x}: {e}");
    }
}

/// gsys::ModelScene::drawDebug(scene, RenderInfo*, view): binds the view's frame buffer as
/// gsys::ModelRenderContext::bindDefaultFrameBuffer does (the buffer's bind, then the step's viewport), runs the drawers
/// that have something for this layer, and leaves the buffer ready for the steps that sample it.
pub unsafe extern "C" fn draw_debug(scene: u64, info: u64, view: u32) {
    let drawers = DRAWERS.lock().unwrap();
    let Some(a) = ADDRS.get() else { return };
    let layer = read_u64(info + l().info_layer).unwrap_or(0);
    let Some(name) = read_u64(layer + l().layer_name).and_then(|p| read_cstr(p, 32)) else { return };
    let wanted: Vec<&Drawer> = drawers.iter().filter(|d| (d.wants)(&name)).collect();
    if wanted.is_empty() {
        return;
    }
    let (Some(ctx), Some(camera), Some(projection), Some(viewport)) = (
        read_u64(info + l().info_draw_context),
        read_u64(info + l().info_camera),
        read_u64(info + l().info_projection),
        read_u64(info + l().info_viewport),
    ) else {
        return;
    };
    if ctx == 0 || camera == 0 || projection == 0 || viewport == 0 {
        return;
    }
    if view >= read_u32(scene + l().scene_render_context_count).unwrap_or(0) {
        return;
    }
    let Some(contexts) = read_u64(scene + l().scene_render_contexts) else { return };
    let context = contexts + view as u64 * l().render_context_size;
    if read_u32(context + l().context_enabled).unwrap_or(0) & 0xff == 0 {
        return;
    }
    let Some(fb) = read_u64(context + l().context_frame_buffer).filter(|&b| b != 0) else { return };
    let Some(bind) = read_u64(fb).and_then(|vt| read_u64(vt + l().render_buffer_bind)) else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    crate::guest::call(bind as usize, &[fb, ctx]);
    crate::guest::call(base + a.viewport_apply, &[viewport, ctx, fb]);
    let draw = DebugDraw { ctx, camera, projection };
    for d in wanted {
        (d.draw)(&draw);
    }
    // The final image step samples the buffer.
    crate::guest::call(base + a.barrier_targets, &[fb, ctx]);
}
