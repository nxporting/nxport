// The host-free "game operations" layer: how the editor reaches the running game's editable objects. The active game
// profile provides a GameEditorBackend; the editor UI (host side) talks only to this trait, and this trait talks only
// to the game (guest memory / guest calls, via RE'd addresses) — never to imgui/host/std::fs. That boundary is what
// keeps the editor convertible to a guest/exefs patch later (work/docs/EDITOR_PLAN.md "Portability boundary").
//
// The game shipped its editor reflection (sead::hostio genMessage / agl ObjectResource) mostly intact; a backend reads
// the live objects those describe. See work/docs/EDITOR_PLAN.md "P1 RE findings".

use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// A live editable object the game exposes (a model unit, a parameter object, a placed actor, …).
pub struct EditorObject {
    /// A stable handle the backend can resolve back to the live object (e.g. a guest address).
    pub id: u64,
    /// What kind of object it is ("ModelUnit", "ParameterObj", "Actor", …).
    pub kind: &'static str,
    /// A human-readable name (an actor's Gyaml, a node name, …).
    pub label: String,
    /// The folders the object sits in, outermost first (the game's own grouping, where it has one).
    pub path: Vec<Folder>,
    /// The icon the game's editor showed for the object, by the game's icon name ("CIRCLE_RED", …).
    pub icon: Option<String>,
}

/// A folder of the object tree, with the icon the game's editor showed for it ("FOLDER_BLUE", …).
#[derive(Clone, PartialEq)]
pub struct Folder {
    pub name: String,
    pub icon: Option<String>,
    /// What the player knows it as, where that is something else.
    pub known_as: Option<String>,
}

/// One editable field of an object. Read-only for now; writing comes with live-apply (P2).
pub struct Field {
    pub name: String,
    /// What the game's editor called the field, where known.
    pub label: Option<String>,
    /// The range the game's editor gave its slider.
    pub range: Option<(f32, f32)>,
    pub value: FieldValue,
}

