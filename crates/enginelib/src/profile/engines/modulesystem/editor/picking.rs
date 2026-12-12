// What is under the mouse: the object drawn at that place of the game's picture, so what is not seen is not picked. (The
// original editor's Lp::Sys::ActorPicker did this; how, retail games do not have any more.) And the bounds of the one
// selected: around the spheres of the models it is drawn with, and its outline where it is seen.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{drawn_object, pre_actor};
use crate::editor::read_u64;

/// Where the game's are (main + offset).
pub struct Addrs {
    /// Static pointer to PlacementMgr.
    pub mgr: usize,
}

/// How far what is seen may be, and how big one with neither body nor model is marked (metres each way).
const FAR: f32 = 10000.0;
/// How far from the place clicked the one drawn there is looked for (metres), before all in sight: most objects reach less
/// than the first from where they are placed.
const AROUND: [f32; 2] = [100.0, 1000.0];
const HANDLE: f32 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();
/// What was picked last, until it is asked for: an id, or none.
static PICKED: Mutex<Option<Option<u64>>> = Mutex::new(None);

/// The bounds of the one selected in the editor, by its hash.
static SELECTED: Mutex<Option<(u64, Bounds)>> = Mutex::new(None);
/// Whether a pick is under way, whether the selected one is outlined, and whether what is drawn is named for either.
static PICKING: AtomicBool = AtomicBool::new(false);
static OUTLINED: AtomicBool = AtomicBool::new(false);
static NAMED: AtomicBool = AtomicBool::new(false);
/// The frame naming began, and how many frames until every list in use was recorded since (the game reuses lists).
static NAMED_AT: AtomicU64 = AtomicU64::new(0);
const LISTS_AHEAD: u64 = 3;

