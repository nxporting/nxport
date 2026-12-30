// gsys::ModelScene and gsys::ModelSceneEnv: a model scene, its environment, and the env sets the environment can switch
// between, each a named combination of environment parameter files; and the game's model-scene slots, one scene each
// (slot 0 the field, slot 1 the UI), whose class the binary does not name. gsys draws every 3D layer's model scene in render
// steps; in the DebugInfo step (after the scene's lighting, sky and translucent passes) it calls ModelScene::drawDebug,
// whose body retail leaves empty.

use std::sync::Mutex;

use crate::guest::memory::{read_cstr, read_u32, read_u64};
use crate::profile::given::{in_main, Given};

/// A gsys::ModelScene.
#[derive(Clone, Copy, PartialEq)]
pub struct ModelScene(pub u64);

/// A gsys::Model.
#[derive(Clone, Copy)]
pub struct Model(pub u64);

/// Where a version keeps a model's members: its world matrix (3x4 by rows), its dirty flags (bit 0: the matrix), the
/// requests its scene's model job takes it up for (`update_request`), and what an update does (`update_world`: its
/// units' world matrices).
pub struct ModelAt {
    pub matrix: u64,
    pub dirty: u64,
    pub requests: u64,
    pub update_request: u8,
    pub update: u64,
    pub update_world: u8,
}

pub static MODEL_AT: Given<ModelAt> = Given::new();

impl Model {
    /// Puts the model at `matrix` and asks the model job to update its units' world matrices, as gsys::Model::
    /// requestUpdate does (inlined in the game's code). The job takes requests while a pause holds the scene. On the
    /// game's thread.
    pub fn request_update(&self, matrix: &[f32; 12]) -> Option<()> {
        use crate::guest::memory::{read_u8, write_u32, write_u8};
        let a = MODEL_AT.get()?;
        for (k, v) in matrix.iter().enumerate() {
            write_u32(self.0 + a.matrix + 4 * k as u64, v.to_bits());
        }
        write_u8(self.0 + a.dirty, read_u8(self.0 + a.dirty)? | 1);
        write_u8(self.0 + a.update, a.update_world);
        write_u8(self.0 + a.requests, read_u8(self.0 + a.requests)? | a.update_request);
        Some(())
    }
}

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

    /// The size of view `view`'s default frame buffer (the size the scene is rendered at), while that view is enabled.
    pub fn frame_buffer_size(&self, view: u32) -> Option<(u32, u32)> {
        let at = AT.get()?;
        if view >= read_u32(self.0 + at.scene_render_context_count)? {
            return None;
        }
        let context = read_u64(self.0 + at.scene_render_contexts)? + view as u64 * at.render_context_size;
        if read_u32(context + at.context_enabled)? & 0xff == 0 {
            return None;
        }
        let fb = read_u64(context + at.context_frame_buffer).filter(|&b| b != 0)?;
        let area = at.render_buffer_area?;
        let f = |o: u64| read_u32(fb + area + o).map(f32::from_bits);
        let (w, h) = (f(8)? - f(0)?, f(12)? - f(4)?);
        (w >= 1.0 && h >= 1.0).then_some((w as u32, h as u32))
    }

    /// Its environment, which it embeds.
    pub fn env(&self) -> Option<ModelSceneEnv> {
        Some(ModelSceneEnv(self.0 + AT.get()?.scene_env))
    }

    /// Its agl::env::EnvObjMgr, which it embeds.
    pub fn env_obj_mgr(&self) -> Option<crate::profile::libs::agl::utl::parameter::EnvObjMgr> {
        Some(crate::profile::libs::agl::utl::parameter::EnvObjMgr(self.0 + AT.get()?.scene_env_obj_mgr))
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
    /// The step's agl::lyr::RenderInfo, which holds the others.
    pub info: u64,
    pub ctx: u64,
    pub camera: u64,
    pub projection: u64,
}

/// The world's layer (others: the inventory's 3D models, ...), and the members a debug drawer reads.
pub struct LayerAt {
    pub world_layer: &'static str,
    /// sead::LookAtCamera: its view matrix (3x4 by rows) and position.
    pub camera_matrix: u64,
    pub camera_position: u64,
    /// sead::Projection: its matrix (4x4), kept up to date by the game before the layer draws.
    pub projection_matrix: u64,
}

pub static LAYER_AT: Given<LayerAt> = Given::new();

/// Whether `layer` is the world's.
pub fn is_world_layer(layer: &str) -> bool {
    LAYER_AT.get().is_some_and(|a| layer == a.world_layer)
}

impl DebugDraw {
    /// The camera's view (3x4 by rows), the projection (4x4) and where the camera is.
    ///
    /// # Safety
    /// While the layer draws.
    pub unsafe fn view(&self) -> Option<(*const [f32; 12], *const [f32; 16], [f32; 3])> {
        let a = LAYER_AT.get()?;
        Some((
            (self.camera + a.camera_matrix) as *const [f32; 12],
            (self.projection + a.projection_matrix) as *const [f32; 16],
            *((self.camera + a.camera_position) as *const [f32; 3]),
        ))
    }
}

/// A debug drawer: whether it has something to draw in the layer named so, and its drawing.
pub struct Drawer {
    pub wants: fn(&str) -> bool,
    pub draw: unsafe fn(&DebugDraw),
    /// Drawn after those that are not, over their lines.
    pub last: bool,
}

static DRAWERS: Mutex<Vec<Drawer>> = Mutex::new(Vec::new());

