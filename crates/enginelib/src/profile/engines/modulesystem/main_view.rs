// The main view's depth target, as the game's deferred view pass is given it each frame: the scene's view record names it
// by its place in a memory pool. What is picked and outlined is tested against that target.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::editor::{read_u32, read_u64};

/// Where the game's are (main + offset).
pub struct Addrs {
    /// The deferred view pass, main+`pass`(this, w, view, ctx), and the one place that calls it.
    pub pass: usize,
    pub call: usize,
}

/// A draw context's frame, and that's scene; a scene's view records (count, array); a view record's depth target.
const CONTEXT_FRAME: u64 = 0x28;
const FRAME_SCENE: u64 = 0x1ec0;
const SCENE_VIEWS: u64 = 0x8;
const SCENE_RECORDS: u64 = 0x10;
const RECORD_DEPTH: u64 = 0x420;
/// A texture's place: its offset in the memory pool (low 32 bits), and that NVNmemoryPool.
const PLACE_OFFSET: u64 = 0x0;
const PLACE_POOL: u64 = 0x8;

static PASS: AtomicUsize = AtomicUsize::new(0);
/// Where the texture of view 0's depth target is, as of the last frame: its storage.
static DEPTH: AtomicUsize = AtomicUsize::new(0);

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, a: Addrs) {
    const BL: u32 = 0x9400_0000;
    let bl = |to: usize| BL | ((to as i64 - a.call as i64) >> 2) as u32 & 0x03ff_ffff;
    PASS.store(base + a.pass, Ordering::Relaxed);
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, a.call, &[bl(a.pass)], vec![BL], 0, crate::hle!(view_pass(_, _, _, _))) {
        println!("[!] Main view: main+{:#x}: {e}", a.call);
    }
}

/// The storage of the main view's depth target, once the game has drawn one.
pub fn depth_storage() -> Option<u64> {
    Some(DEPTH.load(Ordering::Relaxed) as u64).filter(|&d| d != 0)
}

#[cfg(nx_runtime)]
unsafe extern "C" fn view_pass(this: u64, w: u64, view: u64, ctx: u64) -> u64 {
    if view as u32 == 0 {
        let record = read_u64(ctx + CONTEXT_FRAME).and_then(|f| read_u64(f + FRAME_SCENE)).and_then(|scene| {
            (read_u32(scene + SCENE_VIEWS)? > 0).then_some(())?;
            read_u64(scene + SCENE_RECORDS)
        });
        let place = record.map(|r| r + RECORD_DEPTH);
        let (offset, pool) = (place.and_then(|p| read_u64(p + PLACE_OFFSET)), place.and_then(|p| read_u64(p + PLACE_POOL)).filter(|&p| p != 0));
        if let (Some(offset), Some(pool)) = (offset, pool) {
            // SAFETY: the NVNmemoryPool the game placed the texture in.
            let gpu = unsafe { crate::nvn::api::hle_nvnMemoryPoolGetBufferAddress(pool as *const _) } + (offset & 0xffff_ffff);
            DEPTH.store(crate::nvn::api::translate_virtual(gpu as usize), Ordering::Relaxed);
        }
    }
    crate::guest::call(PASS.load(Ordering::Relaxed), &[this, w, view, ctx])
}
