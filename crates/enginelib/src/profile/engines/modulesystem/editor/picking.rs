// Picking: the object drawn at a place of the game's picture, so what is not seen is not picked; and the bounds of the one
// selected, around the spheres of the models it is drawn with, and its outline where it is seen.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use super::drawn_object;
use crate::profile::engines::modulesystem::pre_actor::PreActor;

/// How big one with neither body nor model is marked (metres each way).
const HANDLE: f32 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// What was picked last, until it is asked for: an id, or none.
static PICKED: Mutex<Option<Option<super::objects::Picked>>> = Mutex::new(None);

/// The bounds of the one selected in the editor, by its hash.
static SELECTED: Mutex<Option<(u64, Bounds)>> = Mutex::new(None);
/// Whether a pick is under way, whether the selected one is outlined, and whether what is drawn is named for either.
static PICKING: AtomicBool = AtomicBool::new(false);
/// The actor the game spawned at run time that is selected (0: none).
static RUNTIME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The outline of an entry of a map file, and of an actor the game spawned at run time (looked at, not edited).
const ENTRY_COLOR: [f32; 4] = [1.0, 0.85, 0.1, 1.0];
const RUNTIME_COLOR: [f32; 4] = [0.2, 0.55, 1.0, 1.0];

/// Marks `actor`, spawned by the game at run time, as the one selected; None: no such one.
pub fn mark_runtime(actor: Option<u64>) {
    RUNTIME.store(actor.unwrap_or(0), Ordering::Relaxed);
}

/// The selected runtime actor the game no longer has (deleted, or its scene unloaded): it is selected no more.
static GONE: AtomicU64 = AtomicU64::new(0);

/// The selected runtime actor found gone since asked last, if any.
pub fn take_gone() -> Option<u64> {
    Some(GONE.swap(0, Ordering::Relaxed)).filter(|&a| a != 0)
}

/// Whether the game's actor registry holds `actor`. On the game's thread.
fn lives(actor: u64) -> bool {
    use crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr;
    let Some(mgr) = ActorMgr::instance() else { return false };
    // SAFETY: on the game's thread (picking's update).
    unsafe { mgr.holds(actor) }
}
static OUTLINED: AtomicBool = AtomicBool::new(false);
static NAMED: AtomicBool = AtomicBool::new(false);
/// The frame naming began.
static NAMED_AT: AtomicU64 = AtomicU64::new(0);

pub fn install() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if !INSTALLED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::each_frame(update);
    }
}

/// Whether the one selected is outlined where it is seen.
pub fn outlined() -> bool {
    OUTLINED.load(Ordering::Relaxed)
}

pub fn selected_bounds(hash: u64) -> Option<Bounds> {
    SELECTED.lock().unwrap().filter(|s| s.0 == hash).map(|s| s.1)
}

