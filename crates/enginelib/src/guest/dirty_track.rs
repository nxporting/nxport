// Write tracking for guest textures the CPU may write behind our back (TotK's font glyph atlas: glyphs are rasterized
// straight into it; terrain tile maps streamed into reused memory). Hashing every such texture each frame to notice
// changes would take tens of megabytes of hashing per frame on the encoding thread.
// Instead a texture's pages are made read-only after each check; the first write to a page faults, the signal handler
// (guest/exec/crash_handler.rs) makes the page writable again and bumps the page's write generation, and a check is skipped while
// the generations of the texture's pages sum to what they were when it was last hashed.
//
// State is per 16 KiB host page, in flat arrays per registered domain (the guest heap blocks and the address-region
// arena), so the fault handler finds a page by arithmetic and only touches atomics. Pages may be shared with other
// data: a write to a neighbour just costs that texture a re-hash. Callers only track memory inside NVN memory pools.
// Writes by syscalls cannot fault (they fail with EFAULT), so code that lets the host kernel write guest memory (file
// reads) calls `before_host_write` first. GPU writes cannot fault either (and are lost on read-only pages): pages GPU
// buffers access are never protected again until released. --no-dirty-track disables tracking.

use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU8, AtomicUsize, Ordering};

const PAGE: usize = 0x4000;
const DOMAINS: usize = 8;

/// Page states in the lower 2 bits.
pub const STATE_MASK: u8 = 3;
pub const PG_NONE: u8 = 0; // Writable
pub const PG_PROT: u8 = 1; // Read-only
pub const PG_BUSY: u8 = 2; // Transitioning (mprotect in flight)

/// Page flags.
pub const GPU: u8 = 4; // accessed by GPU buffers: never protect
pub const EVER: u8 = 8; // protected by us at some point since the last release (faults here are ours)

/// Maximum wait time for a page to leave PG_BUSY before giving up (signal-safe).
fn busy_wait(f: &AtomicU8) -> bool {
    let t0 = std::time::Instant::now();
    let mut spins = 0u32;
    while f.load(Ordering::Acquire) & STATE_MASK == PG_BUSY {
        if spins < 64 {
            std::hint::spin_loop();
            spins += 1;
            continue;
        }
        std::thread::yield_now();
        if t0.elapsed().as_millis() >= 2000 {
            eprintln!("[!] dirty-page tracking: page stuck BUSY for over 2000 ms");
            return false;
        }
    }
    true
}

// Generations only increase, so the sum over a texture's pages changes whenever any page is written. Ordering makes a
// skipped check safe: a consumer reads the generations *before* re-protecting, and the fault handler bumps them
// *after* unprotecting, so any page left writable after a consumer's re-protect was unprotected by a handler whose
// bump that consumer has not seen.
struct Domain {
    /// Odd while the slot is being changed; what was read of it holds if this is even and the same after (`read`).
    version: AtomicU32,
    base: AtomicUsize,
    pages: AtomicUsize,
    gens: AtomicPtr<AtomicU32>,
    flags: AtomicPtr<AtomicU8>,
}

#[allow(clippy::declare_interior_mutable_const)]
const EMPTY: Domain = Domain {
    version: AtomicU32::new(0),
    base: AtomicUsize::new(0),
    pages: AtomicUsize::new(0),
    gens: AtomicPtr::new(std::ptr::null_mut()),
    flags: AtomicPtr::new(std::ptr::null_mut()),
};
static DOMAIN_TABLE: [Domain; DOMAINS] = [EMPTY; DOMAINS];

/// A domain as it is registered: its first address and its pages' generations and flags.
type Pages = (usize, &'static [AtomicU32], &'static [AtomicU8]);

impl Domain {
    /// The slot's domain, if it holds one (signal-safe). The arrays are never unmapped, so a reader that holds them while
    /// the domain goes away reads memory that is still there.
    fn read(&self) -> Option<Pages> {
        loop {
            let v = self.version.load(Ordering::Acquire);
            let pages = self.pages.load(Ordering::Acquire);
            if v % 2 != 0 || pages == 0 {
                return None;
            }
            let base = self.base.load(Ordering::Acquire);
            let (g, f) = (self.gens.load(Ordering::Acquire), self.flags.load(Ordering::Acquire));
            if self.version.load(Ordering::Acquire) == v {
                // SAFETY: read together, so the arrays have `pages` entries.
                return Some(unsafe { (base, std::slice::from_raw_parts(g, pages), std::slice::from_raw_parts(f, pages)) });
            }
        }
    }

