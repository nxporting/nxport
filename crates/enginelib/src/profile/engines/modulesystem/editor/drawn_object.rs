// Drawn objects: what is drawn is named to the GPU backend (Cmd::Object) while the editor looks for what is seen at a
// place: a model by its unit. A model drawn once is one object's; one drawn many times at once (fences, lamps, rocks) is
// every copy's.

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::guest::memory::{read_u64, readable_exec};

/// What is drawn and is no model (the ground).
pub const GROUND: u64 = 1;

/// The draw methods swapped for ours while what is drawn is named.
struct Methods {
    model: crate::guest::hook::Override,
    copies: Option<crate::guest::hook::Override>,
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

// Hooks: the model and model-copies draw methods (their vtable slots) now name what they draw while the
// editor looks.

pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, a: At) {
    AT.give(a);
    let Some(a) = AT.get() else { return };
    use crate::guest::hook::Override;
    let made = Override::new(base, mem_space, a.model.0, a.model.1, crate::hle!(draw_model(_, _, _, _))).and_then(|model| {
        let copies = a.copies.map(|(slot, method)| Override::new(base, mem_space, slot, method, crate::hle!(draw_copies(_, _, _, _)))).transpose()?;
        Ok((model, copies))
    });
    let (model, copies) = match made {
        Ok(m) => m,
        Err(e) => {
            println!("[!] Editor: a draw method's slot: {e}: nothing can be clicked on");
            return;
        }
    };
    MODEL_DRAW.store(model.own, Ordering::Relaxed);
    if let Some(c) = &copies {
        COPIES_DRAW.store(c.own, Ordering::Relaxed);
    }
    MODEL_CLASS.store(base + a.model_class, Ordering::Relaxed);
    let _ = METHODS.set(Methods { model, copies });
}

/// Whether what is drawn is named from now on.
pub fn name(on: bool) {
    let Some(m) = METHODS.get() else { return };
    m.model.set(on);
    if let Some(c) = &m.copies {
        c.set(on);
    }
}

unsafe extern "C" fn draw_model(drawn: u64, context: u64, shape: u64, flags: u64) -> u64 {
    let unit = read_u64(drawn + l().drawn_unit).unwrap_or(0);
    draw(unit, MODEL_DRAW.load(Ordering::Relaxed), [drawn, context, shape, flags])
}

unsafe extern "C" fn draw_copies(drawn: u64, context: u64, shape: u64, flags: u64) -> u64 {
    let model = read_u64(drawn + l().drawn_unit).filter(|&m| read_u64(m) == Some(MODEL_CLASS.load(Ordering::Relaxed) as u64));
    if let Some(m) = model {
        COPIED.lock().unwrap().get_or_insert_with(HashSet::new).insert(m);
    }
    draw(model.unwrap_or(GROUND), COPIES_DRAW.load(Ordering::Relaxed), [drawn, context, shape, flags])
}

/// The NVN command buffer a draw context records into, 0 if none.
pub fn nvn_buffer(context: u64) -> usize {
    read_u64(context + l().context_buffer).and_then(|w| read_u64(w + l().buffer_nvn)).unwrap_or(0) as usize
}

unsafe fn draw(object: u64, method: usize, args: [u64; 4]) -> u64 {
    let buffer = nvn_buffer(args[1]);
    crate::nvn::api::record_object(buffer, object);
    let done = crate::guest::call(method, &args);
    crate::nvn::api::record_object(buffer, 0);
    done
}

/// The units a PreActor and its actor, if any, are drawn with. On the game's thread.
pub fn units(pre_actor: u64) -> impl Iterator<Item = u64> {
    let some = |a: u64| read_u64(a).filter(|&v| v != 0);
    let rendered = move || crate::profile::engines::modulesystem::pre_actor_renderer::model(pre_actor);
    let own = move || {
        let actor = actor_of(pre_actor)?;
        match l().actor_model {
            ActorModel::Component { components, component, method, unit } => {
                let component = some(some(actor + components)? + component)?;
                let method = some(some(component)? + method).filter(|&m| readable_exec(m as usize))?;
                // SAFETY: a live actor's component, its own method.
                let model = unsafe { crate::guest::call(method as usize, &[component]) };
                (model != 0).then(|| some(model + unit))?
            }
            ActorModel::Member { part, unit } => some(some(actor + part)? + unit),
        }
    };
    [rendered(), own()].into_iter().flatten()
}

/// Where a version keeps it (main + offset) and its members.
/// How an actor reaches the unit its model is drawn with.
pub enum ActorModel {
    /// Its components (+components), the model's (+component), that's method (vtable offset) for the model, and the
    /// model's unit.
    Component { components: u64, component: u64, method: u64, unit: u64 },
    /// Its model part (+part) and that's unit.
    Member { part: u64, unit: u64 },
}

/// The live actor of what the editor lists (a PreActor, or the record of a map entity where the PlacementMgr keeps
/// records).
fn actor_of(id: u64) -> Option<u64> {
    use crate::profile::engines::modulesystem::{placement_mgr, pre_actor};
    if pre_actor::AT.get().is_some() {
        return pre_actor::PreActor(id).actor();
    }
    // SAFETY: on the game's thread (the editor's lookups run there).
    unsafe { placement_mgr::actor_of_record(id) }
}

pub struct At {
    /// A drawn model's unit. A draw context's command buffer, and NVN's of that.
    pub drawn_unit: u64,
    pub context_buffer: u64,
    pub buffer_nvn: u64,
    /// How an actor reaches its model's unit.
    pub actor_model: ActorModel,
    /// Where the vtables of what is drawn have draw, and those methods: a model's, and that of what draws a model many
    /// times at once (or the ground), where a version has one.
    pub model: (usize, usize),
    pub copies: Option<(usize, usize)>,
    /// A model's vtable.
    pub model_class: usize,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

fn l() -> &'static At {
    AT.get().expect("drawn_object: not given")
}
