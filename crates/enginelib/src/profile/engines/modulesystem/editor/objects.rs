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