/// Adds a debug drawer to every model scene's drawDebug.
pub fn add_debug_drawer(drawer: Drawer) {
    let mut drawers = DRAWERS.lock().unwrap();
    let at = if drawer.last { drawers.len() } else { drawers.iter().take_while(|d| !d.last).count() };
    drawers.insert(at, drawer);
}

// Hooks: ModelScene::drawDebug now binds the view's default frame buffer and runs the debug drawers added with
// add_debug_drawer. Where the render steps never call drawDebug, gsys::Layer3D's step delegate runs them after its
// DebugInfo step instead.

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: At) {
    let (site, delegate) = (addrs.draw_debug, addrs.step_delegate);
    AT.give(addrs);
    if let Some(d) = delegate {
        // The constructor's `adrp x8, method; add x8, x8, :lo12:method; str x8, [x19, #store]` becomes `mov x0, x19;
        // bl step_delegate_set; nop` (x0 is not used after it).
        let (adrp, add) = (0x9000_0008u32, 0x9100_0108u32);
        let page = |a: usize| ((a & !0xfff) as i64 - ((base + d.site) & !0xfff) as i64) >> 12;
        let p = page(base + d.method);
        let words = [
            adrp | ((p as u32 & 3) << 29) | (((p >> 2) as u32 & 0x7ffff) << 5),
            add | (((d.method & 0xfff) as u32) << 10),
            0xf900_0268 | (((d.store / 8) as u32) << 10),
        ];
        STEP_METHOD.store(base + d.method, std::sync::atomic::Ordering::Relaxed);
        OUR_STEP.store(mem_space.make_hle_trampoline(crate::hle!(layer_step(_, _))) as usize, std::sync::atomic::Ordering::Relaxed);
        let hook = crate::hle!(step_delegate_set(_));
        if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, d.site, &words, vec![0xaa13_03e0, 0x9400_0000, 0xd503_201f], 1, hook) {
            println!("[!] gsys::Layer3D step delegate: main+{:#x}: {e}", d.site);
        }
    }
    let Some(site) = site else { return };
    let hook = crate::hle!(draw_debug(_, _, _));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &[l().ret], vec![l().b], 0, hook) {
        println!("[!] gsys::ModelScene::drawDebug: main+{site:#x}: {e}");
    }
}

/// The game's step method of gsys::Layer3D's delegate, and ours (a trampoline to layer_step).
static STEP_METHOD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static OUR_STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Where the constructor stored the game's step method: ours in its place.
unsafe extern "C" fn step_delegate_set(layer: u64) {
    let Some(d) = AT.get().and_then(|a| a.step_delegate) else { return };
    let ours = OUR_STEP.load(std::sync::atomic::Ordering::Relaxed) as u64;
    let at = layer + d.store as u64;
    crate::guest::memory::write_u32(at, ours as u32);
    crate::guest::memory::write_u32(at + 4, (ours >> 32) as u32);
}

/// gsys::Layer3D's step (layer, RenderInfo*): the game's, then after the DebugInfo step the debug drawers, with the
/// layer's scene and view as drawDebug would have them.
unsafe extern "C" fn layer_step(layer: u64, info: u64) {
    crate::guest::call(STEP_METHOD.load(std::sync::atomic::Ordering::Relaxed), &[layer, info]);
    let Some(d) = AT.get().and_then(|a| a.step_delegate) else { return };
    if read_u32(info) != Some(d.debug_step) {
        return;
    }
    let Some(scene) = read_u64(layer + d.layer_scene).filter(|&s| s != 0) else { return };
    let view = read_u32(layer + d.layer_view).map_or(0, |v| v as u8 as i8 as i32 as u32);
    draw_debug(scene, info, view);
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
    let draw = DebugDraw { info, ctx, camera, projection };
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
    /// agl::RenderBuffer's virtual bind(DrawContext*), and where it keeps its physical area (left, top, right, bottom:
    /// f32 each, after its virtual size), where known.
    pub render_buffer_bind: u64,
    pub render_buffer_area: Option<u64>,
    /// drawDebug's body in retail, and the branch it is replaced with.
    pub ret: u32,
    pub b: u32,
    /// gsys::ModelScene::drawDebug(scene, RenderInfo*, view), where a version keeps its retail `ret` to replace; None
    /// where the render step never calls it (Splatoon 3 1.0.0: step 8 of gsys::Layer3D's dispatcher, main+0x366b154,
    /// jumps to a shared epilogue), so the debug drawers need another site there.
    pub draw_debug: Option<usize>,
    /// There: gsys::Layer3D's step delegate, where its constructor stores the step method.
    pub step_delegate: Option<StepDelegate>,
    /// sead::Viewport::apply(viewport, DrawContext*, frame buffer).
    pub viewport_apply: usize,
    /// The barrier after rendering into a frame buffer's targets: (frame buffer, DrawContext*).
    pub barrier_targets: usize,
}

pub static AT: Given<At> = Given::new();

fn l() -> &'static At {
    AT.get().expect("gsys: not given")
}

/// gsys::Layer3D's step delegate (sead::Delegate at layer + store - 0x10): the constructor's store of the step method
/// (main+`site`: adrp / add of main+`method`, then `str x8, [x19, #store]`), the step that is the DebugInfo one, and the
/// layer's scene and view (a signed byte).
#[derive(Clone, Copy)]
pub struct StepDelegate {
    pub site: usize,
    pub method: usize,
    pub store: usize,
    pub debug_step: u32,
    pub layer_scene: u64,
    pub layer_view: u64,
}

