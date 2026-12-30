// Nav mesh cuts for the entries the editor moved or added: scenery with solid collision stands where the editor put it, and the
// nav mesh is cut there as the game cuts it for an obstacle, by a silhouette generator of the object's collision (the hull of
// its shapes) given to the AI world. The cut follows the object when it moves again, and goes with it when it is put back,
// taken out, unloaded, or the world goes. What the map files' nav mesh already has where the object stood is not touched.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::profile::engines::modulesystem::engine::banc::live_edits;
use crate::profile::engines::modulesystem::engine::physics::physics_draw::{affine, apply34, instance_matrix, level_of_detail, mul34};
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use crate::profile::libs::hkai::silhouette::Silhouette;
use crate::profile::libs::hkai::world::HkaiWorld;
use crate::profile::libs::hknp::compound_shape::HknpCompoundShape;
use crate::profile::libs::hknp::shape::HknpShape;
use crate::profile::libs::hknp::world::{HknpWorld, MotionType};
use crate::profile::libs::phive::static_compound::StaticCompoundSet;
use crate::profile::libs::phive::system::PhiveSystem;

type Vec3 = [f32; 3];

/// The cut of one entry: the placement it was made for (bits), and the generator in the world, if the entry has solid collision.
struct Cut {
    hash: u64,
    pre_actor: PreActor,
    placement: [u32; 6],
    /// The loaded sections then, and the entry's actor.
    sections: u64,
    actor: Option<u64>,
    /// Whether all of the entry's loaded collision was found (its sections' bodies may follow the sections a frame later).
    complete: bool,
    silhouette: Option<Silhouette>,
}

struct Cuts {
    /// The AI world the generators were given to.
    world: u64,
    /// The editor's changes and the loaded sections the cuts were last made up to date with.
    epoch: u64,
    sections: u64,
    cuts: Vec<Cut>,
}

static CUTS: Mutex<Cuts> = Mutex::new(Cuts { world: 0, epoch: 0, sections: 0, cuts: Vec::new() });

/// The placement of an entry, as bits.
fn placement_of(pre_actor: PreActor) -> Option<[u32; 6]> {
    let t = pre_actor.transform()?;
    Some([t.position, t.rotation].concat().iter().map(|v| v.to_bits()).collect::<Vec<_>>().try_into().unwrap())
}

/// Each frame, on the game's thread between frames: the cuts match the entries the editor has moved or added.
pub fn update() {
    let mut state = CUTS.lock().unwrap();
    let Some(world) = HkaiWorld::instance() else {
        state.world = 0;
        state.cuts.clear();
        return;
    };
    if state.world != world.0 {
        // A world lets go of its generators when it goes.
        state.cuts.clear();
        state.world = world.0;
    }
    // Nothing to do while the editor's changes, the loaded sections and each cut's entry are as the cuts were made.
    let epoch = live_edits::epoch();
    let mut sections = None;
    if state.epoch == epoch
        && !state.cuts.is_empty()
        && state.cuts.iter().all(|c| {
            c.complete
                && c.pre_actor.hash() == Some(c.hash)
                && c.pre_actor.in_use()
                && placement_of(c.pre_actor) == Some(c.placement)
                && c.pre_actor.actor() == c.actor
                && c.silhouette.is_none_or(|s| world.holds_silhouette(s))
        })
        && *sections.insert(loaded_sections()) == state.sections
    {
        return;
    }
    state.epoch = epoch;
    let wanted = live_edits::displaced();
    if wanted.is_empty() && state.cuts.is_empty() {
        return;
    }
    let sections = sections.unwrap_or_else(loaded_sections);
    state.sections = sections;
    // What the world no longer holds is not ours to take out.
    state.cuts.retain(|c| c.silhouette.is_none_or(|s| world.holds_silhouette(s)));
    let mut gone = Vec::new();
    state.cuts.retain(|c| {
        let kept = wanted.iter().any(|(_, hash)| *hash == c.hash);
        if !kept {
            gone.extend(c.silhouette);
        }
        kept
    });
    gone.into_iter().for_each(|s| world.remove_silhouette(s));
    let mut bodies: Option<HashMap<u64, ([f32; 9], Vec3)>> = None;
    for (pre_actor, hash) in wanted {
        let Some(placement) = placement_of(pre_actor) else { continue };
        let actor = pre_actor.actor();
        let earlier = state.cuts.iter().position(|c| c.hash == hash);
        if earlier.is_some_and(|i| {
            let c = &state.cuts[i];
            c.placement == placement && c.sections == sections && c.actor == actor && c.complete
        }) {
            continue;
        }
        if let Some(i) = earlier {
            let old = state.cuts.remove(i);
            old.silhouette.into_iter().for_each(|s| world.remove_silhouette(s));
        }
        let (points, complete) = solid_points(pre_actor, bodies.get_or_insert_with(compound_bodies));
        let silhouette = points.and_then(|p| world.add_silhouette(&prism(&p)));
        state.cuts.push(Cut { hash, pre_actor, placement, sections, actor, complete, silhouette });
    }
}

