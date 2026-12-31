// The characters on ground that is raised: the game would leave them under it, as its ground never moves. They go up with it.

use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr;
use crate::profile::engines::modulesystem::engine::actor::runtime_placement::{place_unattached, runtime_placement};
use crate::profile::engines::modulesystem::engine::component::model_bind::attached;
use crate::profile::engines::modulesystem::engine::physics::physics_draw;
use crate::profile::libs::hknp::mesh_shape::HknpMeshShape;
use crate::profile::libs::hknp::world::HknpBody;
use crate::profile::libs::phive::system::System;
use crate::profile::libs::sead::math::transform::{rotation_angles, Transform};

/// Where a character's body is over a section's ground, and that ground's height there.
pub struct Over {
    actor: u64,
    at: [f32; 2],
    height: f32,
}

/// The characters over a section's ground, the mesh `ground` of `body`, which covers `size` from `corner` (x, z).
pub fn over(characters: &[HknpBody], body: &HknpBody, ground: &HknpMeshShape, corner: [f32; 2], size: [f32; 2]) -> Vec<Over> {
    let places: Vec<(u64, [f32; 2])> = characters
        .iter()
        .filter_map(|c| Some((c.rigid_body()?.actor()?, c.transform()?.1)))
        .map(|(actor, p)| (actor, [p[0], p[2]]))
        .filter(|(_, p)| (0..2).all(|k| (corner[k]..corner[k] + size[k]).contains(&p[k])))
        .collect();
    let heights = heights(body, ground, places.iter().map(|p| p.1));
    places.into_iter().zip(heights).filter_map(|((actor, at), height)| Some(Over { actor, at, height: height? })).collect()
}

/// Puts those who stood on the ground, and are under it now that its mesh is `ground`, on it, in the game's module calc.
pub fn raise(over: Vec<Over>, body: &HknpBody, ground: &HknpMeshShape) {
    let now = heights(body, ground, over.iter().map(|o| o.at));
    let raised: Vec<(Over, f32)> = over.into_iter().zip(now).filter_map(|(o, now)| now.filter(|&n| n > o.height).map(|n| (o, n))).collect();
    if !raised.is_empty() {
        crate::profile::game_thread::post(move || place(raised));
    }
}

fn place(raised: Vec<(Over, f32)>) {
    let world = System::instance().and_then(|s| s.dynamics_framework()).and_then(|f| f.world(0)).and_then(|w| w.hknp_world());
    let (Some(world), Some(actors)) = (world, ActorMgr::instance()) else { return };
    let characters = physics_draw::characters(&world.bodies());
    for (over, height) in raised {
        // SAFETY: the module calc is on the game's main thread.
        if !unsafe { actors.holds(over.actor) } || attached(over.actor).is_some() {
            continue;
        }
        // One of a map entry is where its map file says.
        let Some(placement) = runtime_placement(over.actor).filter(|p| p.hash().is_none()) else { continue };
        let of = characters.iter().filter(|c| c.rigid_body().and_then(|r| r.actor()) == Some(over.actor));
        let Some(head) = of.filter_map(top).reduce(f32::max) else { continue };
        let actor = Actor(over.actor);
        let (Some(feet), Some(rotation), Some((_, _, scale))) = (actor.position(), actor.rotation(), placement.matrices()) else { continue };
        // Ground that was over its head is the roof of the cave it is in.
        if over.height < head && feet[1] < height {
            place_unattached(over.actor, &Transform { position: [feet[0], height, feet[2]], rotation: rotation_angles(rotation), scale });
        }
    }
}

/// The highest point of a body.
fn top(body: &HknpBody) -> Option<f32> {
    let (r, t) = body.transform()?;
    let surface = body.shape()?.build_surface_geometry(0)?;
    surface.vertices.iter().map(|v| r[3] * v[0] + r[4] * v[1] + r[5] * v[2] + t[1]).reduce(f32::max)
}

/// The height of a ground mesh at each place (x, z); None where it has none.
fn heights(body: &HknpBody, ground: &HknpMeshShape, places: impl Iterator<Item = [f32; 2]>) -> Vec<Option<f32>> {
    let places: Vec<[f32; 2]> = places.collect();
    let (Some((_, t)), false) = (body.transform(), places.is_empty()) else { return vec![None; places.len()] };
    let Ok((vertices, triangles)) = ground.triangles() else { return vec![None; places.len()] };
    let height = |[x, z]: [f32; 2]| {
        let at = [x - t[0], z - t[2]];
        triangles.iter().filter_map(|(corners, _)| height_in(corners.map(|i| vertices[i as usize]), at)).reduce(f32::max).map(|y| y + t[1])
    };
    places.into_iter().map(height).collect()
}

/// The height of a triangle at (x, z); None beside it, and for one that stands upright.
fn height_in([a, b, c]: [[f32; 3]; 3], [x, z]: [f32; 2]) -> Option<f32> {
    let area = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
    let v = ((x - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (z - a[2])) / area;
    let w = ((b[0] - a[0]) * (z - a[2]) - (x - a[0]) * (b[2] - a[2])) / area;
    (v >= 0.0 && w >= 0.0 && v + w <= 1.0).then(|| a[1] + v * (b[1] - a[1]) + w * (c[1] - a[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_triangle_has_a_height_only_over_itself() {
        let t = [[0.0, 1.0, 0.0], [4.0, 3.0, 0.0], [0.0, 5.0, 4.0]];
        assert_eq!(height_in(t, [0.0, 0.0]), Some(1.0));
        assert_eq!(height_in(t, [2.0, 0.0]), Some(2.0));
        assert_eq!(height_in(t, [1.0, 1.0]), Some(2.5));
        assert_eq!(height_in(t, [3.0, 3.0]), None);
        // Turned over, the same; upright, none.
        assert_eq!(height_in([t[0], t[2], t[1]], [1.0, 1.0]), Some(2.5));
        assert_eq!(height_in([[0.0; 3], [1.0, 0.0, 0.0], [0.5, 2.0, 0.0]], [0.5, 0.0]), None);
    }
}
