// The game's memory, read and written with care: an address that is not mapped (or not so) gives None or false instead
// of a fault.

/// Whether [addr, addr+len) is entirely in one mapped, readable VM region (so a raw read won't fault). Covers the game
/// heap arena, not just the module range — live objects live in the heap, far above guest_end.
pub(crate) fn readable(addr: u64, len: u64) -> bool {
    if addr < 0x10000 || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else { return false };
    match unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) } {
        // vm_region returns the containing region or the next one above, so require start <= addr; prot bit 0 = read.
        Some((start, rend, prot)) => start as u64 <= addr && end <= rend as u64 && prot & 1 != 0,
        None => false,
    }
}

/// Read a u64 at a mapped guest address (any region); None if the page is unmapped/unreadable. Unaligned-safe.
pub(crate) fn read_u64(addr: u64) -> Option<u64> {
    readable(addr, 8).then(|| unsafe { (addr as *const u64).read_unaligned() })
}

pub(crate) fn read_u32(addr: u64) -> Option<u32> {
    readable(addr, 4).then(|| unsafe { (addr as *const u32).read_unaligned() })
}

pub(crate) fn read_f32(addr: u64) -> Option<f32> {
    read_u32(addr).map(f32::from_bits)
}

/// Write a u32 to a mapped, writable guest address (prot bit 1 = write); returns false without writing if the page is
/// not writable or not mapped. Used only for live edits the user triggers (e.g. moving an actor by its transform).
pub(crate) fn write_u32(addr: u64, val: u32) -> bool {
    let ok = matches!(
        unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) },
        Some((start, end, prot)) if start as u64 <= addr && addr + 4 <= end as u64 && prot & 2 != 0
    );
    if ok {
        unsafe { (addr as *mut u32).write_unaligned(val) };
    }
    ok
}

pub(crate) fn write_f32(addr: u64, val: f32) -> bool {
    write_u32(addr, val.to_bits())
}

/// Whether the 4-byte instruction at `addr` lies in a mapped, executable region (prot bit 2 = execute).
pub(crate) fn readable_exec(addr: usize) -> bool {
    matches!(
        unsafe { crate::guest::exec::crash_handler::vm_region(addr) },
        Some((start, end, prot)) if start <= addr && addr + 4 <= end && prot & 4 != 0
    )
}

/// Read a short NUL-terminated printable-ASCII string (e.g. an actor-name pointer). None if not printable ASCII.
pub(crate) fn read_cstr(addr: u64, max: usize) -> Option<String> {
    // Bound the scan to the mapped region so a name near a region edge does not fault.
    let region_end = unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) }
        .filter(|&(start, _, prot)| start as u64 <= addr && prot & 1 != 0)
        .map(|(_, end, _)| end as u64)?;
    let mut s = String::new();
    for i in 0..max as u64 {
        if addr + i >= region_end {
            break;
        }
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