    /// Takes the slot for a change, if it is free (`base` 0) or holds the domain at `base`.
    fn take(&self, base: usize) -> bool {
        let v = self.version.load(Ordering::Acquire);
        let holds = |d: &Domain| if d.pages.load(Ordering::Acquire) == 0 { 0 } else { d.base.load(Ordering::Acquire) };
        v % 2 == 0 && holds(self) == base && self.version.compare_exchange(v, v + 1, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}
static FAULTS: AtomicUsize = AtomicUsize::new(0);
/// Pages ever protected (fast path for the per-bind GPU release).
static ANY: AtomicUsize = AtomicUsize::new(0);
static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn log() -> bool {
    *LOG.get_or_init(|| crate::settings::get().log.log_dirty_track)
}

/// Makes [base, base+len) trackable (guest heap blocks, the address-region arena). Arrays are lazily committed zero
/// pages. Call before guest code can touch the range's pages.
pub fn register_domain(base: usize, len: usize) {
    let base = base & !(PAGE - 1);
    let pages = (len + PAGE - 1) / PAGE;
    let map = |bytes: usize| unsafe { crate::platform::os::alloc(bytes, crate::platform::os::Prot::ReadWrite) };
    let free = |p: Option<*mut u8>, bytes: usize| {
        if let Some(p) = p {
            unsafe { crate::platform::os::free(p, bytes) }
        }
    };
    let (g, f) = (map(pages * 4).ok(), map(pages).ok());
    let (Some(g), Some(f)) = (g, f) else {
        println!("[!] Dirty tracking: no memory for domain {base:#x} (+{len:#x}); writes there are not tracked");
        free(g, pages * 4);
        free(f, pages);
        return;
    };
    // Threads register heap blocks at the same time: `take` gives a slot to one of them.
    for d in DOMAIN_TABLE.iter() {
        if d.take(0) {
            d.gens.store(g as *mut AtomicU32, Ordering::Release);
            d.flags.store(f as *mut AtomicU8, Ordering::Release);
            d.base.store(base, Ordering::Release);
            d.pages.store(pages, Ordering::Release);
            d.version.fetch_add(1, Ordering::AcqRel);
            println!(
                "[+] Dirty tracking: domain {:#x}..{:#x}",
                base,
                base + pages * PAGE
            );
            return;
        }
    }
    // Memory outside every domain is checked at every use (protect and generation give None).
    println!("[!] Dirty tracking: all {} domains in use; {base:#x} (+{len:#x}) is not tracked", DOMAIN_TABLE.len());
    free(Some(g), pages * 4);
    free(Some(f), pages);
}

/// The block at `base` is given back to the system (after `release`): its slot is free for another. Its arrays stay
/// mapped for readers that still hold them (5 bytes for each 16 KiB page that was used).
pub fn unregister_domain(base: usize) {
    let base = base & !(PAGE - 1);
    if let Some(d) = DOMAIN_TABLE.iter().find(|d| d.take(base)) {
        d.pages.store(0, Ordering::Release);
        d.version.fetch_add(1, Ordering::AcqRel);
    }
}

/// The domain arrays and first page index for [addr, addr+len), if wholly inside one domain.
fn locate(
    addr: usize,
    len: usize,
) -> Option<(&'static [AtomicU32], &'static [AtomicU8], usize, usize)> {
    for (base, g, f) in DOMAIN_TABLE.iter().filter_map(Domain::read) {
        let pages = g.len();
        if addr >= base && addr + len <= base + pages * PAGE {
            let first = (addr - base) / PAGE;
            let last = (addr + len.max(1) - 1 - base) / PAGE;
            if last >= pages {
                return None;
            }
            return Some((g, f, first, last));
        }
    }
    None
}

/// The pages overlapping [addr, addr+len) clipped to each domain they touch.
fn for_each_overlap(
    addr: usize,
    len: usize,
    mut f: impl FnMut(&'static [AtomicU32], &'static [AtomicU8], usize, usize, usize),
) {
    if len == 0 {
        return;
    }
    for (base, g, fl) in DOMAIN_TABLE.iter().filter_map(Domain::read) {
        let pages = g.len();
        let (a, b) = (addr.max(base), (addr + len).min(base + pages * PAGE));
        if a >= b {
            continue;
        }
        f(g, fl, (a - base) / PAGE, (b - 1 - base) / PAGE, base);
    }
}

/// Whether the page holding `addr` is write-protected for tracking now (signal-safe). Another module opening such a page
/// must leave it read-only, or later writes to it go unnoticed.
pub fn tracking(addr: usize) -> bool {
    if ANY.load(Ordering::Relaxed) == 0 {
        return false;
    }
    locate(addr, 1).is_some_and(|(_, f, p, _)| {
        let st = f[p].load(Ordering::Acquire) & STATE_MASK;
        st == PG_PROT || st == PG_BUSY
    })
}

/// Whether [start, start+len) can be tracked.
/// Guest memory imported as GPU buffers (VK_EXT_external_memory_host), from before the import until its GPU memory is
/// freed. Its pages must stay writable: with NVIDIA's Windows driver, read-only pages under a live import lose the
/// device, even with nothing using the import (TotK imports a pool holding textures this tracking would protect).
/// Textures there are checked by hash instead.
static IMPORTED: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

pub fn imported_add(start: usize, len: usize) {
    IMPORTED.lock().unwrap().push((start, start + len));
}

pub fn imported_remove(start: usize, len: usize) {
    let mut l = IMPORTED.lock().unwrap();
    if let Some(i) = l.iter().position(|&r| r == (start, start + len)) {
        l.swap_remove(i);
    }
}

/// Whether any of [start, start + len) is under a live import: nothing may remove write access from it.
pub fn imported(start: usize, len: usize) -> bool {
    IMPORTED.lock().unwrap().iter().any(|&(a, b)| a < start + len && start < b)
}

pub fn trackable(start: usize, len: usize) -> bool {
    len >= PAGE / 2 && locate(start, len).is_some()
}

/// The sum of the range's write generations, whatever its pages' states. Read before `protect` covers the range, it is
/// the token `generation` gives back while nothing has written there since (see the comment on `Domain`).
pub fn generations(start: usize, len: usize) -> Option<u64> {
    let (g, _, first, last) = locate(start, len)?;
    Some((first..=last).fold(0u64, |s, p| s.wrapping_add(g[p].load(Ordering::Acquire) as u64)))
}

/// The range's current write token, if every page of it is still protected by us (None: check it).
pub fn generation(start: usize, len: usize) -> Option<u64> {
    let (g, f, first, last) = locate(start, len)?;
    let mut sum = 0u64;
    for p in first..=last {
        let fl = f[p].load(Ordering::Acquire);
        if fl & GPU != 0 || (fl & STATE_MASK) != PG_PROT {
            return None;
        }
        sum = sum.wrapping_add(g[p].load(Ordering::Acquire) as u64);
    }
    Some(sum)
}

/// (Re)protects the pages of [start, start+len) and returns the token to remember for this check. Call before reading
/// the contents, so writes made during the check change it. None if the range cannot be tracked now.
pub unsafe fn protect(start: usize, len: usize) -> Option<u64> {
    if imported(start, len) {
        return None;
    }
    let (g, f, first, last) = locate(start, len)?;
    if (first..=last).any(|p| f[p].load(Ordering::Acquire) & GPU != 0) {
        return None;
    }
    // Generations before protecting (see the comment on `Domain`).
    let mut sum = 0u64;
    for p in first..=last {
        sum = sum.wrapping_add(g[p].load(Ordering::Acquire) as u64);
    }
    let page0 = start & !(PAGE - 1);
    let end = (start + len + PAGE - 1) & !(PAGE - 1);

    // Order of page state and mprotect: NONE -> BUSY -> mprotect(Read) -> PROT. Each claimed page's state before the
    // claim is kept: a page claimed while protected (PG_PROT) must go back to PG_PROT if the protect is abandoned (it is
    // still read-only, and PG_NONE would tell the fault handler it is open: every later write would fault forever).
    let mut before: smallvec::SmallVec<[u8; 16]> = smallvec::SmallVec::new();
    let revert = |before: &[u8]| {
        for (k, &st) in before.iter().enumerate() {
            let c = f[first + k].load(Ordering::Acquire);
            if c & STATE_MASK == PG_BUSY {
                f[first + k].store((c & !STATE_MASK) | st, Ordering::Release);
            }
        }
    };
    for p in first..=last {
        loop {
            let cur = f[p].load(Ordering::Acquire);
            if cur & GPU != 0 {
                revert(&before);
                return None;
            }
            let st = cur & STATE_MASK;
            if st == PG_BUSY {
                if !busy_wait(&f[p]) {
                    revert(&before);
                    return None;
                }
                continue;
            }
            // PG_NONE (or PG_PROT) -> PG_BUSY. Protected pages are claimed too: the mprotect below covers them, and a
            // fault that opened one between a look at it and the mprotect (PG_NONE) would be left read-only as PG_NONE,
            // which the fault handler takes for already opened: every later write to the page would fault forever.
            let next = (cur & !STATE_MASK) | PG_BUSY | EVER;
            if f[p].compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                before.push(st as u8);
                if cur & EVER == 0 {
                    ANY.fetch_add(1, Ordering::Relaxed);
                }
                break;
            }
        }
    }

    let r = crate::platform::os::protect(page0, end - page0, crate::platform::os::Prot::Read);
    crate::gpu::backend().pages_reprotected(page0, end - page0);
    if r.is_err() {
        // Protections unchanged: each page keeps the state it had.
        revert(&before);
        return None;
    }

    // mprotect completed: transition PG_BUSY -> PG_PROT
    for p in first..=last {
        let cur = f[p].load(Ordering::Acquire);
        if cur & STATE_MASK == PG_BUSY {
            f[p].store((cur & !STATE_MASK) | PG_PROT, Ordering::Release);
        }
    }

    if log() {
        static N: AtomicUsize = AtomicUsize::new(0);
        if N.fetch_add(1, Ordering::Relaxed) % 2000 == 0 {
            println!(
                "[dirty-track] protect {:#x}+{:#x} token {:#x} faults so far {}",
                start,
                len,
                sum,
                FAULTS.load(Ordering::Relaxed)
            );
        }
    }
    Some(sum)
}

/// Signal-handler hook: a write fault at `addr` on a page we protected makes the page writable and bumps its
/// generation. Returns true if the fault was ours (the faulting instruction can be retried). Pages protected at any
/// point since their last release count as ours, so a second thread faulting on a page another thread's handler just
/// unprotected is retried too.
pub unsafe fn handle_fault(addr: usize) -> bool {
    let Some((g, f, p, _)) = locate(addr, 1) else {
        return false;
    };
    loop {
        let cur = f[p].load(Ordering::Acquire);
        if cur & EVER == 0 {
            return false;
        }
        let st = cur & STATE_MASK;
        if st == PG_NONE {
            // Already made writable by another thread: retry instruction directly
            return true;
        }
        if st == PG_BUSY {
            if !busy_wait(&f[p]) {
                return false;
            }
            continue;
        }
        // Transition PG_PROT -> PG_BUSY before calling mprotect
        let next = (cur & !STATE_MASK) | PG_BUSY;
        if f[p].compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            let page_addr = addr & !(PAGE - 1);
            let _ = crate::platform::os::protect(page_addr, PAGE, crate::platform::os::Prot::ReadWrite);
            crate::gpu::backend().pages_reprotected(page_addr, PAGE);
            g[p].fetch_add(1, Ordering::AcqRel);
            FAULTS.fetch_add(1, Ordering::Relaxed);
            let final_val = (f[p].load(Ordering::Acquire) & !STATE_MASK) | PG_NONE;
            f[p].store(final_val, Ordering::Release);
            return true;
        }
    }
}

