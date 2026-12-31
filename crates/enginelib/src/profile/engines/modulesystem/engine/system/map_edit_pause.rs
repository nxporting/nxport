// Freeze: the world stands still while the map is edited. A pause type of the editor's own is added to the game's
// (PauseMgr::add_type) and stops the world while what is near goes on loading; a slow motion of its own has time all but
// stand still (sp_step_rate_mgr). An actor whose pause group a pause stops is made but neither started nor drawn until that
// ends, and is drawn where it was wherever it is put: those waiting to start are taken out of their groups until they
// start, and those moved until time runs again.

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr;
use crate::profile::engines::modulesystem::engine::framework::sp_step_rate_mgr;
use crate::profile::engines::modulesystem::engine::system::pause_mgr::PauseMgr;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;

/// Where a version's game has a pause type for its developers (Splatoon 3 1.0.0's DebugPause in its PauseConfig), the
/// editor freezes the world with it; else (none given) with a type of its own (PAUSE, what it stops: STOPS).
pub enum EditorPause {
    Game(&'static CStr),
}

pub static EDITOR_PAUSE: crate::profile::given::Given<EditorPause> = crate::profile::given::Given::new();

/// The editor's pause type, and what it stops.
const PAUSE: &CStr = c"MapEditPause";
const STOPS: [&CStr; 18] = [
    c"Custom_ASGlobalFrame",
    c"Custom_ActorCalcExceptFarDelete",
    c"Custom_AllowStartScript",
    c"Custom_AmiiboMgr",
    c"Custom_AutoPlacementMgr",
    c"Custom_AutoSaveCount",
    c"Custom_ChallengeFollowerMgr",
    c"Custom_Chemical",
    c"Custom_CompanionMgrSummon",
    c"Custom_CraftSignboardMgr",
    c"Custom_DragonMgr",
    c"Custom_EnergyGaugeMgr",
    c"Custom_Footprint",
    c"Custom_GameBalance",
    c"Custom_PhysicsUpdateWorld",
    c"Custom_PlayReportCount",
    c"Custom_TimerMgr",
    c"Custom_WorldMgr",
];

/// The editor's slow motion, and how fast time goes in it.
const SLOW: &CStr = c"MapEdit";
const RATE: f32 = 0.001;

/// The pause types the game asks for while it goes to another place. (LoadingPause is also asked for where it only waits
/// for what is around.)
const GOING_ELSEWHERE: [&CStr; 2] = [c"SceneTransition", c"SceneBeginning"];

/// The pause type the game (Tears of the Kingdom) asks for while it puts the world back as placed. It makes the actors
/// again behind a loading screen, which waits for what the editor's own pause stops: the editor's lets go meanwhile.
const RESETS: &CStr = c"ResetGimmick";

fn game_resets() -> bool {
    static HASH: OnceLock<u32> = OnceLock::new();
    let Some(hash) = HASH.get().copied().or_else(|| PauseMgr::hash(RESETS).map(|h| *HASH.get_or_init(|| h))) else { return false };
    PauseMgr::instance().is_some_and(|m| m.is_asked(hash))
}

/// Whether the world stands still, and whether the editor wants it to.
static FROZEN: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicBool = AtomicBool::new(false);

pub fn frozen() -> bool {
    FROZEN.load(Ordering::Relaxed)
}

/// Whether the world can be made to stand still.
pub fn available() -> bool {
    crate::profile::engines::modulesystem::engine::system::pause_mgr::AT.get().is_some()
}

/// Wants the world to stand still, or no more.
pub fn freeze(on: bool) {
    if available() && WANTED.swap(on, Ordering::Relaxed) != on {
        crate::profile::game_thread::post(apply);
    }
}

/// Whether the world is to stand still now: as wanted. It stands still on, after the editor lets go, while what was loaded
/// around the player is not back (he would stand over ground that is not there). On the game's main thread.
fn to_freeze() -> bool {
    let wanted = WANTED.load(Ordering::Relaxed) || (frozen() && crate::profile::engines::modulesystem::engine::actor::load_around::player_area_pending());
    wanted && !game_resets()
}

/// Has it so. On the game's thread, in its module calc (`game_thread::post`).
fn apply() {
    let on = to_freeze();
    if frozen() == on {
        return;
    }
    let pause = match EDITOR_PAUSE.get() {
        Some(EditorPause::Game(name)) => *name,
        _ => PAUSE,
    };
    let (Some(mgr), Some(hash)) = (PauseMgr::instance(), PauseMgr::hash(pause)) else { return };
    // The pause first: the slower steps are asked for only once it holds, so a pause that cannot be had leaves the game
    // as it was.
    if on {
        // A pause type of the game's (its developers'): asked for as it is; else the editor's own, added with what it
        // stops.
        let own = !matches!(EDITOR_PAUSE.get(), Some(EditorPause::Game(_)));
        if own {
            let Some(stops) = STOPS.iter().map(|t| PauseMgr::hash(t)).collect::<Option<Vec<_>>>() else { return };
            if mgr.add_type(hash, &stops).is_none() {
                return;
            }
        }
        if mgr.request(hash).is_none() {
            return;
        }
    } else {
        mgr.release(hash);
    }
    if let Some(slow) = sp_step_rate_mgr::SpStepRateMgr::instance() {
        if !on || slow.add_type(SLOW, RATE).is_some() {
            slow.ask(SLOW, on);
        }
    }
    FROZEN.store(on, Ordering::Relaxed);
}

/// Whether the game is going to another place (the free camera lets go then: what it loads is around the player). On the
/// game's main thread.
pub fn game_goes_elsewhere() -> bool {
    static HASHES: OnceLock<[u32; 2]> = OnceLock::new();
    let hashes = match HASHES.get() {
        Some(h) => h,
        None => {
            let h = GOING_ELSEWHERE.map(PauseMgr::hash);
            let (Some(a), Some(b)) = (h[0], h[1]) else { return false };
            HASHES.get_or_init(|| [a, b])
        }
    };
    PauseMgr::instance().is_some_and(|m| hashes.iter().any(|&h| m.is_asked(h)))
}

/// An actor taken out of its pause groups: its PreActor, the groups, and whether it was moved.
struct TakenOut {
    pre_actor: u64,
    groups: [u32; 2],
    moved: bool,
}

static TAKEN_OUT: Mutex<BTreeMap<Actor, TakenOut>> = Mutex::new(BTreeMap::new());
/// Actors that go on, with their PreActors.
static GO_ON: Mutex<BTreeMap<Actor, u64>> = Mutex::new(BTreeMap::new());

/// Each frame: actors waiting to start and moved ones go on while the world stands still; the rest get their groups back.
pub fn update() {
    if to_freeze() != frozen() {
        crate::profile::game_thread::post(apply);
    }
    let mut taken_out = TAKEN_OUT.lock().unwrap();
    let frozen = frozen();
    taken_out.retain(|&actor, t| {
        if !is(actor, t.pre_actor) {
            return false;
        }
        let runs = frozen && (t.moved || actor.is_made());
        if !runs {
            actor.set_pause_groups(t.groups);
        }
        if runs && t.moved {
            follow(actor);
        }
        runs
    });
    let mut go_on = GO_ON.lock().unwrap();
    if !frozen {
        // Those that still want to say so again.
        return go_on.clear();
    }
    go_on.retain(|&actor, &mut pre_actor| is(actor, pre_actor));
    for (&actor, &pre_actor) in go_on.iter() {
        take_out(&mut taken_out, actor, pre_actor, true);
    }
    for actor in ActorMgr::instance().map(|m| m.changing()).unwrap_or_default() {
        let Some(pre_actor) = actor.pre_actor().filter(|&p| is(actor, p)) else { continue };
        if actor.is_made() {
            take_out(&mut taken_out, actor, pre_actor, false);
        }
    }
}

/// Has an actor go on, should the world stand still. Its own update says so each time, before.
pub fn goes_on(actor: u64) {
    let actor = Actor(actor);
    if let Some(pre_actor) = actor.pre_actor() {
        GO_ON.lock().unwrap().insert(actor, pre_actor);
    }
}

/// Has the actor of a PreActor that was moved drawn where it is now, should the world stand still.
pub fn moved(pre_actor: u64) {
    let Some(actor) = PreActor(pre_actor).actor().map(Actor).filter(|a| a.is_awake()) else { return };
    if frozen() {
        take_out(&mut TAKEN_OUT.lock().unwrap(), actor, pre_actor, true);
    }
}

fn take_out(taken_out: &mut BTreeMap<Actor, TakenOut>, actor: Actor, pre_actor: u64, moved: bool) {
    if let Some(t) = taken_out.get_mut(&actor) {
        t.moved |= moved;
        return;
    }
    if let Some(groups) = actor.pause_groups() {
        actor.set_pause_groups([0; 2]);
        taken_out.insert(actor, TakenOut { pre_actor, groups, moved });
    }
}

/// A moved actor's model goes where the actor is, where the pause also holds the models (the game's model job then still
/// takes a model's update request): its world matrix from the actor's rotation and place, as the actor's own copy to its
/// model makes it.
fn follow(actor: Actor) {
    use crate::profile::libs::gsys::model_scene;
    if model_scene::MODEL_AT.get().is_none() {
        return;
    }
    let (Some(p), Some(r), Some(model)) = (actor.position(), actor.rotation(), crate::profile::engines::modulesystem::engine::model::drawn_object::actor_model(actor.0)) else { return };
    let matrix = std::array::from_fn(|i| if i % 4 == 3 { p[i / 4] } else { r[i / 4 * 3 + i % 4] });
    model_scene::Model(model).request_update(&matrix);
}

fn is(actor: Actor, pre_actor: u64) -> bool {
    PreActor(pre_actor).actor() == Some(actor.0)
}
