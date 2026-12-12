// ModuleSystem's slow motion. How fast time goes for each group of things is in a table of the game's, by type of slow
// motion (HitStop, Bow, EventSlow1, ...); of those asked for, the slowest goes.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::editor::{read_u32, read_u64, readable};

/// The type the editor asks for, which is added to the game's, and how fast time goes then. (The game takes none of 0: it
/// divides by it.)
const TYPE: &std::ffi::CStr = c"MapEdit";
const RATE: f32 = 0.001;

/// The manager: its types (count, array).
const TYPE_COUNT: u64 = 0x8;
const TYPES: u64 = 0x10;

#[derive(Clone, Copy)]
#[repr(C)]
struct Type {
    name: u64,
    /// Asked for while this is not 0 (the top bits are for how many frames yet, where it is for some).
    asked: u32,
    rates: [f32; 16],
    _end: u32,
}

/// Asks for the editor's type, or asks no more. `mgr` points at the static pointer to the manager.
pub fn slow(mgr: u64, on: bool) -> Option<()> {
    static OURS: AtomicU64 = AtomicU64::new(0);
    let mgr = read_u64(mgr).and_then(read_u64).filter(|&m| m != 0)?;
    let (count, first) = (read_u32(mgr + TYPE_COUNT)?.min(64) as usize, read_u64(mgr + TYPES)?);
    if !readable(first, (count * size_of::<Type>()) as u64) {
        return None;
    }
    // SAFETY: the game's live manager and its array, which is never changed or let go of once made.
    unsafe {
        let mut types = std::slice::from_raw_parts(first as *const Type, count).to_vec();
        if OURS.load(Ordering::Relaxed) != first {
            types.push(Type { name: TYPE.as_ptr() as u64, asked: 0, rates: [RATE; 16], _end: 0 });
            let types = types.leak();
            // The game looks through them on other threads: never past the end of either.
            (*((mgr + TYPES) as *const AtomicU64)).store(types.as_ptr() as u64, Ordering::SeqCst);
            (*((mgr + TYPE_COUNT) as *const AtomicU32)).store(types.len() as u32, Ordering::SeqCst);
            OURS.store(types.as_ptr() as u64, Ordering::Relaxed);
        }
        let ours = OURS.load(Ordering::Relaxed);
        let last = read_u32(mgr + TYPE_COUNT)? as u64 - 1;
        let asked = ours + last * size_of::<Type>() as u64 + std::mem::offset_of!(Type, asked) as u64;
        (*(asked as *const AtomicU32)).store(on as u32, Ordering::SeqCst);
    }
    Some(())
}
