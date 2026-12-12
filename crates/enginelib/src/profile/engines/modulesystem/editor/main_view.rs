// The main view's depth target, as the game's deferred view pass is given it each frame: the scene's view record names it
// by its place in a memory pool. What is picked and outlined is tested against that target.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::guest::memory::{read_u32, read_u64};

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// A draw context's frame, and that's scene; a scene's view records (count, array); a view record's depth target.
    pub context_frame: u64,
    pub frame_scene: u64,
    pub scene_views: u64,
    pub scene_records: u64,
    pub record_depth: u64,
    /// A texture's place: its offset in the memory pool (low 32 bits), and that NVNmemoryPool.
    pub place_offset: u64,
    pub place_pool: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("main_view: no layout given")
}

/// Where the game's are (main + offset).
pub struct Addrs {
    /// The deferred view pass, main+`pass`(this, w, view, ctx), and the one place that calls it.
    pub pass: usize,
    pub call: usize,
}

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
        let record = read_u64(ctx + l().context_frame).and_then(|f| read_u64(f + l().frame_scene)).and_then(|scene| {
            (read_u32(scene + l().scene_views)? > 0).then_some(())?;
            read_u64(scene + l().scene_records)
        });
        let place = record.map(|r| r + l().record_depth);
        let (offset, pool) = (place.and_then(|p| read_u64(p + l().place_offset)), place.and_then(|p| read_u64(p + l().place_pool)).filter(|&p| p != 0));
        if let (Some(offset), Some(pool)) = (offset, pool) {
            // SAFETY: the NVNmemoryPool the game placed the texture in.
            let gpu = unsafe { crate::nvn::api::hle_nvnMemoryPoolGetBufferAddress(pool as *const _) } + (offset & 0xffff_ffff);
            DEPTH.store(crate::nvn::api::translate_virtual(gpu as usize), Ordering::Relaxed);
        }
    }
    crate::guest::call(PASS.load(Ordering::Relaxed), &[this, w, view, ctx])
}
