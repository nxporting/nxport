// engine::module::ModuleSystem: its per-frame module calc ("ModuleSystem::moduleCalc_", a job on the game's threads),
// which runs the frame's steps and ends with the last; and its modules, the game's systems, each of which names itself
// for the developers' tools through methods retail games still have.

// Hooks: moduleCalc_'s last step (a tail call) now goes through last_step, which runs it and then the work queued for
// the game's threads (game_thread), as a module's update at the end of the frame's calc. The debug views of the modules
// that have one (ModulesAt::draws) are drawn in the model scenes' drawDebug, no longer in the translucent step: their
// drawing tests depth, and that step has no depth buffer bound.

use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::guest::memory::{read_u32, read_u64, readable, readable_exec};
use crate::profile::given::{in_main, Given};

static STEP: AtomicUsize = AtomicUsize::new(0);

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    const B: u32 = 0x1400_0000;
    let b = |from: usize, to: usize| B | ((to as i64 - from as i64) >> 2) as u32 & 0x03ff_ffff;
    STEP.store(base + at.step, Ordering::Relaxed);
    let hook = crate::hle!(last_step(_, _));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, at.last_step_call, &[b(at.last_step_call, at.step)], vec![B], 0, hook) {
        println!("[!] ModuleSystem: main+{:#x}: {e}", at.last_step_call);
    }
}

/// `draw_call`: the call of a module's translucent drawing in the ModuleSystem's step for it (main + offset).
#[cfg(nx_runtime)]
pub unsafe fn install_draws(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, draw_call: usize, world_layer: fn(&str) -> bool) {
    // `blr x8` (x0: the module, x1: where the RenderInfo's address is).
    let hook = crate::hle!(draw_module(_, _));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, draw_call, &[0xd63f_0100], vec![0x9400_0000], 0, hook) {
        println!("[!] ModuleSystem: main+{draw_call:#x}: {e}");
        return;
    }
    WORLD_LAYER.give(world_layer);
    crate::profile::libs::gsys::model_scene::add_debug_drawer(crate::profile::libs::gsys::model_scene::Drawer { wants: any_debug_view, draw: draw_debug_views, last: false });
}

/// Whether a layer is the world's.
static WORLD_LAYER: Given<fn(&str) -> bool> = Given::new();

/// The modules whose debug view is on.
static DEBUG_VIEWS: Mutex<Vec<Module>> = Mutex::new(Vec::new());

fn any_debug_view(layer: &str) -> bool {
    !DEBUG_VIEWS.lock().unwrap().is_empty() && WORLD_LAYER.get().is_some_and(|world| world(layer))
}

/// The translucent step's drawing of one module, but for those drawn in drawDebug.
#[cfg(nx_runtime)]
unsafe extern "C" fn draw_module(module: u64, info: u64) {
    let Some(at) = MODULES_AT.get() else { return };
    // Read plainly, for every module in every frame: the code replaced has just read both.
    let methods = *(module as *const u64);
    if at.draws.iter().all(|d| in_main(d.0) != methods) {
        crate::guest::call(*((methods + at.draw) as *const u64) as usize, &[module, info]);
    }
}

/// The debug views that are on.
unsafe fn draw_debug_views(d: &crate::profile::libs::gsys::model_scene::DebugDraw) {
    let Some(at) = MODULES_AT.get() else { return };
    let on = DEBUG_VIEWS.lock().unwrap().clone();
    for module in on {
        if let Some(draw) = module.method(at.draw) {
            // It takes the place of the RenderInfo's address.
            crate::guest::call(draw, &[module.0, std::ptr::from_ref(&d.info) as u64]);
        }
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn last_step(system: u64, last: u64) -> u64 {
    let r = crate::guest::call(STEP.load(Ordering::Relaxed), &[system, last]);
    crate::profile::game_thread::run_pending_and_between();
    r
}

/// The game's ModuleSystem.
#[derive(Clone, Copy)]
pub struct ModuleSystem(u64);

/// One of its modules.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Module(pub u64);

impl ModuleSystem {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(MODULES_AT.get()?.instance)).filter(|&m| m != 0).map(Self)
    }

    /// Its modules, in the order it runs them.
    pub fn modules(&self) -> Vec<Module> {
        let Some(at) = MODULES_AT.get() else { return Vec::new() };
        let (Some(count), Some(first)) = (read_u32(self.0 + at.count), read_u64(self.0 + at.modules)) else { return Vec::new() };
        (0..count as u64).map_while(|i| read_u64(first + 8 * i)).filter(|&m| m != 0).map(Module).collect()
    }
}

