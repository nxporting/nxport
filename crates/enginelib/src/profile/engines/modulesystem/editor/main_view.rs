// Main view: its depth target and viewport, as the game's deferred view pass is given them each frame (the scene's view
// record names the target by its place in a memory pool). What is picked and outlined is tested against them.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::guest::memory::{read_u32, read_u64};

static PASS: AtomicUsize = AtomicUsize::new(0);
/// Where the texture of view 0's depth target is, as of the last frame: its storage.
static DEPTH: AtomicUsize = AtomicUsize::new(0);
/// The rectangle view 0 is drawn in as of the last frame: x and y, then width and height (f32 bits each).
static VIEWPORT: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

// Hooks: the deferred view pass's one caller now goes through view_pass, which keeps the main view's depth
// target.

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, a: At) {
    AT.give(a);
    let Some(a) = AT.get() else { return };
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

/// The main view's viewport (x, y, width, height), once the game has drawn it.
pub fn viewport() -> Option<(i32, i32, i32, i32)> {
    let (at, size) = (VIEWPORT[0].load(Ordering::Relaxed), VIEWPORT[1].load(Ordering::Relaxed));
    let f = |v: u64| f32::from_bits(v as u32) as i32;
    (size != 0).then(|| (f(at), f(at >> 32), f(size), f(size >> 32)))
}

#[cfg(nx_runtime)]
unsafe extern "C" fn view_pass(this: u64, w: u64, view: u64, ctx: u64) -> u64 {
    if view as u32 == 0 {
        let record = read_u64(ctx + l().context_frame).and_then(|f| read_u64(f + l().frame_scene)).and_then(|scene| {
            (read_u32(scene + l().scene_views)? > 0).then_some(())?;
            read_u64(scene + l().scene_records)
        });
        if let Some(v) = record.map(|r| r + l().record_viewport) {
            // x, y, width, height.
            if let (Some(at), Some(size)) = (read_u64(v), read_u64(v + 8)) {
                VIEWPORT[0].store(at, Ordering::Relaxed);
                VIEWPORT[1].store(size, Ordering::Relaxed);
            }
        }
        let place = record.map(|r| r + l().record_depth);
        let (offset, pool) = (place.and_then(|p| read_u64(p + l().place_offset)), place.and_then(|p| read_u64(p + l().place_pool)).filter(|&p| p != 0));
        if let (Some(offset), Some(pool)) = (offset, pool) {
            // SAFETY: the NVNmemoryPool the game placed the texture in.
            let gpu = unsafe { crate::nvn::api::hle_nvnMemoryPoolGetBufferAddress(pool as *const _) } + (offset & 0xffff_ffff);
            DEPTH.store(crate::nvn::api::translate_virtual(gpu as usize), Ordering::Relaxed);
        }
        // The world's depth is drawn by now: the texture last drawn into at that memory is the world's (others are made
        // over the same memory at other times of the frame).
        // SAFETY: into the command buffer this thread records (the one this pass records into).
        unsafe { crate::nvn::api::record_main_view_depth() };
    }
    crate::guest::call(PASS.load(Ordering::Relaxed), &[this, w, view, ctx])
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// A draw context's frame, and that's scene; a scene's view records (count, array); a view record's depth target.
    pub context_frame: u64,
    pub frame_scene: u64,
    pub scene_views: u64,
    pub scene_records: u64,
    pub record_depth: u64,
    /// A view record's rectangle the view is drawn in (x, y, width, height as floats; the record also has a viewport
    /// at the logical 1280x720, which the draws do not use).
    pub record_viewport: u64,
    /// A texture's place: its offset in the memory pool (low 32 bits), and that NVNmemoryPool.
    pub place_offset: u64,
    pub place_pool: u64,
    /// The deferred view pass, main+`pass`(this, w, view, ctx), and the one place that calls it.
    pub pass: usize,
    pub call: usize,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

fn l() -> &'static At {
    AT.get().expect("main_view: not given")
}
