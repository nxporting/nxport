// What the editor works with: the running game's editable objects and their fields, where things are placed, how the
// game's picture is seen, and what flies the free camera. ModuleSystemEditor (mod.rs) reads them from the game.

use std::sync::{Arc, Mutex};

/// A live editable object the game exposes (a model unit, a parameter object, a placed actor, …).
pub struct EditorObject {
    /// A stable handle the editor can resolve back to the live object (e.g. a guest address).
    pub id: u64,
    /// What kind of object it is ("ModelUnit", "ParameterObj", "Actor", …).
    pub kind: &'static str,
    /// A human-readable name (an actor's Gyaml, a node name, …).
    pub label: String,
    /// The folders the object sits in, outermost first (the game's own grouping, where it has one).
    pub path: Vec<Folder>,
    /// The icon the game's editor showed for the object, by the game's icon name ("CIRCLE_RED", …).
    pub icon: Option<String>,
    /// The object it is shown under (its id), where a component links the two (worn, bound to, ...).
    pub under: Option<u64>,
}

/// A folder of the object tree, with the icon the game's editor showed for it ("FOLDER_BLUE", …).
#[derive(Clone, PartialEq)]
pub struct Folder {
    pub name: String,
    pub icon: Option<String>,
    /// What the player knows it as, where that is something else.
    pub known_as: Option<String>,
}

/// One field of an object.
pub struct Field {
    pub name: String,
    /// The parameter's name hash, where the field is an agl parameter (it is written through it).
    pub hash: Option<u32>,
    /// What the game's editor called the field, where known.
    pub label: Option<String>,
    /// The range the game's editor gave its slider.
    pub range: Option<(f32, f32)>,
    pub value: FieldValue,
}

#[allow(dead_code)]
#[derive(Debug)]
pub enum FieldValue {
    Bool(bool),
    Int(i64),
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    /// Red, green, blue and alpha.
    Color([f32; 4]),
    Text(String),
    /// A value of another type, shown as text.
    Opaque(String),
}

/// Where an object is: its position, its rotation (radians about x, then y, then z) and its scale.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Transform {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

/// An entry of a loaded map file: its hash, where it is placed, and whether its actor exists now.
pub struct PlacedActor {
    pub hash: u64,
    pub transform: Transform,
    pub spawned: bool,
}

/// The map file an entry is in (a RomFS path), and where that file is placed: a 3x4 matrix, by rows, which the places
/// in the file are relative to (identity for most).
#[derive(Clone)]
pub struct MapEntry {
    pub file: String,
    pub placed: [f32; 12],
}

/// The placement that leaves things where they are.
pub const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

impl Transform {
    /// This place in the world, as seen from something placed at `placed` (a 3x4 matrix, by rows). None if that scales.
    pub fn relative_to(&self, placed: &[f32; 12]) -> Option<Transform> {
        if *placed == IDENTITY {
            return Some(*self);
        }
        let axis = |c: usize| [placed[c], placed[4 + c], placed[8 + c]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for a in 0..3 {
            for b in a..3 {
                if (dot(axis(a), axis(b)) - if a == b { 1.0 } else { 0.0 }).abs() > 1e-3 {
                    return None;
                }
            }
        }
        let from = [0, 1, 2].map(|r| self.position[r] - placed[r * 4 + 3]);
        let turned = rotation_matrix(self.rotation);
        let mut local = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                local[r * 3 + c] = dot(axis(r), [turned[c], turned[3 + c], turned[6 + c]]);
            }
        }
        Some(Transform {
            position: [0, 1, 2].map(|r| dot(axis(r), from)),
            rotation: rotation_angles(local),
            scale: self.scale,
        })
    }
}

impl Transform {
    /// This place of something placed at `placed` (a 3x4 matrix, by rows), in the world; what `relative_to` undoes.
    pub fn in_world(&self, placed: &[f32; 12]) -> Transform {
        if *placed == IDENTITY {
            return *self;
        }
        let local = rotation_matrix(self.rotation);
        let mut turned = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                turned[r * 3 + c] = (0..3).map(|k| placed[r * 4 + k] * local[k * 3 + c]).sum();
            }
        }
        Transform { position: placed_at(placed, self.position), rotation: rotation_angles(turned), scale: self.scale }
    }
}

/// Where a place `p` in a map file placed at `placed` (a 3x4 matrix, by rows) is in the world.
pub fn placed_at(placed: &[f32; 12], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| (0..3).map(|c| placed[r * 4 + c] * p[c]).sum::<f32>() + placed[r * 4 + 3])
}

