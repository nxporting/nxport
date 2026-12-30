// Component views: an actor's components as the editor shows them, each with its own fields, changed through the
// component's own calls in the game (a gear holder asks for gear, a ModelBind binds). A component may hold other actors
// (the gear its holder made) or be held by one (what a ModelBind binds to): the object tree shows those under it. The
// engine's components are viewed here; a version adds the views of its game's own. On the game's main thread.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::engine::component;
use crate::profile::given::Given;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    /// Numbers that change together (a gear id and its variation).
    Ints(Vec<i64>),
    Bool(bool),
    Text(String),
    /// One of a set of names, by index.
    Choice(usize, &'static [&'static str]),
    Actor(Option<u64>),
    /// 3x4 by rows.
    Matrix([f32; 12]),
}

/// A field: its name (the game's, where it has one), its value, and whether it can be changed: why not, if not.
#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub value: Value,
    pub edit: Result<(), String>,
}

/// A component of an actor as it is now: its name, its fields, the actors it holds and the actor it is held by.
#[derive(Clone, Debug)]
pub struct View {
    pub component: &'static str,
    pub fields: Vec<Field>,
    pub holds: Vec<u64>,
    pub held_by: Option<u64>,
}

/// A kind of component: its view of an actor (None: the actor has none), and a change of one of its fields.
pub struct Viewer {
    pub view: fn(u64) -> Option<View>,
    pub set: fn(u64, &str, &Value) -> Result<(), String>,
}

/// A version's own components.
pub static GAME_VIEWERS: Given<&'static [Viewer]> = Given::new();

fn viewers() -> impl Iterator<Item = &'static Viewer> {
    std::iter::once(&crate::profile::engines::modulesystem::engine::component::model_bind_view::VIEWER).chain(GAME_VIEWERS.get().copied().unwrap_or_default())
}

/// The components of `actor` there are views of.
pub fn views(actor: u64) -> Vec<View> {
    viewers().filter_map(|v| (v.view)(actor)).collect()
}

/// The actor whose components are named, whether a window asked for them since the last read, and what was read.
static WATCHED: AtomicU64 = AtomicU64::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static NAMES: Mutex<(u64, Vec<(usize, String)>)> = Mutex::new((0, Vec::new()));

/// Between two frames, while a window shows them: the names of the watched actor's components.
fn read_names() {
    if !ASKED.swap(false, Ordering::Relaxed) {
        return;
    }
    let actor = WATCHED.load(Ordering::Relaxed);
    let all = component::all(actor).unwrap_or_default();
    // SAFETY: the actor's own components, on the game's thread.
    let label = |c| {
        let own = unsafe { component::name(c) }?;
        Some(match component::class(c).and_then(crate::profile::engines::modulesystem::engine::component::english_names::english) {
            Some(english) => format!("{english}  ({own})"),
            None => own,
        })
    };
    let names = all.into_iter().filter_map(|(slot, c)| Some((slot, label(c)?))).collect();
    *NAMES.lock().unwrap() = (actor, names);
}

/// All of the components of `actor`, by slot and the name each gives itself, once they are read.
pub fn names(actor: u64) -> Vec<(usize, String)> {
    if !STARTED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::between_frames(read_names);
    }
    WATCHED.store(actor, Ordering::Relaxed);
    ASKED.store(true, Ordering::Relaxed);
    let names = NAMES.lock().unwrap();
    if names.0 == actor { names.1.clone() } else { Vec::new() }
}

/// A change: the actor, its component and field, and the values before and after.
#[derive(Clone, Debug)]
pub struct Change {
    pub actor: u64,
    pub component: &'static str,
    pub field: String,
    pub before: Value,
    pub after: Value,
}

/// Changes made, the last last.
static HISTORY: Mutex<Vec<Change>> = Mutex::new(Vec::new());

/// Sets a field of a component of `actor`, through the component's own calls; kept for undo.
pub fn set(actor: u64, component: &str, field: &str, to: Value) -> Result<(), String> {
    let (viewer, view) = viewers().find_map(|v| Some((v, (v.view)(actor).filter(|w| w.component == component)?))).ok_or("it has no such component")?;
    let f = view.fields.iter().find(|f| f.name == field).ok_or("the component has no such field")?;
    f.edit.clone()?;
    (viewer.set)(actor, field, &to)?;
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    HISTORY.lock().unwrap().push(Change { actor, component: view.component, field: field.to_string(), before: f.value.clone(), after: to });
    Ok(())
}

/// Undoes the last change: the field back to its value before, through the same calls.
pub fn undo() -> Result<Change, String> {
    let c = HISTORY.lock().unwrap().pop().ok_or("nothing to undo")?;
    if let Err(e) = set(c.actor, c.component, &c.field, c.before.clone()) {
        HISTORY.lock().unwrap().push(c);
        return Err(e);
    }
    HISTORY.lock().unwrap().pop();
    Ok(c)
}

/// How many changes of fields were made.
static CHANGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What `bound_to` found last: the actor asked about, how many actors were live, the changes made then, the answer.
static BOUND: Mutex<Option<(u64, u32, usize, Vec<(u64, &'static str)>)>> = Mutex::new(None);

/// The live actors one of whose components is held by `actor`, with that component's name. Found again when another
/// actor is asked about, when actors came or went, or when a component was changed here. On the game's thread.
pub fn bound_to(actor: u64) -> Vec<(u64, &'static str)> {
    let Some(mgr) = crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr::instance() else { return Vec::new() };
    let key = (actor, mgr.count().unwrap_or(0), CHANGES.load(std::sync::atomic::Ordering::Relaxed));
    if let Some((a, n, h, found)) = BOUND.lock().unwrap().as_ref() {
        if (*a, *n, *h) == key {
            return found.clone();
        }
    }
    let mut out = Vec::new();
    // SAFETY: the editor draws on the game's main thread.
    unsafe {
        mgr.each(|a| {
            if a.0 != actor {
                for v in views(a.0).into_iter().filter(|v| v.held_by == Some(actor)) {
                    out.push((a.0, v.component));
                }
            }
        });
    }
    *BOUND.lock().unwrap() = Some((key.0, key.1, key.2, out.clone()));
    out
}

/// Which of `actors` each is shown under in the object tree: the one a component of its own is held by, or the one whose
/// component holds it.
pub fn shown_under(actors: &[u64]) -> std::collections::BTreeMap<u64, u64> {
    let listed: std::collections::BTreeSet<u64> = actors.iter().copied().collect();
    let mut under = std::collections::BTreeMap::new();
    for &a in actors {
        for v in views(a) {
            if let Some(by) = v.held_by.filter(|b| *b != a && listed.contains(b)) {
                under.insert(a, by);
            }
            for &held in v.holds.iter().filter(|h| **h != a && listed.contains(h)) {
                under.entry(held).or_insert(a);
            }
        }
    }
    // No loops: an actor under one under itself is shown at the top.
    let looped: Vec<u64> = under.keys().copied().filter(|&a| {
        let (mut up, mut n) = (under.get(&a).copied(), 0);
        while let Some(u) = up {
            if u == a || n > under.len() {
                return true;
            }
            up = under.get(&u).copied();
            n += 1;
        }
        false
    }).collect();
    for a in looped {
        under.remove(&a);
    }
    under
}