/// Another page guard made [start, start+len) writable: the pages tracked here are made read-only again (signal-safe:
/// atomics and mprotect only). Each page is claimed (PG_PROT -> PG_BUSY) around the mprotect: unclaimed, a fault that
/// made the page writable between the state check and the mprotect would leave it read-only as PG_NONE, and every later
/// write to it would fault and be retried forever.
pub unsafe fn reprotect_held(start: usize, len: usize) {
    let Some((_, f, first, last)) = locate(start, len) else { return };
    let claim = |p: usize| {
        let cur = f[p].load(Ordering::Acquire);
        cur & STATE_MASK == PG_PROT
            && f[p].compare_exchange(cur, (cur & !STATE_MASK) | PG_BUSY, Ordering::AcqRel, Ordering::Acquire).is_ok()
    };
    let mut p = first;
    while p <= last {
        if !claim(p) {
            p += 1;
            continue;
        }
        let run = p;
        p += 1;
        while p <= last && claim(p) {
            p += 1;
        }
        let at = (start & !(PAGE - 1)) + (run - first) * PAGE;
        let _ = crate::platform::os::protect(at, (p - run) * PAGE, crate::platform::os::Prot::Read);
        for q in run..p {
            let cur = f[q].load(Ordering::Acquire);
            f[q].store((cur & !STATE_MASK) | PG_PROT, Ordering::Release);
        }
    }
}

