// Where an actor the game spawned at run time is placed (it has no map entry), and moving it: through the placement it was
// made from, given in its own frame, or, attached to another, through the matrix that places it in what it hangs from.

use std::sync::Mutex;

use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::{PreActor, PLACEMENT_AT};
use crate::profile::engines::modulesystem::engine::component::model_bind::attached;
use crate::profile::engines::modulesystem::engine::system::map_edit_pause;
use crate::profile::libs::sead::math::transform::{inverse34, matrix_of, mul33, mul34, read34, rotation_angles, rotation_matrix, transform_of, transposed33, turn, Transform};

/// The placement an actor the game spawned at run time was made from (the same kind of PreActor or record a map entry's
/// actor has, pointed at by the actor), if it has one that is a placement: a position, a rotation with a determinant of 1
/// and a scale, all finite. On the game's thread.
pub fn runtime_placement(actor: u64) -> Option<PreActor> {
    let link = PLACEMENT_AT.get()?.actor_pre_actor;
    let p = PreActor(crate::guest::memory::read_u64(actor + link).filter(|&p| p != 0)?);
    let (position, r, scale) = p.matrices()?;
    let det = r[0] * (r[4] * r[8] - r[5] * r[7]) - r[1] * (r[3] * r[8] - r[5] * r[6]) + r[2] * (r[3] * r[7] - r[4] * r[6]);
    let finite = position.iter().chain(&r).chain(&scale).all(|v| v.is_finite());
    (finite && (det - 1.0).abs() < 1e-3 && scale.iter().all(|&s| s != 0.0) && p.actor() == Some(actor)).then_some(p)
}

/// The selected runtime actor: where it is in the world (its own position and rotation, the placement's scale), the
/// frame its placement is given in (the world, or what it is attached to: world = frame * placement), and whether the
/// game set its placement back since the editor moved it (it is placed anew every frame: worn, carried, ...).
#[derive(Clone, Copy)]
pub struct RuntimePlaced {
    pub actor: u64,
    pub world: Transform,
    frame: ([f32; 9], [f32; 3]),
    pub set_by_game: bool,
    /// Attached to another: moved through the matrix placing it in what it hangs from instead of a placement.
    attached: bool,
}

/// The offset the editor last wrote for the selected attached actor, and the world place it was written for.
static ATTACHED_WRITTEN: Mutex<Option<(u64, [f32; 12], [f32; 12])>> = Mutex::new(None);

static RUNTIME_PLACED: Mutex<Option<RuntimePlaced>> = Mutex::new(None);
/// The placement the editor last wrote for the selected runtime actor.
static RUNTIME_WRITTEN: Mutex<Option<(u64, [f32; 3])>> = Mutex::new(None);

/// Each frame, on the game's thread: the selected runtime actor.
pub fn track_runtime(actor: Option<u64>) {
    // Attached: where it is in the world, moved through its offset.
    if let Some((a, at)) = actor.and_then(|a| Some((a, attached(a)?))) {
        let written = ATTACHED_WRITTEN.lock().unwrap().filter(|x| x.0 == a).map(|x| x.1);
        let set_by_game = written.zip(read34(at.offset)).is_some_and(|(x, o)| x.iter().zip(&o).any(|(p, q)| (p - q).abs() > 1e-4));
        let now = RuntimePlaced { actor: a, world: transform_of(&at.world), frame: ([0.0; 9], [0.0; 3]), set_by_game, attached: true };
        let mut placed = RUNTIME_PLACED.lock().unwrap();
        let was = placed.filter(|p| p.actor == a).is_some_and(|p| p.set_by_game);
        *placed = Some(RuntimePlaced { set_by_game: now.set_by_game || was, ..now });
        return;
    }
    let now = actor.and_then(|a| {
        let p = runtime_placement(a)?;
        let (local_position, local_rotation, scale) = p.matrices()?;
        let (position, rotation) = (Actor(a).position()?, Actor(a).rotation()?);
        // Only a rotation (finite, determinant 1) and a finite position: else no handles.
        let r = &rotation;
        let det = r[0] * (r[4] * r[8] - r[5] * r[7]) - r[1] * (r[3] * r[8] - r[5] * r[6]) + r[2] * (r[3] * r[7] - r[4] * r[6]);
        if !(det - 1.0).abs().lt(&1e-3) || !position.iter().chain(r).all(|v| v.is_finite()) {
            return None;
        }
        // The frame: rotation R = W * L^T, origin t = w - R * l (rotations without scale).
        let r = mul33(&rotation, &transposed33(&local_rotation));
        let turned = turn(&r, local_position);
        let t = std::array::from_fn(|k| position[k] - turned[k]);
        let written = RUNTIME_WRITTEN.lock().unwrap().filter(|w| w.0 == a).map(|w| w.1);
        let set_by_game = written.is_some_and(|w| (0..3).any(|k| (w[k] - local_position[k]).abs() > 1e-3));
        Some(RuntimePlaced {
            actor: a,
            world: Transform { position, rotation: rotation_angles(rotation), scale },
            frame: (r, t),
            set_by_game,
            attached: false,
        })
    });
    // Once the game has set it back, that stays known while it is selected.
    let mut placed = RUNTIME_PLACED.lock().unwrap();
    let was = placed.filter(|p| Some(p.actor) == actor).is_some_and(|p| p.set_by_game);
    *placed = now.map(|mut n| {
        n.set_by_game |= was;
        n
    });
}