/// The rotation matrix (by rows) the game makes from a map entry's angles: z * y * x.
pub fn rotation_matrix([x, y, z]: [f32; 3]) -> [f32; 9] {
    let ((sx, cx), (sy, cy), (sz, cz)) = (x.sin_cos(), y.sin_cos(), z.sin_cos());
    [
        cy * cz, sx * sy * cz - cx * sz, cx * sy * cz + sx * sz,
        cy * sz, sx * sy * sz + cx * cz, cx * sy * sz - sx * cz,
        -sy, sx * cy, cx * cy,
    ]
}

/// The angles of a rotation matrix.
pub fn rotation_angles(m: [f32; 9]) -> [f32; 3] {
    let y = (-m[6]).clamp(-1.0, 1.0).asin();
    if m[6].abs() > 0.99999 {
        // y is a right angle: x and z turn about the same axis.
        return [(-m[5]).atan2(m[4]), y, 0.0];
    }
    [m[7].atan2(m[8]), y, m[3].atan2(m[0])]
}

/// How the game's picture is seen: from where, the view's axes (right, up, back; by rows), the tangent of half its field of
/// view up and down, and its aspect.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: [f32; 3],
    pub axes: [f32; 9],
    pub up: f32,
    pub aspect: f32,
}

impl View {
    /// As a sead camera sees: its view matrix (3x4 by rows, the world to the view), where it is, and its projection's
    /// field of view up and down (radians) and aspect.
    pub fn of_camera(matrix: &[f32; 12], eye: [f32; 3], fovy: f32, aspect: f32) -> Option<View> {
        let axes = [0, 1, 2, 4, 5, 6, 8, 9, 10].map(|k| matrix[k]);
        let up = (fovy / 2.0).tan();
        (up > 0.0 && aspect > 0.0 && axes.iter().chain(&eye).all(|v| v.is_finite())).then_some(View { eye, axes, up, aspect })
    }

    fn axis(&self, k: usize) -> [f32; 3] {
        [self.axes[k * 3], self.axes[k * 3 + 1], self.axes[k * 3 + 2]]
    }

    pub fn right(&self) -> [f32; 3] {
        self.axis(0)
    }

    pub fn upward(&self) -> [f32; 3] {
        self.axis(1)
    }

    pub fn ahead(&self) -> [f32; 3] {
        self.axis(2).map(|v| -v)
    }

    /// The way from the eye through a place (x right, y down) in a picture of `size`; a metre ahead for each of its length.
    pub fn ray(&self, [x, y]: [f32; 2], [w, h]: [f32; 2]) -> [f32; 3] {
        let (right, up) = ((x / w * 2.0 - 1.0) * self.up * self.aspect, (1.0 - y / h * 2.0) * self.up);
        let (r, u, a) = (self.axis(0), self.axis(1), self.ahead());
        [0, 1, 2].map(|k| right * r[k] + up * u[k] + a[k])
    }

    /// How far ahead of the eye a place in the world is (negative behind it).
    pub fn distance_ahead(&self, at: [f32; 3]) -> f32 {
        let a = self.ahead();
        (0..3).map(|k| a[k] * (at[k] - self.eye[k])).sum()
    }

    /// Where a place in the world is in a picture of `size`; None behind the eye.
    pub fn project(&self, at: [f32; 3], [w, h]: [f32; 2]) -> Option<[f32; 2]> {
        let d = [0, 1, 2].map(|k| at[k] - self.eye[k]);
        let on = |a: [f32; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let away = on(self.ahead());
        // (Also a point that is not a number: no place in the picture.)
        if !(away >= 0.1) {
            return None;
        }
        let (x, y) = (on(self.axis(0)) / (away * self.up * self.aspect), on(self.axis(1)) / (away * self.up));
        let p = [(x + 1.0) / 2.0 * w, (1.0 - y) / 2.0 * h];
        p.iter().all(|v| v.is_finite()).then_some(p)
    }
}

/// What flies the free camera.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Flight {
    /// Turns it (x right, y up): at 1, as a stick held all the way would.
    pub turn: [f32; 2],
    /// Moves it (x right, y ahead).
    pub go: [f32; 2],
    /// Moves it up, or down.
    pub rise: f32,
    /// Farther from what it looks at, or nearer; the farther, the faster the game moves it.
    pub away: f32,
    /// It turns about what it looks at, not where it is.
    pub orbit: bool,
    /// How many times as fast it goes.
    pub speed: f32,
    /// Several times as fast meanwhile.
    pub fast: bool,
}

