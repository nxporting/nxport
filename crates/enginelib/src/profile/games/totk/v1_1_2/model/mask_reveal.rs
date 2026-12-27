// The map mask drawn as if every lightroot were activated (TotK 1.1.2): the editor's view of the Depths. The mask's tile
// pass (main+0xbdc1d0, the game's own or mask_tile.rs) fills each tile's uniform block with main+0xbdf1c0 from the list
// of lightroot areas; while shown, that call is made with a copy of the list whose entries all read as activated, so the
// game's entries are never written. A change is drawn by the game's own request to rebuild every tile (main+0x105576c).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

/// main+0xbdf1c0(list, block, index, s0, s1, s2): the uniform block of a tile.
const TILE_BLOCK: usize = 0xbdf1c0;
/// main+0x105576c(mask): the request to redraw every tile.
const UPDATE_ALL: usize = 0x105576c;
/// How much of the list object (this+8 of the mask) the tile block reads: up to the subset bitset's end at +0x3534 and
/// its flag byte there.
const LIST_READS: usize = 0x3538;
const LIST_COUNT: usize = 0x8;
/// The subset filter: a flag byte, and when it is set a bitset by entry id of the entries drawn as activated.
const LIST_FILTER: usize = 0x3534;
const LIST_SUBSET: usize = 0x3514;
const LIST_ENTRIES: usize = 0x10;
/// How much of an entry the tile block reads: its tile (+4), id (+8), shape (+0x10..+0x28) and state (+0x2c).
const ENTRY_READS: usize = 0x30;
const ENTRY_STATE: usize = 0x2c;
/// An entry's state: 0 an activated lightroot, 1 one that is not, 2 an unused slot (skipped).
const ACTIVATED: u32 = 0;
const EMPTY: u32 = 2;

static SHOWN: AtomicBool = AtomicBool::new(false);
static REDRAW: AtomicBool = AtomicBool::new(false);

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

pub fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

/// Shows every area activated (or not); the mask is redrawn at its next update.
pub fn show(on: bool) {
    if SHOWN.swap(on, Ordering::Relaxed) != on {
        REDRAW.store(true, Ordering::Relaxed);
    }
}

type TileBlock = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, f32, f32, f32, f32, f32, f32, f32, f32) -> u64;

/// main+0xbdf1c0: with every area shown activated, the block is made from a copy of the list.
pub(super) unsafe extern "C" fn on_tile_block(list: usize, block: usize, index: usize, _x3: u64, _x4: u64, _x5: u64, _x6: u64, floats: usize) -> u32 {
    if !shown() || INSIDE.get() {
        return 0;
    }
    let base = crate::guest::loader::main_base();
    let count = ((list + LIST_COUNT) as *const i32).read().max(0) as usize;
    let sources = ((list + LIST_ENTRIES) as *const *const *const u8).read();
    let mut entries = vec![[0u64; ENTRY_READS / 8]; count];
    let mut pointers = Vec::with_capacity(count);
    for (k, e) in entries.iter_mut().enumerate() {
        std::ptr::copy_nonoverlapping(sources.add(k).read(), e.as_mut_ptr() as *mut u8, ENTRY_READS);
        let state = (e.as_mut_ptr() as *mut u8).add(ENTRY_STATE) as *mut u32;
        if state.read() != EMPTY {
            state.write(ACTIVATED);
        }
    }
    for e in &entries {
        pointers.push(e.as_ptr() as u64);
    }
    let mut copy = vec![0u64; LIST_READS.div_ceil(8)];
    std::ptr::copy_nonoverlapping(list as *const u8, copy.as_mut_ptr() as *mut u8, LIST_READS);
    let at = copy.as_mut_ptr() as usize;
    if ((at + LIST_FILTER) as *const u8).read() != 0 {
        std::ptr::write_bytes((at + LIST_SUBSET) as *mut u8, 0xff, LIST_FILTER - LIST_SUBSET);
    }
    ((at + LIST_COUNT) as *mut i32).write(count as i32);
    ((at + LIST_ENTRIES) as *mut *const u64).write(pointers.as_ptr());
    let s = |k: usize| ((floats + 8 * k) as *const f32).read();
    INSIDE.set(true);
    let f: TileBlock = std::mem::transmute(base + TILE_BLOCK);
    f(at as u64, block as u64, index as u64, 0, 0, 0, 0, 0, s(0), s(1), s(2), 0.0, 0.0, 0.0, 0.0, 0.0);
    INSIDE.set(false);
    1
}

pub(super) unsafe extern "C" fn on_tile_block_end() -> u32 {
    0
}

/// main+0xbdb6a8(mask, w), the tile loop: a change of what is shown asks the game to redraw every tile first.
pub(super) unsafe extern "C" fn on_tile_loop(mask: usize, _w: usize) -> u32 {
    if REDRAW.swap(false, Ordering::Relaxed) {
        let base = crate::guest::loader::main_base();
        crate::guest::call(base + UPDATE_ALL, &[mask as u64]);
    }
    0
}