/// Makes the protected pages among [first, last] writable and bumps their generations.
unsafe fn unprotect_pages(
    g: &[AtomicU32],
    f: &[AtomicU8],
    first: usize,
    last: usize,
    base: usize,
    extra: u8,
) {
    let mut p = first;
    while p <= last {
        loop {
            let cur = f[p].load(Ordering::Acquire);
            let st = cur & STATE_MASK;
            if st == PG_BUSY {
                if !busy_wait(&f[p]) { break; }
                continue;
            }
            if st != PG_PROT {
                f[p].fetch_or(extra, Ordering::AcqRel);
                p += 1;
                break;
            }
            // Page is PG_PROT: transition contiguous run to PG_BUSY
            let mut run_end = p;
            while run_end <= last {
                let c = f[run_end].load(Ordering::Acquire);
                if c & STATE_MASK == PG_PROT {
                    let next = (c & !STATE_MASK) | PG_BUSY;
                    if f[run_end].compare_exchange_weak(c, next, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                        run_end += 1;
                        continue;
                    }
                }
                break;
            }
            if run_end > p {
                let at = base + p * PAGE;
                let count = run_end - p;
                let _ = crate::platform::os::protect(at, count * PAGE, crate::platform::os::Prot::ReadWrite);
                crate::gpu::backend().pages_reprotected(at, count * PAGE);
                for q in p..run_end {
                    g[q].fetch_add(1, Ordering::AcqRel);
                    let c = f[q].load(Ordering::Acquire);
                    let final_val = (c & !STATE_MASK) | PG_NONE | extra;
                    f[q].store(final_val, Ordering::Release);
                }
                p = run_end;
            }
            break;
        }
    }
}

