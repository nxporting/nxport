// Render targets in CPU-visible memory reach guest memory when the CPU touches them (--rt-guard).
//
// On the Switch the GPU renders into memory the CPU shares. Games read some render targets on the CPU (height maps
// rendered every frame and sampled by game logic) and move others with CPU copies (texture heap compaction), so those
// bytes must be the GPU's. Here render targets live in Metal textures.
//
// Only pools created with CPU access (CPU_CACHED / CPU_UNCACHED) can be read by the CPU at all. When a pass renders
// into a target in such a pool, the target's subresource pages are made inaccessible ("held") and the hold is tagged
// with the submit's last command buffer. Nothing is copied until the CPU touches a held page: a guest access (guest code,
// or our memcpy / memmove / memset on a game thread) waits while the write-back thread waits for that command buffer,
// writes the texels into guest memory in the texture's layout through a second mapping of the pages, and opens them.
// The access is then retried and reads what the GPU rendered, as on the Switch.
//
// Host code never waits (a game thread inside our HLE code, or an engine thread, may hold a lock the producing submit
// needs): its fault opens that page and turns the hold eager, written back as soon as its command buffer completes.
// Engine reads go through report_guard::engine_ptr / rt_guard::guest_copy, which use the second mapping. Holds not
// touched for AGE frames are written back in the background and end; pool release drops the holds inside it.
// Write-tracked pages keep their tracking: this handler runs first, and opened pages get dirty_track's protection back.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLCommandBuffer, MTLCommandBufferStatus, MTLOrigin, MTLRegion, MTLResource, MTLSize, MTLStorageMode, MTLTexture,
    MTLTextureType,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::Tex;
use crate::nvn::api::NvnTexture;

const PAGE: usize = 0x4000;
const SLOTS: usize = 512;
/// Serial of a hold whose submit has not finished yet.
const UNASSIGNED: u64 = u64::MAX;

const FREE: u8 = 0;
const HELD: u8 = 1;

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::settings::get().graphics.rt_guard)
}

thread_local! {
    /// Inside an access of guest memory made for guest code (our memcpy / memmove / memset replacements) that holds no
    /// engine lock: its faults wait like guest code. Atomic:
    /// only the signal handler reads it, and a plain store before a libc call that cannot see it may be optimized away.
    static GUEST_COPY: AtomicBool = const { AtomicBool::new(false) };
}

/// Marks the current thread as accessing guest memory for guest code, holding no engine lock, until the guard is dropped.
pub(crate) fn guest_access_scope() -> impl Drop {
    struct Scope(bool);
    impl Drop for Scope {
        fn drop(&mut self) {
            std::sync::atomic::compiler_fence(Ordering::SeqCst);
            GUEST_COPY.with(|e| e.store(self.0, Ordering::Relaxed));
        }
    }
    let old = GUEST_COPY.with(|e| e.swap(true, Ordering::Relaxed));
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
    Scope(old)
}

// Slot table. The signal handler reads the atomics only.
static STATE: [AtomicU8; SLOTS] = [const { AtomicU8::new(FREE) }; SLOTS];
/// Page-aligned guest range [START, END) of the held subresource.
static START: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static END: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
/// The subresource's own bytes (START / END are its pages, which neighbouring levels and layers can share).
static BSTART: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static BEND: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
/// Second mapping of the range (engine access and write-back).
static ALIAS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static SERIAL: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
/// A guest access waits for this slot's write-back.
static REQ: [AtomicU8; SLOTS] = [const { AtomicU8::new(0) }; SLOTS];
/// Set while write_back copies the slot's rendering into guest memory: a supersede that ends the hold waits for it, so
/// the older rendering never lands after the newer data.
static WRITING: [AtomicU8; SLOTS] = [const { AtomicU8::new(0) }; SLOTS];
/// Presented frame the slot was last held in.
static FRAME: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
/// Holds not touched for this many frames are written back in the background and end (render-once targets would
/// otherwise keep their slots, and engine lookups scan the table).
const AGE: u64 = 30;
/// Ranges whose hold ended recently (a fault racing with the opening is retried; see `fault`). Whole ranges: a ring of
/// pages would keep only a hold's first pages, and a thread faulting further into a large hold as it ended would be
/// reported as a crash.
const RECENT: usize = 64;
static RECENT_START: [AtomicUsize; RECENT] = [const { AtomicUsize::new(0) }; RECENT];
static RECENT_END: [AtomicUsize; RECENT] = [const { AtomicUsize::new(0) }; RECENT];
static RECENT_NEXT: AtomicUsize = AtomicUsize::new(0);

/// Records [start, end) as recently opened (signal-safe: a reader sees a range only once both ends are stored).
fn remember_opened(start: usize, end: usize) {
    let k = RECENT_NEXT.fetch_add(1, Ordering::Relaxed) % RECENT;
    RECENT_START[k].store(0, Ordering::Release);
    RECENT_END[k].store(end, Ordering::Release);
    RECENT_START[k].store(start, Ordering::Release);
}

/// Whether `page` lies in a range opened recently (signal-safe).
fn recently_opened(page: usize) -> bool {
    (0..RECENT).any(|k| {
        let s = RECENT_START[k].load(Ordering::Acquire);
        let e = RECENT_END[k].load(Ordering::Acquire);
        s != 0 && page >= s && page < e && RECENT_START[k].load(Ordering::Acquire) == s
    })
}
thread_local! {
    static LAST_RETRY: Cell<usize> = const { Cell::new(0) };
}
/// Guest accesses per slot since the last statistics line (--log-rt-writeback).
static GUEST_READ: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static HIGH: AtomicUsize = AtomicUsize::new(0);
/// Slots held now (engine fast paths skip every lookup while it is 0).
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Every held range lies in [LO, HI) (widened on hold, never narrowed: a quick reject for engine lookups).
/// Aliases of reused slots (address, size, frame), deallocated two frames after reuse.
static RETIRED: Mutex<Vec<(usize, usize, u64)>> = Mutex::new(Vec::new());
static LO: AtomicUsize = AtomicUsize::new(usize::MAX);
static HI: AtomicUsize = AtomicUsize::new(0);
/// Holds covering each page, counted per page index modulo COUNTS: lookups (engine_ptr, held) skip the slot scan for
/// pages no hold covers (the engine reads uniform, index and vertex data through engine_ptr for every draw).
const COUNTS: usize = 1 << 16;
static PAGE_HOLDS: [AtomicU16; COUNTS] = [const { AtomicU16::new(0) }; COUNTS];

fn page_holds(page: usize) -> &'static AtomicU16 {
    &PAGE_HOLDS[(page / PAGE) & (COUNTS - 1)]
}

fn count_holds(start: usize, end: usize, add: bool) {
    let mut p = start;
    while p < end {
        if add {
            page_holds(p).fetch_add(1, Ordering::AcqRel);
        } else {
            page_holds(p).fetch_sub(1, Ordering::AcqRel);
        }
        p += PAGE;
    }
}

/// Per slot: an engine access opened some of its pages (the next hold of it protects them again).
static OPENED: [AtomicU8; SLOTS] = [const { AtomicU8::new(0) }; SLOTS];
/// A guest thread waits for a write-back (the write-back thread polls fast while set).
static GUEST_WAITING: AtomicUsize = AtomicUsize::new(0);

/// What the write-back needs (never touched by the signal handler).
struct Payload {
    tex: Tex,
    t: NvnTexture,
    level: usize,
    layer: usize,
    /// The submit's last command buffer (its status says when the rendering is done; the executor's completed serial
    /// only advances at the next submit, which the waiting game thread may be holding back).
    cb: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}
unsafe impl Send for Payload {}

static TABLE: Mutex<Vec<Option<Payload>>> = Mutex::new(Vec::new());
/// Slots held since the last render pass began (their own pass is still to come), slots of the pass being encoded, and
/// slots whose pass has ended but whose command buffer is not queued yet: a hold waits for the command buffer holding the
/// end of the pass that rendered it. Targets are bound, and held, before the pass ahead of theirs ends.
static OPEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static IN_PASS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static CLOSED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

