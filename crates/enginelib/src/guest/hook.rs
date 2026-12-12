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
