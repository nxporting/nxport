// What the editor works with: the running game's editable objects and their fields, where things are placed, how the
// game's picture is seen, and what flies the free camera. ModuleSystemEditor (mod.rs) reads them from the game.

use std::sync::{Arc, Mutex};

use crate::profile::libs::sead::transform::Transform;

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

/// An entry of a loaded map file: its hash, where it is placed, and whether its actor exists now.
pub struct PlacedActor {
    pub hash: u64,
    pub transform: Transform,
    pub spawned: bool,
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

/// What a click in the game's picture found: an entry of a map file, or an actor the game spawned at run time (no entry;
/// shown, not edited).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Picked {
    Entry(u64),
    Runtime(u64),
}