/// Runs `write`, the engine storing GPU contents into [start, start+len), so that it does not count as a CPU write: the
/// pages' generations stay and protected pages are protected again after. A CPU write to one of those pages in that moment
/// goes unseen, which only matters for other data sharing a page, as the GPU's and the CPU's writes to the same bytes
/// have no order anyway.
pub unsafe fn write_unseen(start: usize, len: usize, write: impl FnOnce()) {
    let Some((_, f, first, last)) = locate(start, len) else {
        write();
        return;
    };
    let page0 = start & !(PAGE - 1);
    let mut claimed: Vec<usize> = Vec::new();
    for p in first..=last {
        loop {
            let cur = f[p].load(Ordering::Acquire);
            match cur & STATE_MASK {
                PG_PROT => {
                    if f[p].compare_exchange_weak(cur, (cur & !STATE_MASK) | PG_BUSY, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                        let at = page0 + (p - first) * PAGE;
                        let _ = crate::platform::os::protect(at, PAGE, crate::platform::os::Prot::ReadWrite);
                        crate::gpu::backend().pages_reprotected(at, PAGE);
                        claimed.push(p);
                        break;
                    }
                }
                PG_BUSY => {
                    if !busy_wait(&f[p]) {
                        break;
                    }
                }
                _ => break,
            }
        }
    }
    write();
    for p in claimed {
        let at = page0 + (p - first) * PAGE;
        let _ = crate::platform::os::protect(at, PAGE, crate::platform::os::Prot::Read);
        crate::gpu::backend().pages_reprotected(at, PAGE);
        let cur = f[p].load(Ordering::Acquire);
        f[p].store((cur & !STATE_MASK) | PG_PROT, Ordering::Release);
    }
}

