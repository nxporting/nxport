// TotK 1.1.2's occlusion query object, as its query read (main+0x10c4d44) sees it: journalled for --journal-occl-reads.

/// --journal-occl-reads: the game's occlusion query read (main+0x10c4d44, hooked in mod.rs), called with a query
/// object. The object keeps three report slots at +0x00 / +0x20 / +0x40 of its report buffer ([obj+8]:
/// GPU address at +0x48, memory pool at +0x50; the pool's CPU pointer at +0x100, its GPU base at [[+0x110]+0x18]), a
/// state byte per slot (+0x22..+0x24: 1 = issued, advanced to 3, or to 2 with flag bit 2; 3 = readable), the result at
/// +0x18 (reset to -1) and flags at +0x20 (bit 1 visible, bit 0 result read). The first slot in state 3 is read:
/// count 0 clears bit 1, else it stays set; no readable slot leaves "visible, no result". Journals the object's state
/// before the read: `occl-read obj <obj> fl <flags> st <s0>,<s1>,<s2> <host addr>=<count> ...` (match the
/// addresses with the `@` addresses of the `occl` lines).
pub(crate) unsafe extern "C" fn journal_read(obj: usize) {
    if !crate::gpu::history::journal_on() || obj < 0x10000 {
        return;
    }
    let rd = |a: usize| -> usize {
        if a >= 0x10000 {
            *(a as *const usize)
        } else {
            0
        }
    };
    let buf = rd(obj + 8);
    let pool = if buf != 0 { rd(buf + 0x50) } else { 0 };
    let cpu = if pool != 0 { rd(pool + 0x100) } else { 0 };
    let p110 = if pool != 0 { rd(pool + 0x110) } else { 0 };
    let off = if p110 != 0 {
        rd(buf + 0x48).wrapping_sub(rd(p110 + 0x18))
    } else {
        0
    };
    let b = |o: usize| *((obj + o) as *const u8);
    let slots: Vec<String> = (0..3)
        .map(|k| {
            let a = cpu.wrapping_add(off).wrapping_add(0x20 * k);
            if cpu != 0 {
                format!("{:#x}={}", a, *(a as *const u64) as i64)
            } else {
                "-".to_string()
            }
        })
        .collect();
    let thread = std::thread::current();
    let line = format!(
        "occl-read obj {:#x} fl {:#x} st {},{},{} {} t {:.3} {}",
        obj,
        b(0x20),
        b(0x22),
        b(0x23),
        b(0x24),
        slots.join(" "),
        crate::platform::clock::now_secs() * 1e3,
        thread.name().unwrap_or("?")
    );
    crate::gpu::history::journal(|| line);
}
