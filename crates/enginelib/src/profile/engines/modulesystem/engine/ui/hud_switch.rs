// HUD switch: the HUD hidden, as the games' scripts hide it (TotK's Sequence/SetVisibleHUD, CloseHUD): the screen
// manager's HUD screens (each game names its own, At::names) made invisible one by one, their draw flag cleared (their
// update goes on). Menus, messages and movies still show. The scripts' step for one screen (SeqOneShotSetScreenVisible,
// TotK 1.1.2 main+0x19cb8ac) finds it by its name's hash and writes that flag itself, so there is no function to call.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::guest::memory::{read_u32, read_u64, readable_exec};

/// Whether the HUD is shown (the game's own way), and the screens hidden now.
static SHOWN: AtomicBool = AtomicBool::new(true);
static HIDDEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn install(at: At) {
    if AT.give(at) {
        crate::profile::game_thread::each_frame(update);
    }
}

pub fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

pub fn show(on: bool) {
    SHOWN.store(on, Ordering::Relaxed);
}

/// Each frame: a script may have shown them again.
fn update() {
    let mut hidden = HIDDEN.lock().unwrap();
    let hide = !shown();
    if !hide && hidden.is_empty() {
        return;
    }
    let Some(a) = AT.get() else { return };
    let base = crate::guest::loader::main_base();
    let Some(mgr) = read_u64((base + a.screens) as u64).and_then(read_u64).filter(|&m| m != 0) else { return };
    if !hide {
        for at in hidden.drain(..) {
            set_visible(mgr, at, true);
        }
        return;
    }
    static HASHES: OnceLock<Vec<u32>> = OnceLock::new();
    // SAFETY: the game's function, of its own kind of string.
    let hash = |name: &std::ffi::CStr| unsafe { crate::guest::call(base + a.hash, &[name.as_ptr() as u64, 0]) as u32 };
    let Some(finder) = read_u64(mgr + l().finder).filter(|&f| f != 0) else { return };
    let find = read_u64(finder).and_then(|v| read_u64(v + l().method_find)).filter(|&f| readable_exec(f as usize));
    let Some(find) = find else { return };
    for &hash in HASHES.get_or_init(|| a.names.iter().map(|n| hash(n)).collect()) {
        // SAFETY: a live object's own method.
        let at = unsafe { crate::guest::call(find as usize, &[finder, hash as u64]) } as u32;
        if set_visible(mgr, at, false) && !hidden.contains(&at) {
            hidden.push(at);
        }
    }
}

/// Makes a screen visible, or not. Returns whether that is new.
fn set_visible(mgr: u64, at: u32, on: bool) -> bool {
    if read_u32(mgr + l().count).is_none_or(|count| at >= count) {
        return false;
    }
    let screen = read_u64(mgr + l().array).and_then(|a| read_u64(a + at as u64 * 8)).filter(|&s| s != 0);
    let Some(visible) = screen.map(|s| s + l().visible) else { return false };
    // SAFETY: a live screen's.
    unsafe { std::ptr::replace(visible as *mut u8, on as u8) != on as u8 }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub count: u64,
    pub array: u64,
    pub finder: u64,
    pub method_find: u64,
    pub visible: u64,
    /// Points at the static pointer to the screens' manager.
    pub screens: usize,
    /// The hash of a name: (name, seed)
    pub hash: usize,
    /// The screens that make up the HUD (layout names).
    pub names: &'static [&'static std::ffi::CStr],
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

fn l() -> &'static At {
    AT.get().expect("hud_switch: not given")
}