/// Before the host kernel writes [addr, addr+len) (e.g. read() into a guest buffer): unprotect its pages and mark
/// them written.
pub unsafe fn before_host_write(addr: usize, len: usize) {
    crate::horizon::call_log::note_guest_write(crate::horizon::call_log::GW_KERNEL, addr, len);
    // Pages the GPU backend holds for running GPU work: wait for it.
    crate::gpu::backend().before_host_write(addr, len);
    if ANY.load(Ordering::Relaxed) == 0 {
        return;
    }
    for_each_overlap(addr, len, |g, f, first, last, base| {
        unprotect_pages(g, f, first, last, base, 0)
    });
}

/// GPU work will access [addr, addr+len) through a buffer (it may write, and GPU writes cannot fault): unprotect its
/// pages and never protect them again until released: GPU writes into read-only memory would be lost.
pub fn release_for_gpu(addr: usize, len: usize) {
    crate::gpu::backend().release_for_gpu(addr, len);
    // Flagged also before any page was ever protected: a later protect must not make GPU-written pages read-only.
    for_each_overlap(addr, len, |g, f, first, last, base| unsafe {
        unprotect_pages(g, f, first, last, base, GPU)
    });
    if log() {
        static N: AtomicUsize = AtomicUsize::new(0);
        if N.fetch_add(1, Ordering::Relaxed) % 5000 == 0 {
            println!(
                "[dirty-track] GPU access {:#x}+{:#x}: pages excluded from tracking",
                addr, len
            );
        }
    }
}

/// Guest memory [addr, addr+len) was released: leave its pages writable and forget their flags (they may be reused for
/// anything, including GPU-only data that no longer needs excluding).
pub unsafe fn release(addr: usize, len: usize) {
    if ANY.load(Ordering::Relaxed) == 0 {
        return;
    }
    // Only whole pages: a partial page still holds live neighbours whose flags must stay.
    let first_full = (addr + PAGE - 1) & !(PAGE - 1);
    let end_full = (addr + len) & !(PAGE - 1);
    for_each_overlap(addr, len, |g, f, first, last, base| {
        unprotect_pages(g, f, first, last, base, 0);
        for p in first..=last {
            let a = base + p * PAGE;
            if a >= first_full && a + PAGE <= end_full {
                if f[p].swap(0, Ordering::AcqRel) & EVER != 0 {
                    ANY.fetch_sub(1, Ordering::Relaxed);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The order vulkan/texture.rs take_baseline relies on: generations read before `protect` stop matching once a write
    /// opens a page; read after that write, they come out None, which a later None would match (and the write would be
    /// lost).
    #[test]
    fn a_write_after_reading_the_generations_is_seen() {
        let _ = crate::settings::try_install(crate::settings::resolve([]));
        let _ = std::panic::catch_unwind(|| crate::gpu::install(&crate::gpu::null::NULL));
        let len = 4 * PAGE;
        let base = unsafe { crate::platform::os::alloc(len, crate::platform::os::Prot::ReadWrite) }.unwrap() as usize;
        register_domain(base, len);
        let (at, n) = (base + PAGE, 2 * PAGE);
        let before = generations(at, n);
        assert!(before.is_some());
        let token = unsafe { protect(base, len) }.unwrap();
        assert_eq!(generation(at, n), before, "nothing written: the interior matches");
        assert_eq!(generation(base, len), Some(token));
        // A write to the interior, as the fault handler answers it.
        assert!(unsafe { handle_fault(at + PAGE + 8) });
        unsafe { *((at + PAGE + 8) as *mut u8) = 1 };
        assert_ne!(generation(at, n), before, "a write after the read is a change");
        assert_ne!(generation(base, len), Some(token));
        assert_eq!(generation(at, n), None, "read after the write instead, the token would be None");
        unsafe { release(base, len) };
        unregister_domain(base);
        assert_eq!(generation(at, n), None, "given back");
    }

    #[test]
    fn slots_are_given_back() {
        // Addresses only: nothing here is protected.
        for i in 0..3 * DOMAINS {
            let base = 0x7000_0000_0000 + i * 0x100_0000;
            register_domain(base, 4 * PAGE);
            assert!(locate(base + PAGE, 1).is_some(), "block {i}");
            unregister_domain(base);
            assert!(locate(base + PAGE, 1).is_none());
        }
    }
}