/// Each frame: what is looked for, and the selected one's bounds, as it may move.
fn update() {
    let mut runtime = Some(RUNTIME.load(Ordering::Relaxed)).filter(|&a| a != 0);
    // Its memory may be another actor's, or none, once the game lets it go.
    if let Some(actor) = runtime.filter(|&a| !lives(a)) {
        RUNTIME.store(0, Ordering::Relaxed);
        GONE.store(actor, Ordering::Relaxed);
        runtime = None;
    }
    super::live_edits::track_runtime(runtime);
    if let Some((drawn, _depth, blocks)) = crate::gpu::try_backend().and_then(|b| b.picked_object()) {
        PICKING.store(false, Ordering::Relaxed);
        *PICKED.lock().unwrap() = Some(of_drawn(drawn, &blocks));
    }
    let selected = crate::profile::engines::modulesystem::editor::debug_draw::selected().filter(|_| crate::host::workspace::is_active());
    let now = selected.and_then(|(id, hash)| {
        let p = PreActor(id).read().filter(|p| p.hash == hash)?;
        let at = p.position.unwrap_or(p.transform.position);
        let around = crate::profile::engines::modulesystem::pre_actor_renderer::spheres(id).into_iter().map(|(c, r)| Bounds { min: c.map(|v| v - r), max: c.map(|v| v + r) });
        Some((hash, around.reduce(|a, b| Bounds { min: [0, 1, 2].map(|k| a.min[k].min(b.min[k])), max: [0, 1, 2].map(|k| a.max[k].max(b.max[k])) }).unwrap_or_else(|| {
            super::debug_draw::shape_bounds(id).map_or_else(|| handle(at), |(min, max)| Bounds { min, max })
        })))
    });
    // Only while that PreActor is still the one selected: the game reuses a PreActor for another object once its own is unloaded.
    let mut units: Vec<u64> = selected.filter(|_| now.is_some()).map(|(id, _)| drawn_object::units(id).collect()).unwrap_or_default();
    // The draws of a model drawn many times at once are every copy's: of those, the selected one's bind its own uniform
    // blocks. None found: no outline rather than every copy's.
    let copied = units.iter().any(|&u| drawn_object::copied(u));
    let mut blocks = match (copied, selected) {
        (true, Some((id, _))) => crate::profile::engines::modulesystem::pre_actor_renderer::uniform_blocks(id),
        _ => Vec::new(),
    };
    // One the Forest places is drawn as its copies.
    if let Some((_, hash)) = selected.filter(|_| now.is_some()) {
        for (unit, instance) in forest_drawn(hash) {
            units.push(unit);
            blocks.extend(crate::profile::engines::modulesystem::pre_actor_renderer::instance_blocks(instance));
        }
    }
    let copied = copied || units.iter().any(|&u| drawn_object::copied(u));
    let units = if copied && blocks.is_empty() { Vec::new() } else { units };
    // An actor spawned at run time, when that is what is selected: its own model, in the other colour.
    let runtime = runtime.filter(|_| crate::host::workspace::is_active());
    let (units, blocks, color) = match runtime {
        Some(actor) if units.is_empty() => (drawn_object::actor_units(actor), Vec::new(), RUNTIME_COLOR),
        _ => (units, blocks, ENTRY_COLOR),
    };
    // Each frame while one is outlined, and once more when it is not any more (an empty list ends the outline).
    if !units.is_empty() || OUTLINED.load(Ordering::Relaxed) {
        let some = !units.is_empty();
        let taken = crate::gpu::try_backend().is_some_and(|b| b.outline_objects(units, blocks, color));
        OUTLINED.store(some && taken, Ordering::Relaxed);
    }
    *SELECTED.lock().unwrap() = now;
    // While the editor has focus what is drawn stays named, so a click is answered by the next frame.
    let named = crate::host::workspace::is_active() || PICKING.load(Ordering::Relaxed) || OUTLINED.load(Ordering::Relaxed);
    set_named(named);
}

/// The copies the Forest draws one placed entry as, each with its model: found again once the selection changes, a model
/// is first seen drawn many times, or one of them is no longer among its model's copies (the records are many).
fn forest_drawn(hash: u64) -> Vec<(u64, u64)> {
    use crate::profile::engines::modulesystem::pre_actor_renderer::instances_of;
    struct Known {
        hash: u64,
        models: usize,
        drawn: Vec<(u64, u64)>,
    }
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap();
    let units = drawn_object::copied_units();
    if let Some(k) = known.as_ref() {
        if k.hash == hash && k.models == units.len() && k.drawn.iter().all(|&(unit, instance)| instances_of(unit).contains(&instance)) {
            return k.drawn.clone();
        }
    }
    let drawn: Vec<(u64, u64)> = super::forest::copies(hash)
        .into_iter()
        .filter_map(|instance| units.iter().find(|&&u| instances_of(u).contains(&instance)).map(|&u| (u, instance)))
        .collect();
    *known = Some(Known { hash, models: units.len(), drawn: drawn.clone() });
    drawn
}

/// What an object without a body or a model is marked by.
fn handle(at: [f32; 3]) -> Bounds {
    Bounds { min: at.map(|v| v - HANDLE), max: at.map(|v| v + HANDLE) }
}

