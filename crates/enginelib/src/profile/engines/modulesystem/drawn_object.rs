// What is drawn named to the GPU backend (Cmd::Object), while the editor looks for what is seen at a place: a model by its
// unit. A model drawn once is one object's; one drawn many times at once (fences, lamps, rocks) is every copy's.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::editor::{read_u32, read_u64, readable_exec};

/// Where the game's are (main + offset).
pub struct Addrs {
    /// Where the vtables of what is drawn have draw, and those methods: a model's, and that of what draws a model many
    /// times at once (or the ground).
    pub model: (usize, usize),
    pub copies: (usize, usize),
    /// A model's vtable.
    pub model_class: usize,
}

/// What is drawn and is no model (the ground).
pub const GROUND: u64 = 1;

/// A drawn model's unit. A draw context's command buffer, and NVN's of that.
const DRAWN_UNIT: u64 = 0x8;
const CONTEXT_BUFFER: u64 = 0x20;
const BUFFER_NVN: u64 = 0xb8;
/// A PreActor's model slot, that's model where it is loaded.
const PRE_ACTOR_SLOT: u64 = 0x28;
const SLOT_MODEL: u64 = 0x8;
const SLOT_FLAGS: u64 = 0x3c;
const SLOT_LOADED: u32 = 1 << 17;
/// An actor's components, the one with its model, that's method (vtable offset) for it, and a model's unit.
const ACTOR_COMPONENTS: u64 = 0x228;
const MODEL_COMPONENT: u64 = 0x8;
const METHOD_MODEL: u64 = 0xe8;
const MODEL_UNIT: u64 = 0x258;

/// The game's methods and ours in their place, and where they are.
struct Methods {
    model: [usize; 3],
    copies: [usize; 3],
}

static METHODS: OnceLock<Methods> = OnceLock::new();
static MODEL_DRAW: AtomicUsize = AtomicUsize::new(0);
static COPIES_DRAW: AtomicUsize = AtomicUsize::new(0);
static MODEL_CLASS: AtomicUsize = AtomicUsize::new(0);
/// The models seen drawn many times at once: their draws are of every copy.
static COPIED: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

/// Whether a model has been seen drawn many times at once.
pub fn copied(unit: u64) -> bool {
    COPIED.lock().unwrap().as_ref().is_some_and(|c| c.contains(&unit))
}

pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, a: Addrs) {
    for (slot, method) in [a.model, a.copies] {
        if std::ptr::read((base + slot) as *const usize) != base + method {
            println!("[!] Editor: main+{slot:#x} is not a draw method: nothing can be clicked on");
            return;
        }
    }
    MODEL_DRAW.store(base + a.model.1, Ordering::Relaxed);
    COPIES_DRAW.store(base + a.copies.1, Ordering::Relaxed);
    MODEL_CLASS.store(base + a.model_class, Ordering::Relaxed);
    let _ = METHODS.set(Methods {
        model: [base + a.model.0, base + a.model.1, mem_space.make_hle_trampoline(crate::hle!(draw_model(_, _, _, _))) as usize],
        copies: [base + a.copies.0, base + a.copies.1, mem_space.make_hle_trampoline(crate::hle!(draw_copies(_, _, _, _))) as usize],
    });
}

/// Whether what is drawn is named from now on.
pub fn name(on: bool) {
    let Some(m) = METHODS.get() else { return };
    for [slot, own, named] in [m.model, m.copies] {
        // SAFETY: a vtable's slot for a method, either of which does what it is called for.
        unsafe { (*(slot as *const AtomicUsize)).store(if on { named } else { own }, Ordering::Release) };
    }
}

unsafe extern "C" fn draw_model(drawn: u64, context: u64, shape: u64, flags: u64) -> u64 {
    let unit = read_u64(drawn + DRAWN_UNIT).unwrap_or(0);
    draw(unit, MODEL_DRAW.load(Ordering::Relaxed), [drawn, context, shape, flags])
}

unsafe extern "C" fn draw_copies(drawn: u64, context: u64, shape: u64, flags: u64) -> u64 {
    let model = read_u64(drawn + DRAWN_UNIT).filter(|&m| read_u64(m) == Some(MODEL_CLASS.load(Ordering::Relaxed) as u64));
    if let Some(m) = model {
        COPIED.lock().unwrap().get_or_insert_with(HashSet::new).insert(m);
    }
    draw(model.unwrap_or(GROUND), COPIES_DRAW.load(Ordering::Relaxed), [drawn, context, shape, flags])
}

unsafe fn draw(object: u64, method: usize, args: [u64; 4]) -> u64 {
    let buffer = read_u64(args[1] + CONTEXT_BUFFER).and_then(|w| read_u64(w + BUFFER_NVN)).unwrap_or(0) as usize;
    crate::nvn::api::record_object(buffer, object);
    let done = crate::guest::call(method, &args);
    crate::nvn::api::record_object(buffer, 0);
    done
}

/// The units a PreActor and its actor, if any, are drawn with. On the game's thread.
pub fn units(pre_actor: u64) -> impl Iterator<Item = u64> {
    let some = |a: u64| read_u64(a).filter(|&v| v != 0);
    let stand_in = move || {
        let slot = some(pre_actor + PRE_ACTOR_SLOT)?;
        (read_u32(slot + SLOT_FLAGS)? & SLOT_LOADED != 0).then(|| some(some(slot + SLOT_MODEL)?))?
    };
    let own = move || {
        let component = some(some(super::pre_actor::actor(pre_actor)? + ACTOR_COMPONENTS)? + MODEL_COMPONENT)?;
        let method = some(some(component)? + METHOD_MODEL).filter(|&m| readable_exec(m as usize))?;
        // SAFETY: a live actor's component, its own method.
        let model = unsafe { crate::guest::call(method as usize, &[component]) };
        (model != 0).then(|| some(model + MODEL_UNIT))?
    };
    [stand_in(), own()].into_iter().flatten()
}