pub fn install(addrs: Addrs) {
    if ADDRS.set(addrs).is_ok() {
        crate::editor::game_thread::each_frame(update);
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
    // The depth target the view of the world is drawn against, as the game's view record names it.
    if let Some(b) = crate::gpu::try_backend() {
        b.main_depth(crate::profile::engines::modulesystem::editor::main_view::depth_storage().unwrap_or(0));
    }
    if let Some((drawn, depth, blocks)) = crate::gpu::try_backend().and_then(|b| b.picked_object()) {
        PICKING.store(false, Ordering::Relaxed);
        *PICKED.lock().unwrap() = Some(of_drawn(drawn, depth, &blocks));
    }
    let selected = crate::profile::engines::modulesystem::editor::debug_draw::selected().filter(|_| crate::editor::is_active());
    let now = selected.and_then(|(id, hash)| {
        let p = pre_actor::read(id).filter(|p| p.hash == hash)?;
        let at = p.position.unwrap_or(p.transform.position);
        let around = crate::profile::engines::modulesystem::pre_actor_renderer::spheres(id).into_iter().map(|(c, r)| Bounds { min: c.map(|v| v - r), max: c.map(|v| v + r) });
        Some((hash, around.reduce(|a, b| Bounds { min: [0, 1, 2].map(|k| a.min[k].min(b.min[k])), max: [0, 1, 2].map(|k| a.max[k].max(b.max[k])) }).unwrap_or_else(|| handle(at))))
    });
    // Only while that PreActor is still the one selected: the game reuses a PreActor for another object once its own is unloaded.
    let units: Vec<u64> = selected.filter(|_| now.is_some()).map(|(id, _)| drawn_object::units(id).collect()).unwrap_or_default();
    // The draws of a model drawn many times at once are every copy's: of those, the selected one's bind its own uniform
    // blocks. None found: no outline rather than every copy's.
    let copied = units.iter().any(|&u| drawn_object::copied(u));
    let blocks = match (copied, selected) {
        (true, Some((id, _))) => crate::profile::engines::modulesystem::pre_actor_renderer::uniform_blocks(id),
        _ => Vec::new(),
    };
    let units = if copied && blocks.is_empty() { Vec::new() } else { units };
    // Each frame while one is outlined, and once more when it is not any more (an empty list ends the outline).
    if !units.is_empty() || OUTLINED.load(Ordering::Relaxed) {
        let some = !units.is_empty();
        let taken = crate::gpu::try_backend().is_some_and(|b| b.outline_objects(units, blocks));
        OUTLINED.store(some && taken, Ordering::Relaxed);
    }
    *SELECTED.lock().unwrap() = now;
    // While the editor has focus what is drawn stays named, so a click is answered by the next frame.
    let named = crate::editor::is_active() || PICKING.load(Ordering::Relaxed) || OUTLINED.load(Ordering::Relaxed);
    set_named(named);
}

/// What an object without a body or a model is marked by.
fn handle(at: [f32; 3]) -> Bounds {
    Bounds { min: at.map(|v| v - HANDLE), max: at.map(|v| v + HANDLE) }
}

pub fn picked() -> Option<Option<u64>> {
    PICKED.lock().unwrap().take()
}

/// Picks what is at a place of the picture (x right, y up, from -1 to 1). On the game's thread.
pub fn pick(at: [f32; 2]) {
    let Some(backend) = crate::gpu::try_backend() else { return };
    set_named(true);
    let since = backend.presented_frames().saturating_sub(NAMED_AT.load(Ordering::Relaxed));
    if backend.pick_object([(at[0] + 1.0) / 2.0, (1.0 - at[1]) / 2.0], LISTS_AHEAD.saturating_sub(since)) {
        PICKING.store(true, Ordering::Relaxed);
        *LOOKED_AT.lock().unwrap() = at;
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

/// Where the last pick looked.
static LOOKED_AT: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);

/// Whose model it is. One model drawn for many objects at once (stones, pots, fences) is the one whose own uniform block
/// the draw bound; failing that, the one whose model is around the place clicked (where the depth left there puts it), or
/// the one the mouse is nearest.
fn of_drawn(unit: u64, depth: f32, blocks: &[u64]) -> Option<u64> {
    if unit <= drawn_object::GROUND {
        return None;
    }
    let mgr = read_u64((crate::guest::exec::crash_handler::get_guest_base() + ADDRS.get()?.mgr) as u64)?;
    let (from, along) = crate::profile::engines::modulesystem::terrain::terrain_edit_camera::ray(*LOOKED_AT.lock().unwrap())?;
    let clicked = crate::profile::engines::modulesystem::terrain::terrain_edit_camera::depth_range().map(|range| {
        let far = crate::profile::engines::modulesystem::terrain::terrain_edit_camera::distance_of(depth, range);
        [0, 1, 2].map(|k| from[k] + along[k] * far)
    });
    // Those drawn with the model: a model drawn many times at once lists them; else they are looked for around the place
    // clicked, further each time (asking each of the ~120,000 PreActors for its models takes ~200 ms), then among all in sight.
    let owners_within = |around: [f32; 3], far: f32| -> Vec<u64> {
        pre_actor::listed(mgr, Some((around, far))).into_iter().map(|s| s.pre_actor).filter(|&p| drawn_object::units(p).any(|u| u == unit)).collect()
    };
    let mut owners = if drawn_object::copied(unit) { crate::profile::engines::modulesystem::pre_actor_renderer::copies_of(unit) } else { Vec::new() };
    for far in AROUND {
        if !owners.is_empty() {
            break;
        }
        owners = clicked.map(|at| owners_within(at, far)).unwrap_or_default();
    }
    if owners.is_empty() {
        owners = owners_within(from, FAR);
    }
    let off = |p: u64| {
        let (center, radius) = crate::profile::engines::modulesystem::pre_actor_renderer::spheres(p).first().copied().or_else(|| Some((pre_actor::spawned_one(p)?.position, 1.0)))?;
        Some(match clicked {
            // How far outside its sphere the place is (inside: less than 0).
            Some(at) => (0..3).map(|k| (at[k] - center[k]).powi(2)).sum::<f32>().sqrt() - radius,
            None => off_ray(center, from, along) / radius,
        })
    };
    // One copy of a model drawn many times at once: the one whose own uniform block that draw bound.
    if owners.len() > 1 && !blocks.is_empty() {
        if let Some(&own) = owners.iter().find(|&&p| crate::profile::engines::modulesystem::pre_actor_renderer::uniform_blocks(p).iter().any(|b| blocks.contains(b))) {
            return Some(own);
        }
    }
    match owners[..] {
        [one] => Some(one),
        _ => owners.into_iter().filter_map(|p| Some((off(p)?, p))).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1),
    }
}

/// How far a point is from a ray.
fn off_ray(at: [f32; 3], from: [f32; 3], along: [f32; 3]) -> f32 {
    let to = [0, 1, 2].map(|k| at[k] - from[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let far = (dot(to, along) / dot(along, along)).max(0.0);
    let off = [0, 1, 2].map(|k| to[k] - along[k] * far);
    dot(off, off).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_depth_is_a_distance() {
        let range = (0.5, 1000.0);
        let d = crate::profile::engines::modulesystem::terrain::terrain_edit_camera::distance_of;
        assert!((d(0.0, range) - 0.5).abs() < 1e-4, "near");
        assert!((d(1.0, range) - 1000.0).abs() < 1e-1, "far");
        assert!(d(0.9, range) > 4.0 && d(0.9, range) < 5.1, "most of the depth is near");
    }

    #[test]
    fn how_far_from_a_ray() {
        assert_eq!(off_ray([10.0, 3.0, 0.0], [0.0; 3], [1.0, 0.0, 0.0]), 3.0);
        assert_eq!(off_ray([-4.0, 3.0, 0.0], [0.0; 3], [1.0, 0.0, 0.0]), 5.0, "behind");
    }
}
