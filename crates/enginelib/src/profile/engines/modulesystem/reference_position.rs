// The places the game loads the world around. ModuleSystem keeps a few: the first is the player's, and past the first two
// are extra ones, which its cutscenes set to load what they show next. Much is loaded around the first alone, which the
// player's update sets, but not while a cutscene that keeps it runs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::guest::memory::{read_u64, readable_exec};

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// The methods (vtable offsets) of the object that gives them, and theirs.
    pub method_reference_positions: u64,
    pub method_set: u64,
    pub method_try_get: u64,
    pub method_set_extra: u64,
    pub method_clear_extra: u64,
    pub player: u64,
    /// The extra one the player's place is kept as: the last, as the game fills them from the first.
    pub extra: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("reference_position: no layout given")
}

/// Where the game's are (main + offset).
pub struct Addrs {
    /// Points at the static pointer to the actor system, which has them.
    pub owner: usize,
    pub pause: crate::profile::engines::modulesystem::engine::system::pause_mgr::Addrs,
    /// Where the player's update looks at how many cutscenes keep the first one (a count at x27 + 0x88), and skips setting
    /// it: `ldr w8, [x27, #0x88]; adrp x23; ldr x19, [x27, #0x10]; cmp w8, #0; ldr x23, [x23, #..]; b.gt #0x68`.
    pub kept: usize,
    pub kept_code: [u32; 6],
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();
/// Whether the editor has the first one, and the player's place before it did.
static TAKEN: AtomicBool = AtomicBool::new(false);
static PLAYERS: Mutex<[f32; 3]> = Mutex::new([0.0; 3]);

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    let (at, was) = (addrs.kept, addrs.kept_code);
    const MOV_X0_X27: u32 = 0xaa1b_03e0;
    const BL: u32 = 0x9400_0000;
    const CBNZ_W0_68: u32 = 0x3500_0340;
    let [_, adrp, ldr_x19, _, ldr_x23, _] = was;
    let code = vec![MOV_X0_X27, BL, adrp, ldr_x19, ldr_x23, CBNZ_W0_68];
    let hook = crate::hle!(kept(_));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, at, &was, code, 1, hook) {
        println!("[!] Reference position: main+{at:#x}: {e}");
        return;
    }
    if ADDRS.set(addrs).is_ok() {
        crate::profile::game_thread::each_frame(update);
    }
}

/// Whether something other than the player places the first one.
#[cfg(nx_runtime)]
unsafe extern "C" fn kept(manager: u64) -> u32 {
    (TAKEN.load(Ordering::Relaxed) || *((manager + 0x88) as *const i32) > 0) as u32
}

unsafe fn call(object: u64, method: u64, args: &[u64]) -> Option<u64> {
    let f = read_u64(read_u64(object)? + method).filter(|&f| readable_exec(f as usize))?;
    let mut all = vec![object];
    all.extend(args);
    Some(crate::guest::call(f as usize, &all))
}

/// Has the game load the world around `place` instead of the player, and around where the player was too; or around the
/// player again. On the game's main thread.
pub fn set(place: Option<[f32; 3]>) {
    let Some(a) = ADDRS.get() else { return };
    if place.is_some() && crate::profile::engines::modulesystem::engine::system::pause_mgr::loading(a.pause) {
        return;
    }
    let owner = (crate::guest::exec::crash_handler::get_guest_base() + a.owner) as u64;
    let Some(x) = read_u64(owner).and_then(read_u64).and_then(read_u64).filter(|&x| x != 0) else { return };
    let mut players = PLAYERS.lock().unwrap();
    // SAFETY: live objects' own methods, on the thread that runs them.
    unsafe {
        let Some(positions) = call(x, l().method_reference_positions, &[]).filter(|&p| p != 0) else { return };
        match place {
            Some(place) => {
                if !TAKEN.load(Ordering::Relaxed) {
                    let got = call(positions, l().method_try_get, &[players.as_mut_ptr() as u64, l().player]);
                    if got.is_none_or(|g| g & 1 == 0) {
                        return;
                    }
                    TAKEN.store(true, Ordering::Relaxed);
                }
                call(positions, l().method_set, &[place.as_ptr() as u64, l().player]);
                call(positions, l().method_set_extra, &[players.as_ptr() as u64, l().extra]);
            }
            None if TAKEN.swap(false, Ordering::Relaxed) => {
                call(positions, l().method_set, &[players.as_ptr() as u64, l().player]);
                call(positions, l().method_clear_extra, &[l().extra]);
            }
            None => {}
        }
    }
}

/// Between two frames: another place is loaded around the player.
fn update() {
    if TAKEN.load(Ordering::Relaxed) && ADDRS.get().is_some_and(|a| crate::profile::engines::modulesystem::engine::system::pause_mgr::loading(a.pause)) {
        set(None);
    }
}