/// What a drag does to the free camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CameraDrag {
    Pan,
    Rotate,
    Dolly,
}

struct Listed {
    objects: Arc<Vec<EditorObject>>,
    /// The registry's change count they were listed at.
    at: Option<u64>,
    /// The game has been asked for them.
    asked: bool,
}

static LISTED: Mutex<Option<Listed>> = Mutex::new(None);

/// The live objects, listed again when the game has made or freed an actor since. The game lists them, on its thread.
pub fn live_objects() -> Arc<Vec<EditorObject>> {
    use crate::profile::engines::modulesystem::engine::actor::actor_mgr;
    let Ok(mut listed) = LISTED.lock() else { return Arc::default() };
    let l = listed.get_or_insert_with(|| Listed { objects: Arc::default(), at: None, asked: false });
    let now = actor_mgr::changes();
    if !l.asked && l.at != Some(now) {
        l.asked = true;
        crate::profile::game_thread::post(move || {
            let objects = Arc::new(super::with(|e| e.objects()).unwrap_or_default());
            if let Ok(mut listed) = LISTED.lock() {
                *listed = Some(Listed { objects, at: Some(now), asked: false });
            }
        });
    }
    l.objects.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_give_their_matrix_back() {
        let quarter = std::f32::consts::FRAC_PI_2;
        for a in [[0.0; 3], [0.3, -0.7, 2.5], [-2.9, 1.2, -0.4], [0.5, quarter, 0.2], [0.5, -quarter, 0.2]] {
            let (m, n) = (rotation_matrix(a), rotation_matrix(rotation_angles(rotation_matrix(a))));
            assert!(m.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-3), "{a:?}: {m:?} {n:?}");
        }
    }

    /// What is at a place relative to another is at that place again when put back on it.
    #[test]
    fn relative_places_put_back() {
        let (turn, at) = (rotation_matrix([0.4, -1.1, 2.0]), [100.0, -20.0, 3000.0]);
        let mut placed = [0.0; 12];
        for r in 0..3 {
            placed[r * 4..r * 4 + 3].copy_from_slice(&turn[r * 3..r * 3 + 3]);
            placed[r * 4 + 3] = at[r];
        }
        let t = Transform { position: [103.0, -18.0, 3001.5], rotation: [-0.3, 0.2, 1.0], scale: [1.0, 2.0, 1.0] };
        let local = t.relative_to(&placed).unwrap();
        let (m, l) = (rotation_matrix(t.rotation), rotation_matrix(local.rotation));
        for r in 0..3 {
            let row = &turn[r * 3..r * 3 + 3];
            let back = (0..3).map(|k| row[k] * local.position[k]).sum::<f32>() + at[r];
            assert!((back - t.position[r]).abs() < 1e-2, "{back} {}", t.position[r]);
            for c in 0..3 {
                let back = (0..3).map(|k| row[k] * l[k * 3 + c]).sum::<f32>();
                assert!((back - m[r * 3 + c]).abs() < 1e-3);
            }
        }
        assert_eq!(t.relative_to(&IDENTITY), Some(t));
        placed[0] *= 2.0;
        assert_eq!(t.relative_to(&placed), None);
    }

    #[test]
    fn a_place_in_a_file_is_in_the_world_again() {
        let turn = rotation_matrix([0.4, -1.1, 2.0]);
        let mut placed = [0.0; 12];
        for r in 0..3 {
            placed[r * 4..r * 4 + 3].copy_from_slice(&turn[r * 3..r * 3 + 3]);
            placed[r * 4 + 3] = [100.0, -20.0, 3000.0][r];
        }
        let t = Transform { position: [103.0, -18.0, 3001.5], rotation: [-0.3, 0.2, 1.0], scale: [1.0, 2.0, 1.0] };
        let back = t.relative_to(&placed).unwrap().in_world(&placed);
        assert!(back.position.iter().zip(t.position).all(|(a, b)| (a - b).abs() < 1e-2), "{back:?}");
        let (m, n) = (rotation_matrix(back.rotation), rotation_matrix(t.rotation));
        assert!(m.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}

/// What a click in the game's picture found: an entry of a map file, or an actor the game spawned at run time (no entry;
/// shown, not edited).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Picked {
    Entry(u64),
    Runtime(u64),
}
