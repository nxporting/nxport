// The HUD, hidden while the editor is used, as the game's scripts hide it (Sequence/SetVisibleHUD, CloseHUD): its screens
// are made invisible one by one. What else the game shows (menus, messages, movies) it goes on showing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::editor::{read_u32, read_u64, readable_exec};

/// The screens the scripts name.
const SCREENS: [&std::ffi::CStr; 28] = [
    c"AppMap_00",
    c"AttentionBalloon_00",
    c"AttentionLockOn_00",
    c"BalloonMessage_00",
    c"BossLife_00",
    c"CameraPointer_00",
    c"Challenge_00",
    c"CtrlGuide_00",
    c"DoCommand_00",
    c"EnemyInfo_00",
    c"GetWindow_00",
    c"HorseGauge_00",
    c"InstantTips_00",
    c"InstantTipsWithPict_00",
    c"Location_00",
    c"NumDisplay_00",
    c"NumDisplaySecond_00",
    c"PickUp_00",
    c"PlacementShopInfo_00",
    c"Pointer_00",
    c"ReverseRecorderGauge_00",
    c"SimpleInfo_00",
    c"PlayerStatus_00",
    c"PlayerStatus3D_00",
    c"EnvironmentInfo_00",
    c"ActionGuide_00",
    c"AttachTargetSelectCommand_00",
    c"Timer_00",
];

/// Where the game's are (main + offset).
pub struct Addrs {
    /// Points at the static pointer to the screens' manager.
    pub screens: usize,
    /// The hash of a name: (name, seed)
    pub hash: usize,
}

/// Where a version keeps what this reads (offsets), given by the game's profile: the manager's screens (count, array),
/// and what finds one's place among them by its name's hash (and that method's vtable offset); a screen's visibility.
pub struct Layout {
    pub count: u64,
    pub array: u64,
    pub finder: u64,
    pub method_find: u64,
    pub visible: u64,
}

static ADDRS: OnceLock<(Addrs, Layout)> = OnceLock::new();

/// The layout given; asked for only once it is installed.
fn l() -> &'static Layout {
    &ADDRS.get().expect("editor_hud: not installed").1
}
/// Whether the HUD stays while the editor is used, and the screens hidden now.
static SHOWN: AtomicBool = AtomicBool::new(false);
static HIDDEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn install(addrs: Addrs, layout: Layout) {
    if ADDRS.set((addrs, layout)).is_ok() {
        crate::editor::game_thread::each_frame(update);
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
    let hide = crate::editor::is_active() && !shown();
    if !hide && hidden.is_empty() {
        return;
    }
    let Some((a, _)) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let Some(mgr) = read_u64((base + a.screens) as u64).and_then(read_u64).filter(|&m| m != 0) else { return };
    if !hide {
        for at in hidden.drain(..) {
            set_visible(mgr, at, true);
        }
        return;
    }
    static HASHES: OnceLock<[u32; SCREENS.len()]> = OnceLock::new();
    // SAFETY: the game's function, of its own kind of string.
    let hash = |name: &std::ffi::CStr| unsafe { crate::guest::call(base + a.hash, &[name.as_ptr() as u64, 0]) as u32 };
    let Some(finder) = read_u64(mgr + l().finder).filter(|&f| f != 0) else { return };
    let find = read_u64(finder).and_then(|v| read_u64(v + l().method_find)).filter(|&f| readable_exec(f as usize));
    let Some(find) = find else { return };
    for &hash in HASHES.get_or_init(|| SCREENS.map(hash)) {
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
