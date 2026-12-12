// Edit mode: what the editor does to the running game while it is used. All of it is taken here when the editor is opened
// (the free camera, with which time stands still and everything is where the map has it; and what else of the game's is in
// the way), and given back when it is
// closed.

use std::sync::Mutex;

use super::backend;

struct Session {
    /// The editor is open.
    open: bool,
    /// The free camera is still to be switched on: there may be none yet.
    camera: bool,
    /// Frames yet, with it, until everything is put in its place: the world is to stand still by then.
    place_in: Option<u32>,
    /// The game's switches as they were before, and as they were left in edit mode the last time.
    before: Vec<bool>,
    chosen: Option<Vec<bool>>,
}

const PLACE_AFTER: u32 = 10;

static SESSION: Mutex<Session> = Mutex::new(Session { open: false, camera: false, place_in: None, before: Vec::new(), chosen: None });

/// The editor was opened.
pub fn enter() {
    let mut s = SESSION.lock().unwrap();
    if s.open {
        return;
    }
    let switches = backend::with(|b| b.switches()).unwrap_or_default();
    s.before = switches.iter().map(|w| (w.get)()).collect();
    let chosen = s.chosen.clone().filter(|c| c.len() == switches.len());
    let chosen = chosen.unwrap_or_else(|| switches.iter().map(|w| w.editing).collect());
    for (w, on) in switches.iter().zip(chosen) {
        (w.set)(on);
    }
    (s.open, s.camera, s.place_in) = (true, true, Some(PLACE_AFTER));
}

/// The editor was closed.
pub fn leave() {
    let mut s = SESSION.lock().unwrap();
    if !s.open {
        return;
    }
    let switches = backend::with(|b| b.switches()).unwrap_or_default();
    s.chosen = Some(switches.iter().map(|w| (w.get)()).collect());
    for (w, &on) in switches.iter().zip(&s.before) {
        (w.set)(on);
    }
    (s.open, s.camera, s.place_in) = (false, false, None);
    backend::with(|b| {
        b.fly_camera(None);
        b.load_around_camera(false);
        b.freeze(false);
        b.mark_selected(None);
        if b.free_camera() == Some(true) {
            b.set_free_camera(false);
        }
        if b.debug_camera() == Some(true) {
            b.set_debug_camera(false);
        }
    });
}

/// Each frame the editor is open.
pub fn update() {
    let mut s = SESSION.lock().unwrap();
    if s.camera {
        match backend::with(|b| b.free_camera()).flatten() {
            Some(false) => {
                backend::with(|b| b.set_free_camera(true));
                s.camera = false;
            }
            Some(true) => s.camera = false,
            None => {}
        }
    }
    if let Some(frames) = s.place_in.filter(|_| backend::with(|b| b.free_camera()).flatten() == Some(true)) {
        s.place_in = frames.checked_sub(1);
        if frames == 0 {
            backend::with(|b| b.put_all_back());
        }
    }
}