static HOLDS: AtomicU64 = AtomicU64::new(0);

/// Guest bytes [start, end) a rendering reached only in Metal: no hold was made for it (no free slot, no alias), or its
/// hold ended without a write-back while other data did not replace those bytes (the guest's wait timed out, a newer
/// write covered only part of the hold). Guest memory there is not the texture's; a later write-back of the same bytes
/// clears the entry. Slots are claimed by compare-and-swap (the fault handler adds entries); when none is free,
/// UNWRITTEN_LOST says that some such bytes are not listed, and no memory counts as reproduced any more.
const UNWRITTEN: usize = 256;
static UNWRITTEN_START: [AtomicUsize; UNWRITTEN] = [const { AtomicUsize::new(0) }; UNWRITTEN];
static UNWRITTEN_END: [AtomicUsize; UNWRITTEN] = [const { AtomicUsize::new(0) }; UNWRITTEN];
static UNWRITTEN_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Records [start, end) as rendered but not in guest memory (signal-safe).
fn mark_unwritten(start: usize, end: usize) {
    if start >= end {
        return;
    }
    for i in 0..UNWRITTEN {
        if UNWRITTEN_START[i].compare_exchange(0, start, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            UNWRITTEN_END[i].store(end, Ordering::Release);
            return;
        }
    }
    if !UNWRITTEN_LOST.swap(true, Ordering::AcqRel) {
        println!("[!] rt-guard: more renderings missing from guest memory than can be listed; GPU-written textures stay Metal's");
    }
}

/// [start, end) now holds what was rendered there (a write-back) or newer data: entries inside it end.
fn clear_unwritten(start: usize, end: usize) {
    for i in 0..UNWRITTEN {
        let (s, e) = (UNWRITTEN_START[i].load(Ordering::Acquire), UNWRITTEN_END[i].load(Ordering::Acquire));
        if s != 0 && e != 0 && s >= start && e <= end {
            UNWRITTEN_END[i].store(0, Ordering::Release);
            UNWRITTEN_START[i].store(0, Ordering::Release);
        }
    }
}

/// Whether guest memory [addr, addr+len) holds everything the GPU rendered into it: no hold is waiting for its
/// write-back there and no rendering is known to have missed it.
pub(crate) fn reproduced(addr: usize, len: usize) -> bool {
    if UNWRITTEN_LOST.load(Ordering::Acquire) || overlaps_held(addr, len) {
        return false;
    }
    !(0..UNWRITTEN).any(|i| {
        let (s, e) = (UNWRITTEN_START[i].load(Ordering::Acquire), UNWRITTEN_END[i].load(Ordering::Acquire));
        s != 0 && s < addr + len && e > addr
    })
}
/// Game-thread waits of the current frame for the journal (page, pc, microseconds), written in the signal handler.
const WAIT_LOG: usize = 64;
static WAIT_LOG_N: AtomicU64 = AtomicU64::new(0);
static WAIT_LOG_SEEN: AtomicU64 = AtomicU64::new(0);
static WAIT_LOG_PAGE: [AtomicUsize; WAIT_LOG] = [const { AtomicUsize::new(0) }; WAIT_LOG];
static WAIT_LOG_PC: [AtomicUsize; WAIT_LOG] = [const { AtomicUsize::new(0) }; WAIT_LOG];
static WAIT_LOG_US: [AtomicU64; WAIT_LOG] = [const { AtomicU64::new(0) }; WAIT_LOG];
/// Engine reads of held pages under --watch-size, reported at the frame's end.
const WATCH_READ_LOG: usize = 64;
static WATCH_READ_N: AtomicU64 = AtomicU64::new(0);
static WATCH_READ_SEEN: AtomicU64 = AtomicU64::new(0);
static WATCH_READ_PAGE: [AtomicUsize; WATCH_READ_LOG] = [const { AtomicUsize::new(0) }; WATCH_READ_LOG];
static WATCH_READ_PC: [AtomicUsize; WATCH_READ_LOG] = [const { AtomicUsize::new(0) }; WATCH_READ_LOG];
static WATCH_READ_LR: [AtomicUsize; WATCH_READ_LOG] = [const { AtomicUsize::new(0) }; WATCH_READ_LOG];
static WATCH_READ_NAME: [[AtomicU64; 2]; WATCH_READ_LOG] = [const { [const { AtomicU64::new(0) }; 2] }; WATCH_READ_LOG];
static WATCH_END_N: AtomicU64 = AtomicU64::new(0);
static WATCH_END_SEEN: AtomicU64 = AtomicU64::new(0);
/// Holds an engine write ended under --watch-size: hold bytes, written bytes.
static WATCH_END: [[AtomicUsize; 4]; WATCH_READ_LOG] = [const { [const { AtomicUsize::new(0) }; 4] }; WATCH_READ_LOG];
/// Holds ended without a write-back because newer data reached their memory.
static DROPS: AtomicU64 = AtomicU64::new(0);
static WRITEBACKS: AtomicU64 = AtomicU64::new(0);
static WAITS: AtomicU64 = AtomicU64::new(0);
/// Guest loads of unheld bytes on held pages, completed through the second mapping.
static EMULATED: AtomicU64 = AtomicU64::new(0);
static WAIT_US: AtomicU64 = AtomicU64::new(0);
static HOST_RELEASES: AtomicU64 = AtomicU64::new(0);
static TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static OVERFLOW: AtomicU64 = AtomicU64::new(0);
const RELEASE_LOG: usize = 8;
static RELEASE_PC: [AtomicUsize; RELEASE_LOG] = [const { AtomicUsize::new(0) }; RELEASE_LOG];
static RELEASE_LR: [AtomicUsize; RELEASE_LOG] = [const { AtomicUsize::new(0) }; RELEASE_LOG];
static RELEASE_ADDR: [AtomicUsize; RELEASE_LOG] = [const { AtomicUsize::new(0) }; RELEASE_LOG];
static RELEASE_NAME: [[AtomicU64; 2]; RELEASE_LOG] = [const { [const { AtomicU64::new(0) }; 2] }; RELEASE_LOG];

/// Alias lifecycle ring for the crash report: each second-mapping created (make_alias) or deallocated, as the guest
/// range [start, end) it mapped, an op tag and a sequence number for recency. The report surfaces the most recent entry
/// covering the fault page, to show whether that page's alias backing was torn down or recreated just before the fault.
const ALIAS_LOG: usize = 64;
const ALIAS_MAKE: u8 = 1;
const ALIAS_FREE: u8 = 2;
static ALIAS_LOG_SEQ: AtomicU64 = AtomicU64::new(1);
static ALIAS_LOG_START: [AtomicUsize; ALIAS_LOG] = [const { AtomicUsize::new(0) }; ALIAS_LOG];
static ALIAS_LOG_END: [AtomicUsize; ALIAS_LOG] = [const { AtomicUsize::new(0) }; ALIAS_LOG];
static ALIAS_LOG_OP: [AtomicU8; ALIAS_LOG] = [const { AtomicU8::new(0) }; ALIAS_LOG];
static ALIAS_LOG_AT: [AtomicU64; ALIAS_LOG] = [const { AtomicU64::new(0) }; ALIAS_LOG];

/// Records an alias create / free over guest range [start, end) (hot-path cost: one atomic increment and a few stores;
/// signal-safe to read because START is stored last, so a reader sees an entry only once its range is complete).
fn record_alias(start: usize, end: usize, op: u8) {
    let seq = ALIAS_LOG_SEQ.fetch_add(1, Ordering::Relaxed);
    let k = (seq as usize) % ALIAS_LOG;
    ALIAS_LOG_START[k].store(0, Ordering::Release);
    ALIAS_LOG_END[k].store(end, Ordering::Release);
    ALIAS_LOG_OP[k].store(op, Ordering::Release);
    ALIAS_LOG_AT[k].store(seq, Ordering::Release);
    ALIAS_LOG_START[k].store(start, Ordering::Release);
}

extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_remap(
        target_task: u32,
        target_address: *mut u64,
        size: u64,
        mask: u64,
        flags: i32,
        src_task: u32,
        src_address: u64,
        copy: i32,
        cur_protection: *mut i32,
        max_protection: *mut i32,
        inheritance: u32,
    ) -> i32;
    fn mach_vm_deallocate(task: u32, address: u64, size: u64) -> i32;
    fn mach_vm_read_overwrite(task: u32, address: u64, size: u64, data: u64, out_size: *mut u64) -> i32;
}

/// A shared, writable second mapping of [start, end).
unsafe fn make_alias(start: usize, end: usize) -> usize {
    let (mut target, mut cur, mut max) = (0u64, 0i32, 0i32);
    let kr = mach_vm_remap(
        mach_task_self_,
        &mut target,
        (end - start) as u64,
        0,
        1,
        mach_task_self_,
        start as u64,
        0,
        &mut cur,
        &mut max,
        2,
    );
    if kr != 0 {
        return 0;
    }
    libc::mprotect(target as *mut libc::c_void, end - start, libc::PROT_READ | libc::PROT_WRITE);
    target as usize
}

fn covers(i: usize, page: usize) -> bool {
    STATE[i].load(Ordering::Acquire) == HELD
        && START[i].load(Ordering::Acquire) <= page
        && END[i].load(Ordering::Acquire) > page
}

