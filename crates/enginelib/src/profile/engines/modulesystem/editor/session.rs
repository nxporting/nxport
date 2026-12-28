// Edit mode: what the editor does to the running game while it is used. It is all taken when the editor is opened (the
// free camera, with which time stands still and everything is where the map has it, and what else of the game's is in the
// way) and given back when it is closed.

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
    super::with(|b| {
        b.fly_camera(None);
        b.load_around_camera(false);
        b.freeze(false);
        b.mark_selected(None);
        b.light_depths(false);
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

