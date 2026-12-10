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

/// The map file an entry is in (a RomFS path), and whether the file's transforms are the world's (a map file can be
/// placed somewhere itself).
pub struct MapEntry {
    pub file: String,
    pub in_world: bool,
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
    /// If `addr` begins a run of the game's own reflected parameters (e.g. an agl ParameterList the user navigated to),
    /// the parameters there as read-only fields; empty otherwise. Lets the Memory navigator surface typed, named
    /// parameters at a selected object without the generic editor knowing the game's parameter ABI.
    fn params_at(&self, _addr: u64) -> Vec<Field> {
        Vec::new()
    }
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

static OBJECTS: Mutex<(Option<Instant>, Option<Arc<Vec<EditorObject>>>)> = Mutex::new((None, None));

/// The live objects as listed within the last second or so. Listing them walks all of the game's, so a thread does it, for
/// as long as this keeps being called.
pub fn live_objects() -> Arc<Vec<EditorObject>> {
    let list = {
        let Ok(mut o) = OBJECTS.lock() else { return Arc::default() };
        o.0 = Some(Instant::now());
        o.1.clone().unwrap_or_default()
    };
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let listing = std::thread::Builder::new().name("editor-objects".into()).spawn(|| loop {
            let wanted = OBJECTS.lock().is_ok_and(|o| o.0.is_some_and(|t| t.elapsed() < LIST_EVERY));
            if wanted {
                let list = Arc::new(with(|b| b.objects()).unwrap_or_default());
                if let Ok(mut o) = OBJECTS.lock() {
                    o.1 = Some(list);
                }
            }
            std::thread::sleep(LIST_EVERY);
        });
        if let Err(e) = listing {
            println!("[!] Editor: listing objects: {e}");
        }
    });
    list
}