fn held(page: usize) -> bool {
    if LIVE.load(Ordering::Acquire) == 0 || page >= HI.load(Ordering::Relaxed) || page + PAGE <= LO.load(Ordering::Relaxed) {
        return false;
    }
    if page_holds(page).load(Ordering::Acquire) == 0 {
        return false;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    (0..n).any(|i| covers(i, page))
}

/// Signal-safe summary of rt_guard's view of `addr`, for the crash report (atomics only). Distinguishes a page this
/// guard still holds, one whose hold just ended (recently-opened), and one it never covered.
pub(super) fn describe(addr: usize) -> String {
    let page = addr & !(PAGE - 1);
    let mut s = format!(
        "held {} (live slots {}, holds-on-page {}, recently-opened {})",
        held(page),
        LIVE.load(Ordering::Relaxed),
        page_holds(page).load(Ordering::Relaxed),
        recently_opened(page),
    );
    // A recent engine-thread (non-guest) access to this page: a write ended the holds on it, a read opened it read-only.
    let nrel = (HOST_RELEASES.load(Ordering::Relaxed) as usize).min(RELEASE_LOG);
    for k in 0..nrel {
        if RELEASE_ADDR[k].load(Ordering::Relaxed) & !(PAGE - 1) == page {
            let mut name = [0u8; 16];
            name[..8].copy_from_slice(&RELEASE_NAME[k][0].load(Ordering::Relaxed).to_le_bytes());
            name[8..].copy_from_slice(&RELEASE_NAME[k][1].load(Ordering::Relaxed).to_le_bytes());
            let end = name.iter().position(|&c| c == 0).unwrap_or(16);
            s.push_str(&format!(
                "; engine access by '{}' pc {:#x} lr {:#x}",
                String::from_utf8_lossy(&name[..end]),
                RELEASE_PC[k].load(Ordering::Relaxed),
                RELEASE_LR[k].load(Ordering::Relaxed),
            ));
        }
    }
    // The most recent alias create / free whose guest range covered this page (a reader accepts an entry only once its
    // START is stored, matching record_alias's store order).
    let (mut at, mut start, mut end, mut op) = (0u64, 0usize, 0usize, 0u8);
    for k in 0..ALIAS_LOG {
        let st = ALIAS_LOG_START[k].load(Ordering::Acquire);
        let en = ALIAS_LOG_END[k].load(Ordering::Acquire);
        let a = ALIAS_LOG_AT[k].load(Ordering::Acquire);
        if st != 0 && page >= st && page < en && a > at && ALIAS_LOG_START[k].load(Ordering::Acquire) == st {
            (at, start, end, op) = (a, st, en, ALIAS_LOG_OP[k].load(Ordering::Acquire));
        }
    }
    if at != 0 {
        s.push_str(&format!(
            "; alias {} {:#x}..{:#x} (seq {})",
            match op {
                ALIAS_MAKE => "created",
                ALIAS_FREE => "freed",
                _ => "?",
            },
            start,
            end,
            at,
        ));
    }
    s
}

/// The protection of a page no hold covers any more.
fn open_prot(page: usize) -> i32 {
    if super::fence_guard::holds(page) || crate::guest::dirty_track::tracking(page) {
        libc::PROT_READ
    } else {
        libc::PROT_READ | libc::PROT_WRITE
    }
}

/// Opens the pages of [start, end) no other hold covers (signal-safe).
unsafe fn open_range(start: usize, end: usize) {
    let mut p = start;
    while p < end {
        if !held(p) {
            libc::mprotect(p as *mut libc::c_void, PAGE, open_prot(p));
            super::report_guard::reprotect_held(p, PAGE);
            super::tex_backing::disc_reprotect(p, PAGE);
        }
        p += PAGE;
    }
}

/// Ends slot `i`'s hold (written back or dropped) and opens its pages (signal-safe: the payload and alias stay until
/// the slot is reused).
unsafe fn finish(i: usize) {
    // The range is fixed while the slot is held (hold() sets it only on a free slot), so read it before freeing.
    let (start, end) = (START[i].load(Ordering::Acquire), END[i].load(Ordering::Acquire));
    if STATE[i].load(Ordering::Acquire) != HELD {
        return;
    }
    // Before the slot is free: a fault meanwhile finds the hold, or that it has just ended.
    remember_opened(start, end);
    if STATE[i]
        .compare_exchange(HELD, FREE, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        LIVE.fetch_sub(1, Ordering::AcqRel);
        REQ[i].store(0, Ordering::Release);
        count_holds(start, end, false);
        open_range(start, end);
    }
}

/// Ends hold `i` after its write-back unless it was held again since its serial was `s` (a newer rendering, whose own
/// command buffer decides). Whether it ended.
unsafe fn finish_unless_reheld(i: usize, s: u64) -> bool {
    let _table = TABLE.lock().unwrap();
    if SERIAL[i].load(Ordering::Acquire) != s {
        return false;
    }
    finish(i);
    true
}

/// Ends the holds whose bytes overlap [start, end) without a write-back, except one of exactly those bytes when
/// `keep` (signal-safe). Newer data reached that memory (or is about to): writing the older rendering back later would
/// overwrite it. Bytes, not pages: mip levels and layers share pages without sharing texels.
unsafe fn supersede(start: usize, end: usize, keep: bool, why: Option<&str>) {
    supersede_with(start, end, keep, false, why)
}

/// supersede; `rendering`: the newer data is another rendering (its own hold covers [start, end)), so an older hold
/// that keeps bytes outside it keeps holding those (written back by bytes) instead of ending.
unsafe fn supersede_with(start: usize, end: usize, keep: bool, rendering: bool, why: Option<&str>) {
    if LIVE.load(Ordering::Acquire) == 0 || start >= HI.load(Ordering::Relaxed) || end <= LO.load(Ordering::Relaxed) {
        return;
    }
    // No hold on any of its pages (short ranges: checking the counts is cheaper than the slot scan).
    let (p0, p1) = (start & !(PAGE - 1), end.div_ceil(PAGE) * PAGE);
    if p1 - p0 <= 64 * PAGE && (p0..p1).step_by(PAGE).all(|p| page_holds(p).load(Ordering::Acquire) == 0) {
        return;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    for i in 0..n {
        if STATE[i].load(Ordering::Acquire) != HELD {
            continue;
        }
        let (s, e) = (BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire));
        if s < end && e > start && !(keep && (s, e) == (start, end)) {
            // The newer data covers [start, end) only: the rest of the hold's bytes are the older rendering's.
            let (low, high) = ((s, s.max(start.min(e))), (e.min(end.max(s)), e));
            let (low_len, high_len) = (low.1 - low.0, high.1 - high.0);
            if rendering && low_len + high_len > 0 {
                // Keep holding the larger rest; the other one (both: newer data inside the hold) is not written back.
                let (kept, lost) = if low_len >= high_len { (low, high) } else { (high, low) };
                BSTART[i].store(kept.0, Ordering::Release);
                BEND[i].store(kept.1, Ordering::Release);
                mark_unwritten(lost.0, lost.1);
                continue;
            }
            DROPS.fetch_add(1, Ordering::Relaxed);
            mark_unwritten(low.0, low.1);
            mark_unwritten(high.0, high.1);
            finish(i);
            // A write-back already copying (it saw the hold before it ended) finishes before the newer data goes in.
            std::sync::atomic::fence(Ordering::SeqCst);
            while WRITING[i].load(Ordering::SeqCst) != 0 {
                std::hint::spin_loop();
            }
            if let Some(w) = why {
                super::journal(|| format!("  rt-guard end {:#x}..{:#x} without write-back: {} {:#x}..{:#x}", s, e, w, start, end));
            }
            match why {
                Some(w) => super::watch_log(s, e, || {
                    format!("rt-guard hold {:#x}..{:#x} ended without write-back: {} {:#x}..{:#x}", s, e, w, start, end)
                }),
                // From the fault handler (an engine write): recorded, reported at the frame's end.
                None if super::watch_size().is_some() => {
                    let k = WATCH_END_N.fetch_add(1, Ordering::Relaxed) as usize % WATCH_READ_LOG;
                    for (slot, v) in WATCH_END[k].iter().zip([s, e, start, end]) {
                        slot.store(v, Ordering::Relaxed);
                    }
                }
                None => {}
            }
        }
    }
}

/// Newer data reaches guest memory [addr, addr+len) another way than through a hold: an engine write (allocation,
/// file read), a GPU copy or storage-buffer write. The holds there end without a write-back.
pub(crate) fn superseded(addr: usize, len: usize) {
    if !enabled() || len == 0 || HIGH.load(Ordering::Acquire) == 0 {
        return;
    }
    unsafe { supersede(addr, addr + len, false, Some("newer write")) };
}

/// Whether rendering into `tex` (guest storage at `storage`, NVN `format`, `samples`) is held, for the subresource
/// bytes [at, at+size): a CPU-visible pool holds them and write_back reproduces them exactly (uncompressed single-sample
/// 2D / 2D-array colour data). Its first and last pages may reach past the pool (pools are 4 KiB aligned, host pages
/// 16 KiB): accesses to their other bytes wait for the write-back like any access to a held page.
pub(super) unsafe fn holdable(tex: &Tex, storage: usize, format: i32, samples: i32, at: usize, size: usize) -> bool {
    if !crate::nvn::api::memory_pool_cpu_writable(storage) {
        return false;
    }
    let Some(info) = crate::nvn::layout::format_info(format) else {
        return false;
    };
    info.block_w == 1
        && info.block_h == 1
        && samples <= 1
        && tex.sampleCount() <= 1
        && !crate::gpu::metal::copy::is_depth_stencil(tex.pixelFormat())
        && matches!(tex.textureType(), MTLTextureType::Type2D | MTLTextureType::Type2DArray)
        && tex.storageMode() != MTLStorageMode::Private
        // A target rendered at a resolution scale holds a larger image than guest memory: write_back copies texels one
        // for one, so these are left to the scaled write-back (textures.rs writeback_scaled).
        && super::textures::tex_scale(tex) == 1
        && crate::nvn::api::containing_pool(at, size).is_some()
}

/// A pass renders into `tex` (colour or depth) at `level` / `layer`: other holds on that memory are out of date, and
/// the target is held itself when write_back can reproduce it.
pub(super) unsafe fn hold(tex: &Tex, t: &NvnTexture, level: usize, layer: usize) {
    if !enabled() || t.storage < 0x10000 {
        return;
    }
    let p = params(t);
    let layout = crate::nvn::layout::compute_layout(&p);
    let (Some(&off), Some(&size)) = (layout.level_offsets.get(level), layout.level_sizes.get(level)) else {
        return;
    };
    let a = t.storage + layer * layout.layer_stride as usize + off as usize;
    let (start, end) = (a & !(PAGE - 1), (a + size as usize + PAGE - 1) & !(PAGE - 1));
    supersede_with(a, a + size as usize, true, true, Some("render target"));
    // Rendered, but not reproducible: memory under it keeps no hold either (done above).
    if !holdable(tex, t.storage, t.format, t.samples, a, size as usize) {
        return;
    }
    start_thread();
    let mut table = TABLE.lock().unwrap();
    if table.len() < SLOTS {
        table.resize_with(SLOTS, || None);
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    // The same subresource held already: a newer rendering of it.
    let (bs, be) = (a, a + size as usize);
    let i = match (0..n).find(|&i| {
        STATE[i].load(Ordering::Acquire) == HELD
            && BSTART[i].load(Ordering::Acquire) == bs
            && BEND[i].load(Ordering::Acquire) == be
    }) {
        Some(i) => i,
        None => {
            let free = (0..SLOTS).find(|&i| STATE[i].load(Ordering::Acquire) == FREE);
            let free = match free {
                Some(i) => Some(i),
                None => {
                    // Full: write the oldest finished hold back now and reuse its slot.
                    let oldest = (0..n)
                        .filter(|&i| STATE[i].load(Ordering::Acquire) == HELD && SERIAL[i].load(Ordering::Acquire) != UNASSIGNED)
                        .min_by_key(|&i| FRAME[i].load(Ordering::Acquire));
                    match oldest {
                        Some(i) => {
                            drop(table);
                            let s = SERIAL[i].load(Ordering::Acquire);
                            let done = rendered(i);
                            if done {
                                write_back(i);
                                finish_unless_reheld(i, s);
                            }
                            table = TABLE.lock().unwrap();
                            (done && STATE[i].load(Ordering::Acquire) == FREE).then_some(i)
                        }
                        None => None,
                    }
                }
            };
            let Some(i) = free else {
                OVERFLOW.fetch_add(1, Ordering::Relaxed);
                mark_unwritten(bs, be);
                return;
            };
            let old = ALIAS[i].swap(0, Ordering::AcqRel);
            if old != 0 {
                let (os, oe) = (START[i].load(Ordering::Acquire), END[i].load(Ordering::Acquire));
                record_alias(os, oe, ALIAS_FREE);
                // An engine access on another thread may have loaded this alias just before; freed two frames later.
                RETIRED.lock().unwrap().push((old, oe - os, super::presented_frames()));
            }
            let alias = make_alias(start, end);
            if alias == 0 {
                mark_unwritten(bs, be);
                return;
            }
            record_alias(start, end, ALIAS_MAKE);
            ALIAS[i].store(alias, Ordering::Release);
            START[i].store(start, Ordering::Release);
            END[i].store(end, Ordering::Release);
            BSTART[i].store(bs, Ordering::Release);
            BEND[i].store(be, Ordering::Release);
            REQ[i].store(0, Ordering::Release);
            if i >= n {
                HIGH.store(i + 1, Ordering::Release);
            }
            i
        }
    };
    table[i] = Some(Payload {
        tex: tex.clone(),
        t: *t,
        level,
        layer,
        cb: None,
    });
    SERIAL[i].store(UNASSIGNED, Ordering::Release);
    FRAME[i].store(super::presented_frames(), Ordering::Release);
    LO.fetch_min(start, Ordering::Relaxed);
    HI.fetch_max(end, Ordering::Relaxed);
    let new = STATE[i].swap(HELD, Ordering::AcqRel) != HELD;
    // Paired with finish's decrement (each transition to HELD counts once), at the same point LIVE counts it.
    if new {
        count_holds(start, end, true);
    }
    super::journal(|| format!("  rt-guard hold {:#x}..{:#x} {}x{} fmt {} level {} layer {}{}", start, end, t.width, t.height, t.format, level, layer, if new { "" } else { " (again)" }));
    super::watch_texture(t);
    super::watch_log(a, a + size as usize, || format!("rt-guard hold {:#x}..{:#x} {}x{} fmt {} level {} layer {}{}", a, a + size as usize, t.width, t.height, t.format, level, layer, if new { "" } else { " (again)" }));
    if new {
        LIVE.fetch_add(1, Ordering::AcqRel);
        HOLDS.fetch_add(1, Ordering::Relaxed);
    }
    // A held range again only if an engine access opened pages of it.
    if new || OPENED[i].swap(0, Ordering::AcqRel) != 0 {
        // Write-tracked pages stay tracked: this module's fault handler runs before dirty_track's, and opening a page
        // gives it its tracking protection back (open_prot).
        libc::mprotect(start as *mut libc::c_void, end - start, libc::PROT_NONE);
        // Ended meanwhile (supersede on another thread): its finish may have opened the pages before this protected them.
        if STATE[i].load(Ordering::Acquire) != HELD {
            open_range(start, end);
        }
    }
    drop(table);
    OPEN.lock().unwrap().push(i);
}

/// A render pass begins: it renders the targets held so far.
pub(super) fn pass_begin() {
    if !enabled() {
        return;
    }
    let mut o = OPEN.lock().unwrap();
    if !o.is_empty() {
        IN_PASS.lock().unwrap().append(&mut o);
    }
}

/// The render pass ended: its targets belong to the current command buffer.
pub(super) fn pass_end() {
    if !enabled() {
        return;
    }
    let mut p = IN_PASS.lock().unwrap();
    if !p.is_empty() {
        CLOSED.lock().unwrap().append(&mut p);
    }
}

/// The submit ended: every target held is rendered by the current command buffer at the latest.
pub(super) fn submit_end() {
    pass_begin();
    pass_end();
}

/// Command buffer `cb` was queued with `serial`: the holds whose passes ended in it wait for it.
pub(super) fn committed(serial: u64, cb: &Retained<ProtocolObject<dyn MTLCommandBuffer>>) {
    if !enabled() {
        return;
    }
    let mut v = CLOSED.lock().unwrap();
    if v.is_empty() {
        return;
    }
    let mut table = TABLE.lock().unwrap();
    for i in v.drain(..) {
        if let Some(Some(p)) = table.get_mut(i) {
            p.cb = Some(cb.clone());
        }
        let _ = SERIAL[i].compare_exchange(UNASSIGNED, serial, Ordering::AcqRel, Ordering::Acquire);
    }
    drop(table);
    drop(v);
    wake();
}

/// Whether slot `i`'s rendering has finished on the GPU.
fn rendered(i: usize) -> bool {
    let s = SERIAL[i].load(Ordering::Acquire);
    if s == UNASSIGNED {
        return false;
    }
    if super::completed_serial() >= s {
        return true;
    }
    let table = TABLE.lock().unwrap();
    match table.get(i).and_then(|p| p.as_ref()).and_then(|p| p.cb.as_ref()) {
        Some(cb) => matches!(cb.status(), MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error),
        None => false,
    }
}

fn params(t: &NvnTexture) -> crate::nvn::layout::TextureParams {
    crate::nvn::layout::TextureParams {
        target: t.target,
        width: t.width,
        height: t.height,
        depth: t.depth,
        levels: t.levels,
        format: t.format,
        flags: t.flags,
        samples: t.samples,
        stride: t.stride,
    }
}

/// Writes slot `i`'s texels into guest memory through its alias (write-back thread, after its command buffer completed).
struct WritingEnd(usize);
impl Drop for WritingEnd {
    fn drop(&mut self) {
        WRITING[self.0].store(0, Ordering::SeqCst);
    }
}

unsafe fn write_back(i: usize) {
    let table = TABLE.lock().unwrap();
    let Some(pl) = table.get(i).and_then(|p| p.as_ref()) else {
        return;
    };
    // Its command buffer failed (or was discarded): the target holds nothing defined, so guest memory keeps what it had,
    // as if the rendering had not run.
    if pl.cb.as_ref().is_some_and(|cb| cb.status() == MTLCommandBufferStatus::Error) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.fetch_add(1, Ordering::Relaxed) < 3 {
            println!("[!] rt-guard: {}x{} target at {:#x} not written back: its command buffer failed", pl.t.width, pl.t.height, pl.t.storage);
        }
        return;
    }
    let Some(info) = crate::nvn::layout::format_info(pl.t.format) else {
        return;
    };
    let p = params(&pl.t);
    let layout = crate::nvn::layout::compute_layout(&p);
    let (w, h) = (
        ((pl.t.width as usize) >> pl.level).max(1),
        ((pl.t.height as usize) >> pl.level).max(1),
    );
    let bpp = info.bytes as usize;
    let mut buf = vec![0u8; w * h * bpp];
    let slice = if pl.tex.textureType() == MTLTextureType::Type2DArray { pl.layer } else { 0 };
    if pl.level >= pl.tex.mipmapLevelCount() || slice >= pl.tex.arrayLength().max(1) {
        return;
    }
    pl.tex.getBytes_bytesPerRow_bytesPerImage_fromRegion_mipmapLevel_slice(
        std::ptr::NonNull::new(buf.as_mut_ptr().cast()).unwrap(),
        w * bpp,
        w * h * bpp,
        MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize { width: w, height: h, depth: 1 },
        },
        pl.level,
        slice,
    );
    // Either supersede sees WRITING and waits for the copy, or the copy sees the hold ended and is skipped.
    WRITING[i].store(1, Ordering::SeqCst);
    if STATE[i].load(Ordering::SeqCst) != HELD {
        WRITING[i].store(0, Ordering::SeqCst);
        return;
    }
    let _writing = WritingEnd(i);
    let (start, alias) = (START[i].load(Ordering::Acquire), ALIAS[i].load(Ordering::Acquire));
    // The texture's storage as seen through the alias (it may begin before the held range: layers and levels).
    let storage = alias.wrapping_add(pl.t.storage.wrapping_sub(start));
    let slice_off = pl.layer * layout.layer_stride as usize;
    let (Some(&level_off), Some(&level_size)) = (layout.level_offsets.get(pl.level), layout.level_sizes.get(pl.level)) else {
        return;
    };
    let (off, size) = (slice_off + level_off as usize, level_size as usize);
    let level_at = pl.t.storage + off;
    let (bs, be) = (BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire));
    if (bs, be) == (level_at, level_at + size) {
        crate::nvn::layout::write_texels_2d(storage as *mut u8, slice_off, &p, pl.level, 0, 0, w as i32, h as i32, buf.as_ptr());
    } else {
        // The hold owns part of the level now (newer renderings took the rest, supersede): lay the level out over a
        // copy of what guest memory holds and write back only the hold's bytes.
        let level = (storage as *mut u8).wrapping_add(off);
        let mut scratch = std::slice::from_raw_parts(level, size).to_vec();
        let base = scratch.as_mut_ptr().wrapping_sub(off);
        crate::nvn::layout::write_texels_2d(base, slice_off, &p, pl.level, 0, 0, w as i32, h as i32, buf.as_ptr());
        let (from, to) = (bs.max(level_at) - level_at, be.min(level_at + size).saturating_sub(level_at));
        if from < to {
            std::ptr::copy_nonoverlapping(scratch.as_ptr().add(from), level.add(from), to - from);
        }
    }
    clear_unwritten(BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire));
    WRITEBACKS.fetch_add(1, Ordering::Relaxed);
}

