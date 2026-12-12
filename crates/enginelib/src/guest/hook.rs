// Calls to the engine's functions put into the game's code.

/// Replaces `expected` at main+`at` with `code`, whose word `call` (BL or B) gets the offset of a trampoline for `hle_fn`.
/// # Safety
/// `base` is the running game's main, `hle_fn` a function of the signature the code calls it with.
pub unsafe fn replace_with_call(
    base: usize,
    mem_space: &mut super::loader::GuestMemorySpace,
    at: usize,
    expected: &[u32],
    mut code: Vec<u32>,
    call: usize,
    hle_fn: *const (),
) -> Result<(), &'static str> {
    let site = (base + at) as *mut u32;
    if (0..expected.len()).any(|k| std::ptr::read(site.add(k)) != expected[k]) {
        return Err("unexpected code");
    }
    let tramp = mem_space.make_hle_trampoline(hle_fn) as usize;
    let d = tramp as i64 - (site as usize + call * 4) as i64;
    if d.abs() >= 1 << 27 {
        return Err("the trampoline is out of branch range");
    }
    code[call] |= (d >> 2) as u32 & 0x03ff_ffff;
    for (k, w) in code.iter().enumerate() {
        std::ptr::write(site.add(k), *w);
    }
    crate::platform::os::flush_icache(site as usize, code.len() * 4);
    Ok(())
}

/// A virtual method of the game's whose vtable slot can hold one of the engine's instead: the slot, the game's own method,
/// and the engine's (a trampoline for it).
pub struct Override {
    slot: usize,
    pub own: usize,
    ours: usize,
}

impl Override {
    /// The vtable slot main+`slot`, which must hold main+`method`, with a trampoline for `hle_fn` made for it; the game's
    /// own method stays in the slot until `set`.
    /// # Safety
    /// `base` is the running game's main, `hle_fn` a function of the method's signature.
    pub unsafe fn new(
        base: usize,
        mem_space: &mut super::loader::GuestMemorySpace,
        slot: usize,
        method: usize,
        hle_fn: *const (),
    ) -> Result<Override, &'static str> {
        if std::ptr::read((base + slot) as *const usize) != base + method {
            return Err("the slot holds another method");
        }
        Ok(Override { slot: base + slot, own: base + method, ours: mem_space.make_hle_trampoline(hle_fn) as usize })
    }

    /// Puts the engine's method in the slot, or the game's own back.
    pub fn set(&self, ours: bool) {
        // SAFETY: a vtable slot, which either method serves (same signature); written whole.
        unsafe {
            (*(self.slot as *const std::sync::atomic::AtomicUsize))
                .store(if ours { self.ours } else { self.own }, std::sync::atomic::Ordering::Release)
        };
    }
}
