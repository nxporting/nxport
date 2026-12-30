// The game's memory, read and written with care: an address that is not mapped (or not so) gives None or false instead
// of a fault.

/// How many bytes from `addr` (up to `max`) lie in mapped, readable memory. Covers the game heap arena, not just the
/// module range — live objects live in the heap, far above guest_end.
pub(crate) fn readable_len(addr: u64, max: u64) -> u64 {
    if addr < 0x10000 {
        return 0;
    }
    #[cfg(nx_native)]
    {
        // vm_region returns the containing region or the next one above, so require start <= addr; prot bit 0 = read.
        match unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) } {
            Some((start, end, prot)) if start as u64 <= addr && prot & 1 != 0 => (end as u64 - addr).min(max),
            _ => 0,
        }
    }
    #[cfg(windows)]
    {
        crate::platform::os::readable_len(addr as usize, max as usize) as u64
    }
}

/// The value at `addr`, read as the game's own code reads it: for its objects reached through its own live indexes (an
/// actor its registry holds, that actor's PreActor), which it keeps mapped while they hold them.
/// # Safety
/// `addr` lies in such an object.
pub(crate) unsafe fn load<T: Copy>(addr: u64) -> T {
    (addr as *const T).read_unaligned()
}

/// The pointer at `addr`, as `load` reads it; None if it is null.
/// # Safety
/// As `load`.
pub(crate) unsafe fn load_ptr(addr: u64) -> Option<u64> {
    Some(load::<u64>(addr)).filter(|&p| p != 0)
}

/// Whether [addr, addr+len) is mapped and writable (prot bit 1 = write).
fn writable(addr: u64, len: u64) -> bool {
    #[cfg(nx_native)]
    {
        matches!(
            unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) },
            Some((start, end, prot)) if start as u64 <= addr && addr + len <= end as u64 && prot & 2 != 0
        )
    }
    #[cfg(windows)]
    {
        addr >= 0x10000 && crate::platform::os::writable_len(addr as usize, len as usize) == len as usize
    }
}

/// Whether [addr, addr+len) is entirely mapped and readable (so a raw read won't fault).
pub(crate) fn readable(addr: u64, len: u64) -> bool {
    len != 0 && addr.checked_add(len).is_some() && readable_len(addr, len) == len
}

/// Until dropped, this thread's accesses of the game's memory are made for the game: one of a page a GPU guard holds waits for
/// that work and its write-back, as the game's own does. Not while holding a lock of the engine's.
#[cfg(nx_native)]
pub(crate) fn as_the_game() -> impl Drop {
    crate::gpu::metal::rt_guard::guest_access_scope()
}

#[cfg(not(nx_native))]
pub(crate) fn as_the_game() -> impl Drop {
    struct Scope;
    impl Drop for Scope {
        fn drop(&mut self) {}
    }
    Scope
}

/// Whether [addr, addr+len) is mapped and readable once what the GPU still has of it is written back, which this waits for.
pub(crate) fn readable_by_the_game(addr: u64, len: u64) -> bool {
    #[cfg(nx_native)]
    {
        const PAGE: u64 = 0x4000;
        let _game = as_the_game();
        for page in (addr & !(PAGE - 1)..addr.saturating_add(len)).step_by(PAGE as usize) {
            if crate::gpu::metal::rt_guard::engine_ptr(page as usize).is_some() {
                // SAFETY: a page of the game's memory a guard holds: it is mapped, and the access waits for it to be opened.
                unsafe { std::ptr::read_volatile(page as *const u8) };
            }
        }
    }
    all_readable(addr, len)
}

/// As `readable`, for a range that may span regions of different protection.
pub(crate) fn all_readable(addr: u64, len: u64) -> bool {
    let Some(end) = addr.checked_add(len) else { return false };
    let mut at = addr;
    while at < end {
        match readable_len(at, end - at) {
            0 => return false,
            n => at += n,
        }
    }
    len != 0
}

/// Read a u64 at a mapped guest address (any region); None if the page is unmapped/unreadable. Unaligned-safe.
pub(crate) fn read_u64(addr: u64) -> Option<u64> {
    #[cfg(nx_native)]
    {
        (addr >= 0x10000).then(|| crate::guest::exec::crash_handler::probe_read(addr, 8)).flatten()
    }
    #[cfg(not(nx_native))]
    {
        readable(addr, 8).then(|| unsafe { (addr as *const u64).read_unaligned() })
    }
}

pub(crate) fn read_u32(addr: u64) -> Option<u32> {
    #[cfg(nx_native)]
    {
        (addr >= 0x10000).then(|| crate::guest::exec::crash_handler::probe_read(addr, 4)).flatten().map(|v| v as u32)
    }
    #[cfg(not(nx_native))]
    {
        readable(addr, 4).then(|| unsafe { (addr as *const u32).read_unaligned() })
    }
}

pub(crate) fn read_u8(addr: u64) -> Option<u8> {
    #[cfg(nx_native)]
    {
        (addr >= 0x10000).then(|| crate::guest::exec::crash_handler::probe_read(addr, 1)).flatten().map(|v| v as u8)
    }
    #[cfg(not(nx_native))]
    {
        readable(addr, 1).then(|| unsafe { (addr as *const u8).read() })
    }
}

