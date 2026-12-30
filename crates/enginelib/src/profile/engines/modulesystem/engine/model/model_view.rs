// A live actor's model as the editor shows it: the units of an actor (and the gear it wears) read each frame while a
// panel asks for them, the bones drawn as lines, and the selected bone. The units' own methods are in engine::model::unit.
// On the game's thread.

use std::sync::Mutex;

use crate::profile::engines::modulesystem::engine::model::unit::{self, Bone, Unit};

/// An actor's units as they were at the last frame it was wanted.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub actor: u64,
    pub units: Vec<Unit>,
}

/// The actors asked for (the selected one and the gear it wears): in the UI frame being built, and in the last one
/// finished. The UI and the game run at their own rates: each game frame reads what the last finished UI frame asked
/// for, so a game frame between two UI frames reads the same models.
static WANTED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static ASKED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static MODELS: Mutex<Vec<Model>> = Mutex::new(Vec::new());
static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A UI frame begins (each frame the workspace is drawn): the one before it has asked for all it shows.
pub fn ui_frame() {
    let asked = std::mem::take(&mut *WANTED.lock().unwrap());
    *ASKED.lock().unwrap() = asked;
}

/// Asks for the model of `actor` to be read each game frame; asked again each UI frame it is wanted. On the UI thread.
pub fn want(actor: u64) {
    {
        let mut wanted = WANTED.lock().unwrap();
        if !wanted.contains(&actor) {
            wanted.push(actor);
        }
    }
    if !REFRESHING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::profile::game_thread::each_frame(refresh);
    }
}

/// The model last read, if it is `actor`'s.
pub fn model(actor: u64) -> Option<Model> {
    MODELS.lock().unwrap().iter().find(|m| m.actor == actor).cloned()
}

/// Whether bones are drawn.
pub fn drawing() -> bool {
    !MODELS.lock().unwrap().is_empty()
}

fn refresh() {
    // Not while the workspace is closed: nothing shows them then.
    let actors = if crate::host::workspace::is_active() { ASKED.lock().unwrap().clone() } else { Vec::new() };
    let mut models = Vec::new();
    for actor in actors {
        let units = crate::profile::engines::modulesystem::engine::model::drawn_object::actor_units(actor).into_iter().filter_map(unit::read_unit).collect::<Vec<_>>();
        unit::keep_poses(actor, &units.iter().map(|u| u.unit).collect::<Vec<_>>());
        models.push(Model { actor, units });
    }
    *MODELS.lock().unwrap() = models;
}

/// The bones as lines in the world: each bone to its parent, and which is selected, for the debug drawer.
pub fn lines(selected: Option<(u64, usize)>) -> Vec<([f32; 3], [f32; 3], bool)> {
    let at = |b: &Bone| [b.world[3], b.world[7], b.world[11]];
    let mut lines = Vec::new();
    for u in MODELS.lock().unwrap().iter().flat_map(|m| &m.units) {
        for (i, b) in u.bones.iter().enumerate() {
            let Some(parent) = b.parent.and_then(|p| u.bones.get(p)) else { continue };
            lines.push((at(parent), at(b), selected == Some((u.unit, i))));
        }
    }
    lines
}

/// The bone the editor has selected, to draw.
static SELECTED: Mutex<Option<(u64, usize)>> = Mutex::new(None);

pub fn select(bone: Option<(u64, usize)>) {
    *SELECTED.lock().unwrap() = bone;
}

pub fn selected() -> Option<(u64, usize)> {
    *SELECTED.lock().unwrap()
}

/// The rotation of a 3x4 matrix as angles about x, y, z (radians; the matrix is Rz * Ry * Rx), and back.
pub fn euler(m: &[f32; 12]) -> [f32; 3] {
    let r = |row: usize, col: usize| m[row * 4 + col];
    let sy = -r(2, 0);
    let y = sy.clamp(-1.0, 1.0).asin();
    if sy.abs() < 0.99999 {
        [r(2, 1).atan2(r(2, 2)), y, r(1, 0).atan2(r(0, 0))]
    } else {
        [(-r(1, 2)).atan2(r(1, 1)), y, 0.0]
    }
}

pub fn from_euler(angles: [f32; 3], translation: [f32; 3]) -> [f32; 12] {
    let ([sx, sy, sz], [cx, cy, cz]) = (angles.map(f32::sin), angles.map(f32::cos));
    [
        cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx, translation[0],
        sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx, translation[1],
        -sy, cy * sx, cy * cx, translation[2],
    ]
}