pub fn runtime_placed(actor: u64) -> Option<RuntimePlaced> {
    RUNTIME_PLACED.lock().unwrap().filter(|r| r.actor == actor)
}

/// Moves a runtime actor to `to` in the world: its placement in its own frame, then the actor takes it again, as a
/// moved map entry's does. Not kept: it has no map entry. On the game's thread.
pub fn place_runtime(actor: u64, to: &Transform) {
    // Attached: world = what it hangs from * offset, so the offset that puts it at `to` is offset * world^-1 * to.
    if runtime_placed(actor).is_some_and(|p| p.attached) {
        let Some(at) = attached(actor) else { return };
        let Some(offset) = read34(at.offset) else { return };
        // The world place follows the offset a frame later: while the offset is still the one written, it is the place
        // it was written for, not the one drawn last.
        let written = ATTACHED_WRITTEN.lock().unwrap().filter(|w| w.0 == actor && w.1 == offset).map(|w| w.2);
        let Some(back) = inverse34(&written.unwrap_or(at.world)) else { return };
        let target = matrix_of(to);
        let new = mul34(&mul34(&offset, &back), &target);
        for (k, v) in new.iter().enumerate() {
            crate::guest::memory::write_u32(at.offset + 4 * k as u64, v.to_bits());
        }
        *ATTACHED_WRITTEN.lock().unwrap() = Some((actor, new, target));
        return;
    }
    let (Some(p), Some(placed)) = (runtime_placement(actor), runtime_placed(actor)) else { return };
    let (r, t) = placed.frame;
    let back = transposed33(&r);
    let local_position = turn(&back, std::array::from_fn(|k| to.position[k] - t[k]));
    let local_rotation = mul33(&back, &rotation_matrix(to.rotation));
    let local = Transform { position: local_position, rotation: rotation_angles(local_rotation), scale: to.scale };
    p.set_transform(&local);
    map_edit_pause::moved(p.0);
    *RUNTIME_WRITTEN.lock().unwrap() = Some((actor, local_position));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_offset_puts_an_attached_actor_where_asked() {
        let parent = matrix_of(&Transform { position: [3.0, 1.5, -2.0], rotation: [0.3, -0.8, 0.2], scale: [1.0; 3] });
        let offset = matrix_of(&Transform { position: [0.0, 0.2, 0.05], rotation: [0.0, 0.4, 0.0], scale: [1.0; 3] });
        let world = mul34(&parent, &offset);
        let to = Transform { position: [3.5, 2.0, -1.0], rotation: [0.1, 0.2, 0.3], scale: [1.0; 3] };
        let new = mul34(&mul34(&offset, &inverse34(&world).unwrap()), &matrix_of(&to));
        let got = mul34(&parent, &new);
        let want = matrix_of(&to);
        assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-4), "{got:?} vs {want:?}");
    }
}