pub(crate) fn read_f32(addr: u64) -> Option<f32> {
    read_u32(addr).map(f32::from_bits)
}

/// Write a u32 to a mapped, writable guest address; returns false without writing if the page is not writable or not
/// mapped. Used only for live edits the user triggers (e.g. moving an actor by its transform).
pub(crate) fn write_u32(addr: u64, val: u32) -> bool {
    let ok = writable(addr, 4);
    if ok {
        unsafe { (addr as *mut u32).write_unaligned(val) };
    }
    ok
}

/// Write a u8, as write_u32.
pub(crate) fn write_u8(addr: u64, val: u8) -> bool {
    let ok = writable(addr, 1);
    if ok {
        unsafe { (addr as *mut u8).write(val) };
    }
    ok
}

pub(crate) fn write_f32(addr: u64, val: f32) -> bool {
    write_u32(addr, val.to_bits())
}

/// The code of `object`'s virtual method at byte `offset` of its class's method table.
pub(crate) fn method(object: u64, offset: u64) -> Option<usize> {
    read_u64(read_u64(object)? + offset).map(|f| f as usize).filter(|&f| readable_exec(f))
}

/// Whether the 4-byte instruction at `addr` is the game's code: natively a mapped, executable region (prot bit 2); where
/// guest code is lifted its pages are data to the host, so the loaded modules' code ranges, which stay mapped while the
/// game runs. Answered without VirtualQuery, whose cost grows with the length of the region it is asked about.
pub(crate) fn readable_exec(addr: usize) -> bool {
    #[cfg(nx_native)]
    {
        matches!(
            unsafe { crate::guest::exec::crash_handler::vm_region(addr) },
            Some((start, end, prot)) if start <= addr && addr + 4 <= end && prot & 4 != 0
        )
    }
    #[cfg(windows)]
    {
        // main's text as the loader loaded it (aot registers no main.text where the game runs lifted), else a code
        // region aot has registered (the SDK, modules).
        let base = crate::guest::loader::main_base();
        (base != 0 && addr >= base && addr + 4 <= base + crate::guest::loader::main_text_size()) || crate::guest::exec::aot::in_region(addr, 4)
    }
}

/// Read a short NUL-terminated printable-ASCII string (e.g. an actor-name pointer). None if not printable ASCII.
pub(crate) fn read_cstr(addr: u64, max: usize) -> Option<String> {
    // Bound the scan to readable memory so a name near a region edge does not fault.
    let n = readable_len(addr, max as u64);
    if n == 0 {
        return None;
    }
    let mut s = String::new();
    for i in 0..n {
        let c = unsafe { (addr as *const u8).add(i as usize).read() };
        if c == 0 {
            return (!s.is_empty()).then_some(s);
        }
        if !(0x20..0x7f).contains(&c) {
            return None;
        }
        s.push(c as char);
    }
    (!s.is_empty()).then_some(s)
}

#[cfg(all(test, nx_native))]
mod tests {
    use super::*;

    #[test]
    fn reads_of_unmapped_memory_give_none_and_mapped_give_values() {
        // SAFETY: installs the process's handlers, as the engine does at start.
        unsafe { crate::guest::exec::crash_handler::install_signal_handlers() };
        let page = unsafe { libc::mmap(std::ptr::null_mut(), 0x8000, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) } as u64;
        assert_ne!(page, u64::MAX);
        unsafe { ((page + 0x10) as *mut u64).write(0x1122_3344_5566_7788) };
        assert_eq!(read_u64(page + 0x10), Some(0x1122_3344_5566_7788));
        assert_eq!(read_u32(page + 0x10), Some(0x5566_7788));
        assert_eq!(read_u8(page + 0x10), Some(0x88));
        // The second 16 KiB page is closed (not unmapped: another thread could take its place): a read of it fails, and one
        // that crosses into it does too.
        unsafe { libc::mprotect((page + 0x4000) as *mut _, 0x4000, libc::PROT_NONE) };
        assert_eq!(read_u64(page + 0x4000), None);
        assert_eq!(read_u64(page + 0x4000 - 4), None);
        assert_eq!(read_u32(page + 0x4000 - 4), Some(0));
        assert_eq!(read_u64(0), None);
        // A page that cannot be read.
        unsafe { libc::mprotect(page as *mut _, 0x4000, libc::PROT_NONE) };
        assert_eq!(read_u32(page + 0x10), None);
        // In a signal handler, where the fault could not be taken: the address is asked for.
        crate::guest::exec::crash_handler::HANDLING.set(true);
        assert_eq!(read_u32(page + 0x10), None);
        crate::guest::exec::crash_handler::HANDLING.set(false);
        // The read where there is a value is made in less time than the query of the address space took.
        unsafe { libc::mprotect(page as *mut _, 0x4000, libc::PROT_READ) };
        let n = 200_000;
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(read_u64(std::hint::black_box(page + 0x10)));
        }
        let probe = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..n {
            std::hint::black_box(readable(std::hint::black_box(page + 0x10), 8));
        }
        let queried = t.elapsed();
        println!("probe read {:?} per read, readable() {:?} per call", probe / n, queried / n);
        assert!(probe < queried);
        unsafe { libc::munmap(page as *mut _, 0x4000) };
    }
}
