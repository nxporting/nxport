// Edit mode: what the editor does to the running game while it is used. It is all taken when the editor is opened (the
// free camera, with which time stands still and everything is where the map has it, and what else of the game's is in the
// way) and given back when it is closed.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::profile::engines::modulesystem::engine::framework::sp_step_rate;
use crate::profile::engines::modulesystem::engine::system::pause_mgr::PauseMgr;


struct Session {
    /// The editor is open.
    open: bool,
    /// The free camera is still to be switched on: there may be none yet.
    camera: bool,
    /// Everything is still to be put in its place, once the world stands still (else what wandered off would wander again).
    place: bool,
    /// The game's switches as they were before, and as they were left in edit mode the last time.
    before: Vec<bool>,
    chosen: Option<Vec<bool>>,
}

static SESSION: Mutex<Session> = Mutex::new(Session { open: false, camera: false, place: false, before: Vec::new(), chosen: None });

/// The editor was opened.
pub fn enter() {
    let mut s = SESSION.lock().unwrap();
    if s.open {
        return;
    }
    let switches = crate::profile::debug_switches();
    s.before = switches.iter().map(|w| (w.get)()).collect();
    let chosen = s.chosen.clone().filter(|c| c.len() == switches.len());
    let chosen = chosen.unwrap_or_else(|| switches.iter().map(|w| w.editing).collect());
    for (w, on) in switches.iter().zip(chosen) {
        (w.set)(on);
    }
    (s.open, s.camera, s.place) = (true, true, true);
}

/// The editor was closed.
pub fn leave() {
    let mut s = SESSION.lock().unwrap();
    if !s.open {
        return;
    }
    let switches = crate::profile::debug_switches();
    s.chosen = Some(switches.iter().map(|w| (w.get)()).collect());
    for (w, &on) in switches.iter().zip(&s.before) {
        (w.set)(on);
    }
    (s.open, s.camera, s.place) = (false, false, false);
    super::with(|b| {
        b.fly_camera(None);
        b.load_around_camera(false);
        b.freeze(false);
        b.mark_selected(None);
        if b.free_camera() == Some(true) {
            b.set_free_camera(false);
        }
        if crate::profile::debug_camera() == Some(true) {
            crate::profile::set_debug_camera(false);
        }
    });
}

/// Each frame the editor is open.
pub fn update() {
    let mut s = SESSION.lock().unwrap();
    if s.camera {
        match super::with(|b| b.free_camera()).flatten() {
            Some(false) => {
                super::with(|b| b.set_free_camera(true));
                s.camera = false;
            }
            Some(true) => s.camera = false,
            None => {}
        }
    }
    if s.place && super::with(|b| b.frozen()).flatten() == Some(true) {
        s.place = false;
        super::with(|b| b.put_all_back());
    }
}

// The freeze: a pause type of the editor's own, added to the game's as the development build had one (PauseMgr::add_type).
// It stops the world while what is near goes on loading; time all but stands still too, for the actors that go on
// (actor_mgr, sp_step_rate).
const FREEZE: &CStr = c"MapEditPause";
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

/// The pause types the game asks for while it goes to another place. (LoadingPause is also asked for where it only waits
/// for what is around.)
const GOING_ELSEWHERE: [&CStr; 2] = [c"SceneTransition", c"SceneBeginning"];

/// Whether the world stands still, and whether the editor wants it to.
static FROZEN: AtomicBool = AtomicBool::new(false);
static WANTS_FROZEN: AtomicBool = AtomicBool::new(false);

pub fn frozen() -> bool {
    FROZEN.load(Ordering::Relaxed)
}

/// Wants the world to stand still, or no more. Returns whether that is new: `freeze` is then to be called on the game's
/// main thread.
pub fn want_frozen(on: bool) -> bool {
    WANTS_FROZEN.swap(on, Ordering::Relaxed) != on
}

/// Has the world stand still as wanted, or go on. `time_rates` points at the static pointer to the slow motion's manager.
/// On the game's main thread.
pub fn freeze(time_rates: usize) {
    let on = WANTS_FROZEN.load(Ordering::Relaxed);
    let (Some(mgr), Some(hash)) = (PauseMgr::instance(), PauseMgr::hash(FREEZE)) else { return };
    if frozen() == on {
        return;
    }
    let base = crate::guest::exec::crash_handler::get_guest_base();
    sp_step_rate::slow((base + time_rates) as u64, on);
    if on {
        let Some(stops) = STOPS.iter().map(|t| PauseMgr::hash(t)).collect::<Option<Vec<_>>>() else { return };
        if mgr.add_type(hash, &stops).is_none() || mgr.request(hash).is_none() {
            return;
        }
    } else {
        mgr.release(hash);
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