/// The compound shapes' bodies' places in the world, by the compound's address.
fn compound_bodies() -> HashMap<u64, ([f32; 9], Vec3)> {
    let Some(world) = hknp_world() else { return HashMap::new() };
    world.bodies().into_iter().filter_map(|b| Some((b.shape()?.0, b.transform()?))).collect()
}

fn hknp_world() -> Option<HknpWorld> {
    PhiveSystem::instance()?.dynamics_framework()?.world(0)?.hknp_world()
}

/// A mark of the sections the game has loaded (each with its file): a cut is made again when it changes, as when the game
/// loads or lets go of the entry's section.
fn loaded_sections() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (set, id) in StaticCompoundSet::all() {
        (set.0, id, set.loaded_file()).hash(&mut h);
    }
    h.finish()
}

/// The points of the solid collision of an entry in the world (the vertices of its shapes where they are now): its instances
/// in the static compound of its map section, else the shapes of the bodies its actor has.
fn solid_points(pre_actor: PreActor, compounds: &HashMap<u64, ([f32; 9], Vec3)>) -> (Option<Vec<Vec3>>, bool) {
    let Some(lod) = level_of_detail() else { return (None, false) };
    let mut complete = true;
    let mut placed: Vec<(HknpShape, [f32; 12])> = Vec::new();
    if let Some((set, entry)) = pre_actor.static_compound().and_then(StaticCompoundSet::of) {
        for (compound, id) in set.entry_instances(entry) {
            let Some(&(rot, pos)) = compounds.get(&compound.0) else {
                complete = false;
                continue;
            };
            if let Some(i) = compound.instances().into_iter().find(|i| i.id == id) {
                let t = &i.transform;
                placed.push((i.shape, mul34(&affine(rot, pos), &instance_matrix(t.rotation, t.translation, t.scale))));
            }
        }
    }
    if let Some(actor) = pre_actor.actor() {
        for body in hknp_world().map(|w| w.bodies()).unwrap_or_default() {
            let ours = body.rigid_body().and_then(|r| r.actor()) == Some(actor);
            if let (true, Some(MotionType::Static | MotionType::Keyframed), Some(shape), Some((rot, pos))) = (ours, body.motion_type(), body.shape(), body.transform()) {
                placed.push((shape, affine(rot, pos)));
            }
        }
    }
    let mut points = Vec::new();
    // Each shape carries the compounds it was reached through: one that contains itself is not entered again.
    let mut stack: Vec<(HknpShape, [f32; 12], Vec<u64>)> = placed.into_iter().map(|(s, m)| (s, m, Vec::new())).collect();
    while let Some((shape, m, through)) = stack.pop() {
        if let Some(compound) = HknpCompoundShape::of(shape) {
            if !through.contains(&shape.0) {
                let through: Vec<u64> = through.into_iter().chain([shape.0]).collect();
                for i in compound.instances() {
                    let t = &i.transform;
                    stack.push((i.shape, mul34(&m, &instance_matrix(t.rotation, t.translation, t.scale)), through.clone()));
                }
            }
            continue;
        }
        if let Some(g) = shape.build_surface_geometry(lod) {
            points.extend(g.vertices.into_iter().map(|v| apply34(&m, v)));
        }
    }
    ((!points.is_empty()).then_some(points), complete)
}

/// The outline the cutter takes: the convex hull of the points seen from above, as the points of its ring at the lowest and
/// at the highest of them.
fn prism(points: &[Vec3]) -> Vec<Vec3> {
    let (low, high) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
    let ring = hull_2d(points.iter().map(|p| [p[0], p[2]]).collect());
    ring.iter().flat_map(|r| [[r[0], low, r[1]], [r[0], high, r[1]]]).collect()
}

/// The convex hull of points on a plane (Andrew's monotone chain), counter-clockwise, without collinear points.
fn hull_2d(mut p: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f32; 2]> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let order: Vec<[f32; 2]> = if pass == 0 { p.clone() } else { p.iter().rev().copied().collect() };
        for q in order {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hull_of_a_square_with_points_inside_is_its_corners() {
        let mut p = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [2.0, 2.0], [1.0, 3.0], [2.0, 0.0]];
        p.reverse();
        let mut h = hull_2d(p);
        h.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        assert_eq!(h, vec![[0.0, 0.0], [0.0, 4.0], [4.0, 0.0], [4.0, 4.0]]);
    }

    #[test]
    fn the_prism_has_the_ring_at_both_heights() {
        let points = [[0.0, 1.0, 0.0], [2.0, 5.0, 0.0], [2.0, 3.0, 2.0], [0.0, 2.0, 2.0], [1.0, 9.0, 1.0]];
        let p = prism(&points);
        assert_eq!(p.len(), 8);
        assert!(p.iter().all(|v| v[1] == 1.0 || v[1] == 9.0));
    }
}
