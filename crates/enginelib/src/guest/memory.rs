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

/// Read a u64 at a mapped guest address (any region); None if the page is unmapped/unreadable. Unaligned-safe.
pub(crate) fn read_u64(addr: u64) -> Option<u64> {
    readable(addr, 8).then(|| unsafe { (addr as *const u64).read_unaligned() })
}

pub(crate) fn read_u32(addr: u64) -> Option<u32> {
    readable(addr, 4).then(|| unsafe { (addr as *const u32).read_unaligned() })
}

pub(crate) fn read_u8(addr: u64) -> Option<u8> {
    readable(addr, 1).then(|| unsafe { (addr as *const u8).read() })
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