impl Module {
    /// Its class, as the place of the class's method table in main.
    pub fn class(&self) -> Option<usize> {
        Some(read_u64(self.0)?.checked_sub(in_main(0))? as usize)
    }

    fn method(&self, offset: u64) -> Option<usize> {
        read_u64(read_u64(self.0)? + offset).map(|f| f as usize).filter(|&f| readable_exec(f))
    }

    /// # Safety
    /// A live module, on one of the game's threads.
    unsafe fn text(&self, method: u64) -> String {
        let text = self.method(method).map_or(0, |f| crate::guest::call(f, &[self.0]));
        if text == 0 {
            return String::new();
        }
        // The method returns a string of the game's own (UTF-8).
        CStr::from_ptr(text as *const c_char).to_string_lossy().into_owned()
    }

    /// Its name.
    /// # Safety
    /// A live module, on one of the game's threads (as the others here).
    pub unsafe fn name(&self) -> String {
        MODULES_AT.get().map_or(String::new(), |at| self.text(at.name))
    }

    /// The name the tools show it by.
    pub unsafe fn shown_name(&self) -> String {
        MODULES_AT.get().map_or(String::new(), |at| self.text(at.shown_name))
    }

    /// What the tools are told of it: "Icon=...,Order=880", or an icon alone.
    pub unsafe fn meta(&self) -> String {
        MODULES_AT.get().map_or(String::new(), |at| self.text(at.meta))
    }

    /// Its colour in the tools (red, green, blue, alpha from the highest byte).
    pub unsafe fn color(&self) -> Option<u32> {
        self.method(MODULES_AT.get()?.color).map(|f| crate::guest::call(f, &[self.0]) as u32)
    }

    fn flags(&self) -> Option<&AtomicU32> {
        let at = self.0 + MODULES_AT.get()?.flags;
        // SAFETY: the module's own flags, which the game too changes atomically.
        readable(at, 4).then(|| unsafe { &*(at as *const AtomicU32) })
    }

    /// The flag that has it draw its debug view in the world, where its class still has one.
    fn draws_bit(&self) -> Option<u32> {
        let class = self.class()?;
        MODULES_AT.get()?.draws.iter().find(|d| d.0 == class).map(|d| 1 << d.1)
    }

    /// Whether it draws its debug view (None: it has none).
    pub fn draws(&self) -> Option<bool> {
        Some(self.flags()?.load(Ordering::Relaxed) & self.draws_bit()? != 0)
    }

    /// Has it draw its debug view, or no more.
    pub fn set_draws(&self, on: bool) {
        if let (Some(flags), Some(bit)) = (self.flags(), self.draws_bit()) {
            let mut views = DEBUG_VIEWS.lock().unwrap();
            views.retain(|m| m != self);
            if on {
                flags.fetch_or(bit, Ordering::Relaxed);
                views.push(*self);
            } else {
                flags.fetch_and(!bit, Ordering::Relaxed);
            }
        }
    }
}

/// Where a version keeps the ModuleSystem's modules: the static it is in (main + offset), its count and array of them;
/// the methods of a module's class (byte offsets in its method table); a module's flags, and the classes that still have
/// a debug view, each with the bit that shows it.
pub struct ModulesAt {
    pub instance: usize,
    pub count: u64,
    pub modules: u64,
    pub name: u64,
    pub shown_name: u64,
    pub meta: u64,
    pub color: u64,
    pub draw: u64,
    pub flags: u64,
    pub draws: &'static [(usize, u32)],
}

pub static MODULES_AT: Given<ModulesAt> = Given::new();

/// Where a version keeps it (main + offset).
pub struct At {
    /// A step of the frame's calc (system, is the last), and moduleCalc_'s tail call of the last step.
    pub step: usize,
    pub last_step_call: usize,
}