pub fn picked() -> Option<Option<super::objects::Picked>> {
    PICKED.lock().unwrap().take()
}

/// Picks what is at a place of the picture (x right, y up, from -1 to 1). On the game's thread.
pub fn pick(at: [f32; 2]) {
    let Some(backend) = crate::gpu::try_backend() else { return };
    set_named(true);
    if backend.pick_object([(at[0] + 1.0) / 2.0, (1.0 - at[1]) / 2.0], NAMED_AT.load(Ordering::Relaxed)) {
        PICKING.store(true, Ordering::Relaxed);
    }
}

fn set_named(on: bool) {
    if NAMED.swap(on, Ordering::Relaxed) != on {
        drawn_object::name(on);
        if on {
            NAMED_AT.store(crate::gpu::try_backend().map_or(0, |b| b.presented_frames()), Ordering::Relaxed);
        }
    }
}

/// Whose model it is, as the game's data names it: of a model drawn for many objects at once (stones, pots, fences), the
/// copy whose own uniform block that draw bound; of a model drawn for one PreActor, the one whose slot it is drawn from; of
/// an actor's own model, that actor's PreActor. None for the ground, for what no PreActor draws (the player, effects), and
/// where the draw does not say which one.
fn of_drawn(unit: u64, blocks: &[u64]) -> Option<super::objects::Picked> {
    use super::objects::Picked;
    of_entry(unit, blocks).map(Picked::Entry).or_else(|| of_actor(unit))
}

fn of_entry(unit: u64, blocks: &[u64]) -> Option<u64> {
    use crate::profile::engines::modulesystem::pre_actor_renderer::{drawn_for, instance_blocks, instances_of, pre_actor_of};
    if unit <= drawn_object::GROUND {
        return None;
    }
    if drawn_object::copied(unit) {
        let own: Vec<u64> = instances_of(unit).into_iter().filter(|&i| instance_blocks(i).iter().any(|b| blocks.contains(b))).collect();
        // A copy placed for a PreActor names it; one the Forest placed is named by its record.
        let [instance] = own[..] else { return None };
        return pre_actor_of(instance).or_else(|| {
            use crate::profile::engines::modulesystem::placement_mgr::PlacementMgr;
            PlacementMgr::instance()?.find(super::forest::owner(instance)?).map(|p| p.0)
        });
    }
    if let Some(p) = drawn_for(unit) {
        return Some(p);
    }
    // Drawn by a landmark's proxy: its record names the PreActor.
    if let Some(p) = drawn_object::proxy_owner(unit) {
        return Some(p);
    }
    let mgr = crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr::instance()?;
    // SAFETY: picking runs on the game's thread (update, each frame).
    let owners: Vec<u64> = unsafe { mgr.placed() }
        .into_iter()
        .map(|s| s.pre_actor)
        .filter(|&p| drawn_object::own_units(p).any(|u| u == unit))
        .collect();
    match owners[..] {
        [one] => Some(one),
        _ => None,
    }
}

/// The live actor whose own model this is: its map entry, or the actor itself where the game spawned it at run time.
fn of_actor(unit: u64) -> Option<super::objects::Picked> {
    use super::objects::Picked;
    let mgr = crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr::instance()?;
    let mut found = None;
    // SAFETY: picking runs on the game's thread (update, each frame).
    unsafe {
        mgr.each(|a| {
            if found.is_none() && drawn_object::actor_units(a.0).contains(&unit) {
                found = Some(a.map_entry().map_or(Picked::Runtime(a.0), Picked::Entry));
            }
        })
    };
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_stored_depth_is_a_distance() {
        let range = (0.5, 1000.0);
        let d = crate::profile::engines::modulesystem::terrain::terrain_edit_camera::distance_of;
        assert!((d(0.0, range) - 0.5).abs() < 1e-4, "near");
        assert!((d(1.0, range) - 1000.0).abs() < 1e-1, "far");
        assert!(d(0.9, range) > 4.0 && d(0.9, range) < 5.1, "most of the depth is near");
    }

}