// Variants are filled in as object types gain editable fields (P1/P2); some are not constructed by a backend yet.
#[allow(dead_code)]
#[derive(Debug)]
pub enum FieldValue {
    Bool(bool),
    Int(i64),
    Float(f32),
    Vec3([f32; 3]),
    Text(String),
    /// A type we can name but do not yet model.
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
    fn axis(&self, k: usize) -> [f32; 3] {
        [self.axes[k * 3], self.axes[k * 3 + 1], self.axes[k * 3 + 2]]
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

    /// Where a place in the world is in a picture of `size`; None behind the eye.
    pub fn project(&self, at: [f32; 3], [w, h]: [f32; 2]) -> Option<[f32; 2]> {
        let d = [0, 1, 2].map(|k| at[k] - self.eye[k]);
        let on = |a: [f32; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let away = on(self.ahead());
        if away < 0.1 {
            return None;
        }
        let (x, y) = (on(self.axis(0)) / (away * self.up * self.aspect), on(self.axis(1)) / (away * self.up));
        Some([(x + 1.0) / 2.0 * w, (1.0 - y) / 2.0 * h])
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
    /// How many times as fast it goes.
    pub speed: f32,
    /// Several times as fast meanwhile.
    pub fast: bool,
}

/// Something of the game's to switch on and off.
pub struct Switch {
    pub label: &'static str,
    pub get: fn() -> bool,
    pub set: fn(bool),
    /// What it is set to once the editor is opened.
    pub editing: bool,
}

/// What a drag does to the free camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CameraDrag {
    Pan,
    Rotate,
    Dolly,
}

/// The game-operations backend a profile implements. Host-free: no imgui, host, or std::fs in an impl of this.
pub trait GameEditorBackend: Send + Sync {
    /// A short line describing what this backend can currently reach (shown when there are no objects yet).
    fn status(&self) -> String {
        String::new()
    }
    /// Enumerate the live editable objects (read-only).
    fn objects(&self) -> Vec<EditorObject>;
    /// The fields of one object, by its id (read-only).
    fn fields(&self, id: u64) -> Vec<Field>;
    /// The placed actor an object id stands for, while its map file is loaded.
    fn placed_actor(&self, _id: u64) -> Option<PlacedActor> {
        None
    }
    /// The loaded map file that has the entry `hash`.
    fn map_entry(&self, _hash: u64) -> Option<MapEntry> {
        None
    }
    /// Place a placed actor somewhere else (queued for the game's main thread).
    fn set_transform(&self, _id: u64, _hash: u64, _transform: Transform) {}
    /// A file of the game's (its RomFS path, without ".zs"), as the game loads it: a mod's in place of its own,
    /// decompressed. On the game's main thread.
    fn file(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
    /// A file in one of the game's archives, loaded as `file` loads.
    fn file_in_archive(&self, _archive: &str, _path: &str) -> Option<Vec<u8>> {
        None
    }
    /// Has the game make room for `size` bytes when it loads the file `path` (as its resource size table names it), at
    /// least. Returns whether it will.
    fn allow_file_size(&self, _path: &str, _size: u32) -> bool {
        false
    }
    /// The scenes whose environment can be switched: (scene id, label, env sets by index and name, the active one).
    fn env_sets(&self) -> Vec<(u64, String, Vec<(u32, String)>, Option<u32>)> {
        Vec::new()
    }
    /// Switch a scene's environment to one of its env sets (queued for the game's main thread).
    fn apply_env_set(&self, _scene: u64, _index: u32) {}
    /// Whether the actors the map editor showed as primitive models (areas, anchors, ...) are drawn; None if the game
    /// has no such drawing.
    fn primitives_shown(&self) -> Option<bool> {
        None
    }
    fn show_primitives(&self, _on: bool) {}
    /// Whether the game is seen from a free camera of the editor's instead of its own; None if it has none.
    fn free_camera(&self) -> Option<bool> {
        None
    }
    /// Switches the free camera (queued for the game's main thread).
    fn set_free_camera(&self, _on: bool) {}
    /// What the game has to switch on and off.
    fn switches(&self) -> &'static [Switch] {
        &[]
    }
    /// Whether the game is drawn from a debug camera, with its own going on as they were; None where it has none.
    fn debug_camera(&self) -> Option<bool> {
        None
    }
    /// Draws the game from the debug camera, or no more (queued for the game's main thread).
    fn set_debug_camera(&self, _on: bool) {}
    /// What flies the free camera from now on, or None to fly it no more (queued for the game's main thread).
    fn fly_camera(&self, _flight: Option<Flight>) {}
    /// Has the game load the world around where the camera is now too, or no more (queued for the game's main thread).
    fn load_around_camera(&self, _on: bool) {}
    /// Adds the entry `hash` to the world, a copy of the entry `from` (queued for the game's main thread).
    fn add_entry(&self, _from: u64, _hash: u64, _transform: Transform) {}
    /// Places the entry `hash` of a map file, whether that is loaded now or later (queued for the game's main thread).
    fn place_entry(&self, _hash: u64, _transform: Transform) {}
    /// Takes an entry out of the world (queued for the game's main thread).
    fn take_out_entry(&self, _hash: u64) {}
    /// Puts an entry of a map file that was taken out of the world back (queued for the game's main thread).
    fn put_back_entry(&self, _hash: u64) {}
    /// The object that an entry added is.
    fn added_entry(&self, _hash: u64) -> Option<u64> {
        None
    }
    /// How the game's picture is seen now.
    fn view(&self) -> Option<View> {
        None
    }
    /// Looks what object is at a place of the game's picture (x right, y up, from -1 to 1) (queued for the game's thread).
    fn pick(&self, _at: [f32; 2]) {}
    /// What `pick` found, once: an object's id, or that there is none there.
    fn picked(&self) -> Option<Option<u64>> {
        None
    }
    /// Has the game's world stand still, or go on (queued for the game's main thread).
    fn freeze(&self, _on: bool) {}
    /// Puts every placed actor that has wandered from its place back there (queued for the game's thread).
    fn put_all_back(&self) {}
    /// Moves the free camera by a drag of (x right, y up) (queued for the game's main thread).
    fn drag_camera(&self, _what: CameraDrag, _by: [f32; 2]) {}
    /// Marks the placed actor (its id and hash) as selected, in the game's view.
    fn mark_selected(&self, _actor: Option<(u64, u64)>) {}
}

static BACKEND: OnceLock<RwLock<Option<Box<dyn GameEditorBackend>>>> = OnceLock::new();

fn slot() -> &'static RwLock<Option<Box<dyn GameEditorBackend>>> {
    BACKEND.get_or_init(|| RwLock::new(None))
}

/// The active game's profile registers its backend here (once, at startup).
pub fn set(backend: Box<dyn GameEditorBackend>) {
    if let Ok(mut g) = slot().write() {
        *g = Some(backend);
    }
}

/// Whether a backend is registered for the running game.
pub fn is_registered() -> bool {
    slot().read().map(|g| g.is_some()).unwrap_or(false)
}

/// Run `f` with the active backend, if one is registered.
pub fn with<R>(f: impl FnOnce(&dyn GameEditorBackend) -> R) -> Option<R> {
    let g = slot().read().ok()?;
    g.as_deref().map(f)
}

/// How often the live objects are listed while something shows them.
const LIST_EVERY: Duration = Duration::from_secs(1);

struct Listed {
    objects: Arc<Vec<EditorObject>>,
    at: Option<Instant>,
    /// The game has been asked for them.
    asked: bool,
}

static LISTED: Mutex<Option<Listed>> = Mutex::new(None);

/// The live objects as listed within the last second or so, while this keeps being called. The game lists them, as it is
/// what changes them.
pub fn live_objects() -> Arc<Vec<EditorObject>> {
    let Ok(mut listed) = LISTED.lock() else { return Arc::default() };
    let l = listed.get_or_insert_with(|| Listed { objects: Arc::default(), at: None, asked: false });
    if !l.asked && l.at.is_none_or(|t| t.elapsed() >= LIST_EVERY) {
        l.asked = true;
        super::game_thread::post(|| {
            let objects = Arc::new(with(|b| b.objects()).unwrap_or_default());
            if let Ok(mut listed) = LISTED.lock() {
                *listed = Some(Listed { objects, at: Some(Instant::now()), asked: false });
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
}