// ---- write-back thread ---------------------------------------------------------------------------------------------

/// Pipe the signal handler writes to (write(2) is async-signal-safe) to wake the write-back thread.
static WAKE_FD: AtomicUsize = AtomicUsize::new(usize::MAX);

fn wake() {
    let fd = WAKE_FD.load(Ordering::Acquire);
    if fd != usize::MAX {
        let b = 1u8;
        unsafe { libc::write(fd as i32, &b as *const u8 as *const libc::c_void, 1) };
    }
}

/// Starts the write-back thread (once, before the first hold).
fn start_thread() {
    if !enabled() {
        return;
    }
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let mut fds = [0i32; 2];
        unsafe {
            libc::pipe(fds.as_mut_ptr());
            libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK);
        }
        WAKE_FD.store(fds[1] as usize, Ordering::Release);
        let rfd = fds[0];
        std::thread::Builder::new()
            .name("gfx-rt-writeback".into())
            .spawn(move || loop {
                let mut b = [0u8; 64];
                unsafe { libc::read(rfd, b.as_mut_ptr() as *mut libc::c_void, b.len()) };
                loop {
                    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
                    let mut pending = false;
                    for i in 0..n {
                        if REQ[i].load(Ordering::Acquire) == 0 || STATE[i].load(Ordering::Acquire) != HELD {
                            continue;
                        }
                        let s = SERIAL[i].load(Ordering::Acquire);
                        if !rendered(i) {
                            pending = true;
                            continue;
                        }
                        objc2::rc::autoreleasepool(|_| unsafe { write_back(i) });
                        super::journal(|| format!("  rt-guard write-back {:#x}..{:#x} (held since frame {})", START[i].load(Ordering::Acquire), END[i].load(Ordering::Acquire), FRAME[i].load(Ordering::Acquire)));
                        super::watch_log(BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire), || format!("rt-guard write-back {:#x}..{:#x} (held since frame {})", BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire), FRAME[i].load(Ordering::Acquire)));
                        // A newer rendering held it meanwhile: its own command buffer decides. Checked under the table
                        // lock hold() re-holds a slot under, so the check and the end cannot straddle a re-hold.
                        if !unsafe { finish_unless_reheld(i, s) } {
                            pending = true;
                        }
                    }
                    if !pending {
                        break;
                    }
                    // Fast while a game thread waits; otherwise (background write-backs) block until woken or 2 ms.
                    if GUEST_WAITING.load(Ordering::Acquire) != 0 {
                        std::thread::sleep(std::time::Duration::from_micros(50));
                    } else {
                        let mut pfd = libc::pollfd { fd: rfd, events: libc::POLLIN, revents: 0 };
                        unsafe { libc::poll(&mut pfd, 1, 2) };
                        if pfd.revents != 0 {
                            unsafe { libc::read(rfd, b.as_mut_ptr() as *mut libc::c_void, b.len()) };
                        }
                    }
                }
            })
            .expect("spawn rt write-back");
    });
}

