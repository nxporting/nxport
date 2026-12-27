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

/// The models seen drawn many times at once.
pub fn copied_units() -> Vec<u64> {
    COPIED.lock().unwrap().as_ref().map(|c| c.iter().copied().collect()).unwrap_or_default()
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

/// The units a PreActor and its actor, if any, are drawn with, and those of the proxy the scene draws it with when it is a
/// landmark (a Skyview tower, a shrine entrance). On the game's thread.
pub fn units(pre_actor: u64) -> impl Iterator<Item = u64> {
    own_units(pre_actor).chain(proxy_models(pre_actor))
}

/// The units a PreActor and its actor are drawn with, without a landmark's proxy. On the game's thread.
pub fn own_units(pre_actor: u64) -> impl Iterator<Item = u64> {
    let rendered = move || crate::profile::engines::modulesystem::pre_actor_renderer::model(pre_actor);
    let own = actor_of(pre_actor).map(actor_units).unwrap_or_default();
    rendered().into_iter().chain(own)
}

/// The units of the proxy the scene draws a PreActor with, if it has one.
pub fn proxy_models(pre_actor: u64) -> Vec<u64> {
    let mut found = None;
    proxy_records(|p, model| {
        if p == pre_actor && found.is_none() {
            found = Some(model);
        }
    });
    found.map(model_units).unwrap_or_default()
}

/// The PreActor whose proxy draws a unit, if any.
pub fn proxy_owner(unit: u64) -> Option<u64> {
    let mut found = None;
    proxy_records(|pre_actor, model| {
        if found.is_none() && model_units(model).contains(&unit) {
            found = Some(pre_actor);
        }
    });
    found
}

/// Each record of the scene's actor rendering proxies, which keep a pool of them per actor type: its PreActor and the
/// model drawn for it (checked to be one).
fn proxy_records(mut each: impl FnMut(u64, u64)) {
    let Some(a) = AT.get().and_then(|a| a.proxies.as_ref()) else { return };
    let some = |x: u64| read_u64(x).filter(|&v| v != 0);
    let count = |x: u64| crate::guest::memory::read_u32(x).unwrap_or(0) as u64;
    let base = crate::guest::loader::main_base() as u64;
    let Some(proxies) = some(base + a.instance) else { return };
    let Some(pools) = some(proxies + a.pools + 8) else { return };
    for i in 0..count(proxies + a.pools) {
        let Some(pool) = some(pools + 8 * i) else { continue };
        let Some(records) = some(pool + a.records + 8) else { continue };
        for j in 0..count(pool + a.records) {
            let Some(record) = some(records + 8 * j) else { continue };
            let model = some(record + a.record_model).filter(|&m| read_u64(m) == Some(base + a.model_class));
            if let (Some(p), Some(m)) = (some(record + a.record_pre_actor), model) {
                each(p, m);
            }
        }
    }
}

/// The units a live actor's own model is drawn with: its model component's model (the component's own method), and
/// that model's units as the game walks them. On the game's thread.
pub fn actor_units(actor: u64) -> Vec<u64> {
    actor_model(actor).map(model_units).unwrap_or_default()
}

/// A model's units, as the game walks them.
fn model_units(model: u64) -> Vec<u64> {
    let some = |a: u64| read_u64(a).filter(|&v| v != 0);
    let u = &l().actor_model.units;
    let count = crate::guest::memory::read_u32(model + u.count).unwrap_or(0);
    let cap = crate::guest::memory::read_u32(model + u.cap).map_or(0, |v| v & 0xffff);
    let Some(list) = some(model + u.list) else { return Vec::new() };
    (0..count.min(cap) as u64).filter_map(|i| some(list + i * u.stride)).collect()
}

/// A live actor's own model: its model component's model (the component's own method). On the game's thread.
pub fn actor_model(actor: u64) -> Option<u64> {
    let some = |a: u64| read_u64(a).filter(|&v| v != 0);
    let m = &AT.get()?.actor_model;
    let component = some(some(actor + m.components)? + m.component)?;
    let method = some(some(component)? + m.method).filter(|&f| readable_exec(f as usize))?;
    // SAFETY: a live actor's component, its own method.
    let model = unsafe { crate::guest::call(method as usize, &[component]) };
    (model != 0).then_some(model)
}

/// Where a version keeps it (main + offset) and its members.
/// How an actor reaches the units its model is drawn with: its components (+components), the model's (+component),
/// that's method (vtable offset) for the model, and the model's units.
pub struct ActorModel {
    pub components: u64,
    pub component: u64,
    pub method: u64,
    pub units: Units,
}

/// A model's units, as the game walks them: min(count (u32), cap (u16)) entries of `stride` bytes from the pointer at
/// +list, each starting with a unit.
pub struct Units {
    pub count: u64,
    pub cap: u64,
    pub list: u64,
    pub stride: u64,
}

/// The scene's actor rendering proxies: where main keeps them (main + offset); their pools and a pool's records (each a
/// count, then the address of their addresses 8 bytes on); a record's PreActor and model; that model's vtable (main +
/// offset).
pub struct Proxies {
    pub instance: u64,
    pub pools: u64,
    pub records: u64,
    pub record_pre_actor: u64,
    pub record_model: u64,
    pub model_class: u64,
}

/// The live actor of what the editor lists (a PreActor, or the record of a map entity where the PlacementMgr keeps
/// records: a PreActor of the older form).
fn actor_of(id: u64) -> Option<u64> {
    crate::profile::engines::modulesystem::pre_actor::PreActor(id).actor()
}

pub struct At {
    /// A drawn model's unit. A draw context's command buffer, and NVN's of that.
    pub drawn_unit: u64,
    pub context_buffer: u64,
    pub buffer_nvn: u64,
    /// How an actor reaches its model's unit.
    pub actor_model: ActorModel,
    /// The proxies landmarks are drawn with, where a version has them.
    pub proxies: Option<Proxies>,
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
