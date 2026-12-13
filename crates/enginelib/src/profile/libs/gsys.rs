// gsys::ModelScene and gsys::ModelSceneEnv: a model scene, its environment, and the env sets the environment can switch
// between, each a named combination of environment parameter files; and the game's model-scene slots, one scene each
// (slot 0 the field, slot 1 the UI), whose class the binary does not name. gsys draws every 3D layer's model scene in render
// steps; in the DebugInfo step (after the scene's lighting, sky and translucent passes) it calls ModelScene::drawDebug,
// whose body retail leaves empty.

use std::sync::Mutex;

use crate::guest::memory::{read_cstr, read_u32, read_u64};
use crate::profile::given::{in_main, Given};

/// A gsys::ModelScene.
#[derive(Clone, Copy)]
pub struct ModelScene(pub u64);

/// A gsys::ModelSceneEnv.
#[derive(Clone, Copy)]
pub struct ModelSceneEnv(pub u64);

/// The game's model-scene slots.
#[derive(Clone, Copy)]
pub struct SceneSlots(u64);

impl SceneSlots {
    /// The game's, from the static it keeps them in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.scene_slots)).filter(|&o| o != 0).map(Self)
    }

    // Members.

    /// The live scenes, with their slot indices (empty slots skipped).
    pub fn scenes(&self) -> Vec<(u64, ModelScene)> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(count), Some(slots)) = (read_u32(self.0 + at.slot_count), read_u64(self.0 + at.slot_array)) else {
            return Vec::new();
        };
        (0..count.min(64) as u64)
            .filter_map(|i| read_u64(slots + i * at.slot_stride).filter(|&s| s != 0).map(|s| (i, ModelScene(s))))
            .collect()
    }
}

impl ModelScene {
    // Members.

    /// Its environment, which it embeds.
    pub fn env(&self) -> Option<ModelSceneEnv> {
        Some(ModelSceneEnv(self.0 + AT.get()?.scene_env))
    }

    /// Its agl::env::EnvObjMgr, which it embeds.
    pub fn env_obj_mgr(&self) -> Option<super::agl::EnvObjMgr> {
        Some(super::agl::EnvObjMgr(self.0 + AT.get()?.scene_env_obj_mgr))
    }
}

impl ModelSceneEnv {
    // Members.

    /// Its first data set unit.
    fn unit0(&self) -> Option<u64> {
        let at = AT.get()?;
        let units = read_u64(self.0 + at.env_units)?;
        (read_u32(self.0 + at.env_unit_count)? != 0 && units != 0).then_some(units)
    }

    /// The env set it is switched to.
    pub fn active_env_set(&self) -> Option<u32> {
        read_u32(self.unit0()? + AT.get()?.unit_active_set)
    }

    /// The names of its first data set unit's env sets, by index (empty slots skipped, indices kept).
    pub fn env_sets(&self) -> Vec<(u32, String)> {
        let (Some(at), Some(unit)) = (AT.get(), self.unit0()) else { return Vec::new() };
        let (Some(count), Some(sets)) = (read_u32(unit + at.unit_set_count), read_u64(unit + at.unit_sets)) else {
            return Vec::new();
        };
        (0..count.min(256))
            .filter_map(|i| {
                let set = sets + i as u64 * at.set_size;
                Some((i, read_u64(set + at.set_name).and_then(|p| read_cstr(p, 128))?))
            })
            .collect()
    }

    // Methods.

    /// Switches it to its env set `index`, at once (unit 0, the scene's own data set). On the game's main thread.
    pub fn apply_env_set(&self, index: u32) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's own switch, of a live scene's environment.
        unsafe { crate::guest::call(in_main(at.apply_env_set) as usize, &[self.0, index as u64, 1, 0]) };
    }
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

// Hooks: ModelScene::drawDebug now binds the view's default frame buffer and runs the debug drawers added with
// add_debug_drawer.

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: At) {
    let site = addrs.draw_debug;
    AT.give(addrs);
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
    let Some(a) = AT.get() else { return };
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
    crate::guest::call(bind as usize, &[fb, ctx]);
    crate::guest::call(in_main(a.viewport_apply) as usize, &[viewport, ctx, fb]);
    let draw = DebugDraw { ctx, camera, projection };
    for d in wanted {
        (d.draw)(&draw);
    }
    // The final image step samples the buffer.
    crate::guest::call(in_main(a.barrier_targets) as usize, &[fb, ctx]);
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The model-scene slots: the static pointer to their owner, and its slot table (count, array, stride; the slot's
    /// scene first).
    pub scene_slots: usize,
    pub slot_count: u64,
    pub slot_array: u64,
    pub slot_stride: u64,
    /// gsys::ModelScene embeds its agl::env::EnvObjMgr here.
    pub scene_env_obj_mgr: u64,
    /// ModelSceneEnv's switch to one of its env sets: (env, set, flags, unit).
    pub apply_env_set: usize,
    /// gsys::ModelScene embeds its ModelSceneEnv here.
    pub scene_env: u64,
    /// ModelSceneEnv: its data set units (count, array).
    pub env_unit_count: u64,
    pub env_units: u64,
    /// A unit's env sets (count, array of set_size-byte entries, each named by a string pointer at set_name).
    pub unit_set_count: u64,
    pub unit_sets: u64,
    pub set_size: u64,
    pub set_name: u64,
    /// A unit's active env set (written by the switch).
    pub unit_active_set: u64,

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
    /// gsys::ModelScene::drawDebug(scene, RenderInfo*, view).
    pub draw_debug: usize,
    /// sead::Viewport::apply(viewport, DrawContext*, frame buffer).
    pub viewport_apply: usize,
    /// The barrier after rendering into a frame buffer's targets: (frame buffer, DrawContext*).
    pub barrier_targets: usize,
}

pub static AT: Given<At> = Given::new();

fn l() -> &'static At {
    AT.get().expect("gsys: not given")
}