// ---- faults (signal context: atomics, mprotect, write and nanosleep only) -------------------------------------------

/// Reads `buf.len()` bytes at `a` through a hold's second mapping when they lie on one held page and outside every
/// hold's bytes there.
unsafe fn read_unheld(a: usize, buf: &mut [u8]) -> bool {
    let Some(src) = unheld_alias(a, buf.len()) else {
        return false;
    };
    let mut got = 0u64;
    mach_vm_read_overwrite(mach_task_self_, src as u64, buf.len() as u64, buf.as_mut_ptr() as u64, &mut got) == 0
        && got == buf.len() as u64
}

/// The address of [a, a+len) in a hold's second mapping when the bytes lie on one held page and outside every hold's
/// bytes there (signal-safe). Valid while a hold covers the page: aliases are freed two frames after their hold ends.
unsafe fn unheld_alias(a: usize, len: usize) -> Option<usize> {
    let page = a & !(PAGE - 1);
    if len == 0 || (a + len - 1) & !(PAGE - 1) != page {
        return None;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    let mut src = 0;
    for i in 0..n {
        if !covers(i, page) {
            continue;
        }
        if a < BEND[i].load(Ordering::Acquire) && a + len > BSTART[i].load(Ordering::Acquire) {
            return None;
        }
        let alias = ALIAS[i].load(Ordering::Acquire);
        if src == 0 && alias != 0 {
            src = alias + (a - START[i].load(Ordering::Acquire));
        }
    }
    (src != 0).then_some(src)
}

/// Signal-handler hook: true if `addr` is on a held page (the access is then retried).
pub(super) unsafe fn fault(addr: usize, pc: usize, lr: usize, guest: bool, write: bool, ctx: usize) -> bool {
    if !enabled() || HIGH.load(Ordering::Acquire) == 0 {
        return false;
    }
    let page = addr & !(PAGE - 1);
    // Not near any hold and no hold ended recently: someone else's fault (write tracking, the write guard, ...).
    if (LIVE.load(Ordering::Acquire) == 0 || page >= HI.load(Ordering::Relaxed) || page + PAGE <= LO.load(Ordering::Relaxed))
        && !recently_opened(page)
    {
        return false;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    if !(0..n).any(|i| covers(i, page)) {
        // The hold ended between the fault and here: retry; a second fault there on a page left inaccessible is
        // repaired (opened) rather than reported as a crash.
        if page != 0 && recently_opened(page) {
            // A write to a page write tracking or the write guard keeps read-only is theirs: claiming it here would
            // reopen the page read-only on every retry, and the writer would fault forever.
            if write && open_prot(page) & libc::PROT_WRITE == 0 {
                return false;
            }
            if LAST_RETRY.with(|r| r.replace(addr)) != addr {
                return true;
            }
            LAST_RETRY.with(|r| r.set(0));
            // Opened as open_range does: what the report guard and texture backing hold stays closed.
            open_range(page, page + PAGE);
            return true;
        }
        return false;
    }
    LAST_RETRY.with(|r| r.set(0));
    if !(guest || GUEST_COPY.with(|g| g.load(Ordering::Relaxed))) {
        let k = HOST_RELEASES.fetch_add(1, Ordering::Relaxed) as usize;
        if k < RELEASE_LOG {
            RELEASE_PC[k].store(pc, Ordering::Relaxed);
            RELEASE_LR[k].store(lr, Ordering::Relaxed);
            RELEASE_ADDR[k].store(addr, Ordering::Relaxed);
            let mut name = [0u8; 16];
            libc::pthread_getname_np(libc::pthread_self(), name.as_mut_ptr() as *mut libc::c_char, name.len());
            RELEASE_NAME[k][0].store(u64::from_le_bytes(name[..8].try_into().unwrap()), Ordering::Relaxed);
            RELEASE_NAME[k][1].store(u64::from_le_bytes(name[8..].try_into().unwrap()), Ordering::Relaxed);
        }
        // Engine code writes the page: its data is newer than the rendering, which must not be written over it later.
        if write {
            supersede(page, page + PAGE, false, None);
            return true;
        }
        // Engine code (often another thread racing with the hold being made) reads the page: open it for reading only
        // (a later write still faults: guest writes wait for the write-back, engine writes end the hold), and write the
        // hold back as soon as its rendering is done instead of on the next guest access.
        for i in 0..n {
            if covers(i, page) {
                REQ[i].store(1, Ordering::Release);
                OPENED[i].store(1, Ordering::Release);
            }
        }
        libc::mprotect(page as *mut libc::c_void, PAGE, libc::PROT_READ);
        wake();
        // --watch-size: recorded here, reported at the frame's end (formatting allocates, which a fault handler must not).
        if super::watch_size().is_some() {
            let k = WATCH_READ_N.fetch_add(1, Ordering::Relaxed) as usize % WATCH_READ_LOG;
            WATCH_READ_PAGE[k].store(page, Ordering::Relaxed);
            WATCH_READ_PC[k].store(pc, Ordering::Relaxed);
            WATCH_READ_LR[k].store(lr, Ordering::Relaxed);
            let mut name = [0u8; 16];
            libc::pthread_getname_np(libc::pthread_self(), name.as_mut_ptr() as *mut libc::c_char, name.len());
            WATCH_READ_NAME[k][0].store(u64::from_le_bytes(name[..8].try_into().unwrap()), Ordering::Relaxed);
            WATCH_READ_NAME[k][1].store(u64::from_le_bytes(name[8..].try_into().unwrap()), Ordering::Relaxed);
        }
        return true;
    }
    // A load of bytes no hold covers (other data on a held target's first or last page) needs no rendering: it reads
    // them through the second mapping and goes on.
    if !write && ctx != 0 && crate::guest::exec::load_emulate::emulate(ctx as *mut libc::__darwin_mcontext64, |a, buf| read_unheld(a, buf)) {
        EMULATED.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    WAITS.fetch_add(1, Ordering::Relaxed);
    for i in 0..n {
        if covers(i, page) {
            REQ[i].store(1, Ordering::Release);
            GUEST_READ[i].fetch_add(1, Ordering::Relaxed);
        }
    }
    GUEST_WAITING.fetch_add(1, Ordering::AcqRel);
    wake();
    let t0 = std::time::Instant::now();
    let _w = crate::gpu::frame_breakdown::wait(crate::gpu::frame_breakdown::Wait::Guard);
    while held(page) {
        // Holds made on this page after the fault (another target sharing it, rendered again meanwhile) keep it
        // inaccessible too: request their write-back as well, or the wait runs into the timeout.
        let n = HIGH.load(Ordering::Acquire).min(SLOTS);
        let mut asked = false;
        for i in 0..n {
            if covers(i, page) && REQ[i].swap(1, Ordering::AcqRel) == 0 {
                asked = true;
            }
        }
        if asked {
            wake();
        }
        if t0.elapsed().as_secs() >= 2 {
            TIMEOUTS.fetch_add(1, Ordering::Relaxed);
            crate::gpu::note_guard_timeout(b"render-target guard", page, 0);
            for i in 0..n {
                if covers(i, page) {
                    mark_unwritten(BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire));
                    finish(i);
                }
            }
            break;
        }
        let ts = libc::timespec { tv_sec: 0, tv_nsec: 20_000 };
        libc::nanosleep(&ts, std::ptr::null_mut());
    }
    GUEST_WAITING.fetch_sub(1, Ordering::AcqRel);
    WAIT_US.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
    let k = WAIT_LOG_N.fetch_add(1, Ordering::Relaxed) as usize % WAIT_LOG;
    WAIT_LOG_PAGE[k].store(page, Ordering::Relaxed);
    WAIT_LOG_PC[k].store(pc, Ordering::Relaxed);
    WAIT_LOG_US[k].store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
    true
}

/// After another module changed the protection of [addr, addr+len): held pages stay inaccessible (signal-safe).
pub(super) unsafe fn reprotect_held(addr: usize, len: usize) {
    if LIVE.load(Ordering::Acquire) == 0 || addr >= HI.load(Ordering::Relaxed) || addr + len <= LO.load(Ordering::Relaxed) {
        return;
    }
    let mut p = addr & !(PAGE - 1);
    while p < addr + len {
        if held(p) {
            protect_held(p);
        }
        p += PAGE;
    }
}

/// Makes held page `p` inaccessible (signal-safe). A hold that ends between the caller's check and the mprotect has
/// already opened the page in finish, and protecting it then would leave it inaccessible with no hold (the next guest
/// read a crash). finish frees the slot before it opens, so a second look after the
/// mprotect sees every hold that ended before it.
unsafe fn protect_held(p: usize) {
    libc::mprotect(p as *mut libc::c_void, PAGE, libc::PROT_NONE);
    if !held(p) {
        libc::mprotect(p as *mut libc::c_void, PAGE, open_prot(p));
    }
}

/// Whether [addr, addr+len) touches a held page (reading it directly would fault).
fn overlaps_held_pages(addr: usize, len: usize) -> bool {
    if LIVE.load(Ordering::Acquire) == 0
        || addr >= HI.load(Ordering::Relaxed)
        || addr + len <= LO.load(Ordering::Relaxed)
    {
        return false;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    (0..n).any(|i| {
        STATE[i].load(Ordering::Acquire) == HELD
            && START[i].load(Ordering::Acquire) < addr + len
            && END[i].load(Ordering::Acquire) > addr
    })
}

/// Whether [addr, addr+len) overlaps the bytes of a held subresource (sharing a page with one is not enough: the
/// texture refresh would skip CPU-written textures next to a held target, whose CPU writes would never reach Metal).
pub(crate) fn overlaps_held(addr: usize, len: usize) -> bool {
    if LIVE.load(Ordering::Acquire) == 0
        || addr >= HI.load(Ordering::Relaxed)
        || addr + len <= LO.load(Ordering::Relaxed)
    {
        return false;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    n != 0
        && (0..n).any(|i| {
            STATE[i].load(Ordering::Acquire) == HELD
                && BSTART[i].load(Ordering::Acquire) < addr + len
                && BEND[i].load(Ordering::Acquire) > addr
        })
}

/// `n` elements of guest memory at `addr` for engine code: a copy read through the holds' second mappings when the
/// range touches a held page (reading it directly would end the hold), else None (read it in place).
pub(crate) unsafe fn guest_copy<T: Copy + Default>(addr: usize, n: usize) -> Option<Vec<T>> {
    let len = n * std::mem::size_of::<T>();
    if !overlaps_held_pages(addr, len) {
        return None;
    }
    let mut v = vec![T::default(); n];
    super::report_guard::engine_copy(std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, len), addr as *const u8);
    Some(v)
}

/// Runs `f` with the held pages of [addr, addr+len) accessible (Metal refuses a no-copy buffer over inaccessible pages;
/// one made before they are protected keeps working), then protects them again.
pub(crate) unsafe fn with_open<R>(addr: usize, len: usize, f: impl FnOnce() -> R) -> R {
    if !overlaps_held_pages(addr, len) {
        return f();
    }
    let (start, end) = (addr & !(PAGE - 1), (addr + len + PAGE - 1) & !(PAGE - 1));
    let mut opened = Vec::new();
    let mut p = start;
    while p < end {
        if held(p) {
            libc::mprotect(p as *mut libc::c_void, PAGE, open_prot(p));
            opened.push(p);
        }
        p += PAGE;
    }
    let r = f();
    for p in opened {
        if held(p) {
            protect_held(p);
        }
    }
    r
}

/// Whether any hold exists (fast path of report_guard::engine_copy).
#[cfg_attr(target_os = "ios", allow(dead_code))] // gpu::report_guard, macOS only
pub(crate) fn any_held() -> bool {
    LIVE.load(Ordering::Acquire) != 0
}

/// Where the engine accesses host address `a`: through the hold's alias while its page is held, else `a` itself.
#[cfg_attr(target_os = "ios", allow(dead_code))] // gpu::report_guard, macOS only
pub(crate) fn engine_ptr(a: usize) -> Option<usize> {
    if LIVE.load(Ordering::Acquire) == 0 || a >= HI.load(Ordering::Relaxed) || a < LO.load(Ordering::Relaxed) {
        return None;
    }
    let page = a & !(PAGE - 1);
    if page_holds(page).load(Ordering::Acquire) == 0 {
        return None;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    // A slot being reused has no alias for a moment (hold() stores it after the range): read the alias first, then
    // check the slot still covers the page, so the alias and its start belong to one hold.
    (0..n).find_map(|i| {
        if !covers(i, page) {
            return None;
        }
        let alias = ALIAS[i].load(Ordering::Acquire);
        let start = START[i].load(Ordering::Acquire);
        (alias != 0 && covers(i, page)).then(|| alias + (a - start))
    })
}

/// Guest memory [addr, addr+len) was released (pool finalized, region freed): the holds on its bytes end without a
/// write-back. Bytes, not pages: a hold on the other bytes of a page shared with the released memory keeps its data.
pub(crate) fn released(addr: usize, len: usize) {
    clear_unwritten(addr, addr + len);
    if HIGH.load(Ordering::Acquire) == 0 {
        return;
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    for i in 0..n {
        if STATE[i].load(Ordering::Acquire) == HELD
            && BSTART[i].load(Ordering::Acquire) < addr + len
            && BEND[i].load(Ordering::Acquire) > addr
        {
            super::watch_log(BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire), || format!("rt-guard hold {:#x}..{:#x} ended: memory released", BSTART[i].load(Ordering::Acquire), BEND[i].load(Ordering::Acquire)));
            unsafe { finish(i) };
        }
    }
}

/// Statistics every 300 frames (--log-rt-writeback).
pub(super) fn frame_end(frame: u64) {
    if !enabled() {
        return;
    }
    let (seen, n_now) = (WAIT_LOG_SEEN.swap(WAIT_LOG_N.load(Ordering::Relaxed), Ordering::Relaxed), WAIT_LOG_N.load(Ordering::Relaxed));
    if n_now > seen {
        let base = crate::guest::exec::crash_handler::get_guest_base();
        for k in seen.max(n_now.saturating_sub(WAIT_LOG as u64))..n_now {
            let k = k as usize % WAIT_LOG;
            let pc = WAIT_LOG_PC[k].load(Ordering::Relaxed);
            super::journal(|| format!("  rt-guard game wait page {:#x} pc main+{:#x} {} us", WAIT_LOG_PAGE[k].load(Ordering::Relaxed), pc.wrapping_sub(base), WAIT_LOG_US[k].load(Ordering::Relaxed)));
        }
    }
    let (seen, n_now) = (WATCH_END_SEEN.swap(WATCH_END_N.load(Ordering::Relaxed), Ordering::Relaxed), WATCH_END_N.load(Ordering::Relaxed));
    for k in seen.max(n_now.saturating_sub(WATCH_READ_LOG as u64))..n_now {
        let [s, e, start, end] = WATCH_END[k as usize % WATCH_READ_LOG].each_ref().map(|v| v.load(Ordering::Relaxed));
        super::watch_log(s, e, || format!("rt-guard hold {s:#x}..{e:#x} ended without write-back: engine write {start:#x}..{end:#x}"));
    }
    let (seen, n_now) = (WATCH_READ_SEEN.swap(WATCH_READ_N.load(Ordering::Relaxed), Ordering::Relaxed), WATCH_READ_N.load(Ordering::Relaxed));
    for k in seen.max(n_now.saturating_sub(WATCH_READ_LOG as u64))..n_now {
        let k = k as usize % WATCH_READ_LOG;
        let page = WATCH_READ_PAGE[k].load(Ordering::Relaxed);
        let (pc, lr) = (WATCH_READ_PC[k].load(Ordering::Relaxed), WATCH_READ_LR[k].load(Ordering::Relaxed));
        super::watch_log(page, page + PAGE, || {
            let mut name = [0u8; 17];
            name[..8].copy_from_slice(&WATCH_READ_NAME[k][0].load(Ordering::Relaxed).to_le_bytes());
            name[8..16].copy_from_slice(&WATCH_READ_NAME[k][1].load(Ordering::Relaxed).to_le_bytes());
            let name = std::ffi::CStr::from_bytes_until_nul(&name).map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
            // SAFETY: dladdr only reads the loaded images' tables.
            let sym = unsafe {
                let mut info: libc::Dl_info = std::mem::zeroed();
                if libc::dladdr(lr as *const libc::c_void, &mut info) != 0 && !info.dli_sname.is_null() {
                    format!("{}+{:#x}", std::ffi::CStr::from_ptr(info.dli_sname).to_string_lossy(), lr - info.dli_saddr as usize)
                } else if libc::dladdr(lr as *const libc::c_void, &mut info) != 0 {
                    format!("image+{:#x}", lr - info.dli_fbase as usize)
                } else {
                    format!("{:#x}", lr)
                }
            };
            format!("engine read of held page {:#x} (thread {}, pc {:#x}, lr {}): opened read-only, write-back requested", page, name, pc, sym)
        });
    }
    let n = HIGH.load(Ordering::Acquire).min(SLOTS);
    let mut aged = false;
    for i in 0..n {
        if STATE[i].load(Ordering::Acquire) != HELD {
            continue;
        }
        if FRAME[i].load(Ordering::Acquire) + AGE < frame {
            REQ[i].store(1, Ordering::Release);
            aged = true;
        }
    }
    // Narrow the quick-reject range to the live holds. hold() widens it and marks its slot held under TABLE, so a hold
    // is either seen by this scan or widens the range after it.
    {
        let mut table = TABLE.lock().unwrap();
        let (mut lo, mut hi) = (usize::MAX, 0usize);
        for i in 0..HIGH.load(Ordering::Acquire).min(SLOTS) {
            if STATE[i].load(Ordering::Acquire) == HELD {
                lo = lo.min(START[i].load(Ordering::Acquire));
                hi = hi.max(END[i].load(Ordering::Acquire));
            } else if let Some(p) = table.get_mut(i) {
                // An ended hold's texture and command buffer: kept, they would pin every render target that ever held
                // a slot (and what its command buffer still references) until the slot is reused.
                *p = None;
            }
        }
        LO.store(lo, Ordering::Relaxed);
        HI.store(hi, Ordering::Relaxed);
    }
    RETIRED.lock().unwrap().retain(|&(alias, size, at)| {
        if at + 2 > frame {
            return true;
        }
        unsafe { mach_vm_deallocate(mach_task_self_, alias as u64, size as u64) };
        false
    });
    if aged {
        wake();
    }
    if frame % 300 != 0 || !crate::settings::get().log.log_rt_writeback {
        return;
    }
    extern "C" {
        fn _dyld_get_image_vmaddr_slide(image_index: u32) -> isize;
    }
    let slide = unsafe { _dyld_get_image_vmaddr_slide(0) } as usize;
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let main_size = crate::guest::loader::main_size();
    let n = (HOST_RELEASES.load(Ordering::Relaxed) as usize).min(RELEASE_LOG);
    for k in 0..n {
        let mut name = [0u8; 16];
        name[..8].copy_from_slice(&RELEASE_NAME[k][0].load(Ordering::Relaxed).to_le_bytes());
        name[8..].copy_from_slice(&RELEASE_NAME[k][1].load(Ordering::Relaxed).to_le_bytes());
        let name = String::from_utf8_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(16)]).to_string();
        let pc = RELEASE_PC[k].load(Ordering::Relaxed);
        let lr = RELEASE_LR[k].load(Ordering::Relaxed);
        let at = |a: usize| if a >= base && a - base < main_size { format!("main+{:#x}", a - base) } else { format!("engine+{:#x}", a.wrapping_sub(slide)) };
        println!("[rt-guard]   host release: {} pc {} lr {} addr {:#x}", name, at(pc), at(lr), RELEASE_ADDR[k].load(Ordering::Relaxed));
    }
    {
        let table = TABLE.lock().unwrap();
        let mut seen: std::collections::BTreeMap<String, u64> = Default::default();
        for i in 0..HIGH.load(Ordering::Acquire).min(SLOTS) {
            let k = GUEST_READ[i].swap(0, Ordering::Relaxed);
            if k == 0 {
                continue;
            }
            if let Some(Some(p)) = table.get(i) {
                *seen
                    .entry(format!("{}x{} fmt {} flags {:#x} level {} layer {} at {:#x}", p.t.width, p.t.height, p.t.format, p.t.flags, p.level, p.layer, p.t.storage))
                    .or_default() += k;
            }
        }
        for (d, k) in seen {
            println!("[rt-guard]   guest reads {k}: {d}");
        }
    }
    let take = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
    let held_now = (0..HIGH.load(Ordering::Acquire).min(SLOTS))
        .filter(|&i| STATE[i].load(Ordering::Acquire) == HELD)
        .count();
    println!(
        "[rt-guard] last 300 frames: {} holds, {} write-backs, {} superseded, {} waits ({:.2} ms per frame), {} loads of unheld bytes served, engine opens {}, timeouts {}, overflows {}; held now {}",
        take(&HOLDS),
        take(&WRITEBACKS),
        take(&DROPS),
        take(&WAITS),
        take(&WAIT_US) as f64 / 300_000.0,
        take(&EMULATED),
        take(&HOST_RELEASES),
        take(&TIMEOUTS),
        take(&OVERFLOW),
        held_now
    );
}

