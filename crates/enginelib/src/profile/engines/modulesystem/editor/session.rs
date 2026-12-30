// Edit mode: what the editor does to the running game while it is used. It is all taken when the editor is opened (the
// free camera, with which time stands still and everything is where the map has it, and what else of the game's is in the
// way) and given back when it is closed.

use super::debug_draw;
use crate::profile::engines::modulesystem::engine::actor::load_around;
use crate::profile::engines::modulesystem::engine::banc::live_edits;
use crate::profile::engines::modulesystem::engine::debug::debug_camera;
use crate::profile::engines::modulesystem::engine::system::map_edit_pause;
use std::sync::Mutex;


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
    crate::host::input::take_controller(false);
    debug_camera::fly(None);
    load_around::around_camera(false);
    map_edit_pause::freeze(false);
    debug_draw::select(None);
    super::depths_light::set(false);
    if debug_camera::free() == Some(true) {
        debug_camera::set_free(false);
    }
    if crate::profile::debug_camera() == Some(true) {
        crate::profile::set_debug_camera(false);
    }
}

/// Each frame the editor is open.
pub fn update() {
    let mut s = SESSION.lock().unwrap();
    if s.camera {
        match debug_camera::free() {
            Some(false) => {
                debug_camera::set_free(true);
                s.camera = false;
            }
            Some(true) => s.camera = false,
            None => {}
        }
    }
    if s.place && map_edit_pause::frozen() {
        s.place = false;
        crate::profile::game_thread::post(live_edits::put_all_back);
    }
}

