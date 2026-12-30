// Hook sites in the game's code that call an engine function with every register kept, for code that has no room for a
// call (the changes are in the middle of a function that uses the registers around them).
//
// The block saves x0-x17, x19-x24, d8-d11, q0-q7, q16-q31, x30 and the flags in a frame of FRAME bytes, calls
// `hook(frame, id)` and restores them, so the hook reads and writes the registers through the frame. The word at the site
// is replaced by a branch to the block, which runs the game's word before the hook, after it, or not at all.

use crate::guest::loader::GuestMemorySpace;

pub const FRAME: usize = 0x280;
/// Offsets in the frame.
pub const X0: usize = 0x0;
pub const X8: usize = 0x40;
pub const X9: usize = 0x48;
pub const X19: usize = 0x90;
pub const X20: usize = 0x98;
pub const D8: usize = 0xd0;
pub const Q0: usize = 0x100;
pub const Q16: usize = 0x180;

#[derive(Clone, Copy, PartialEq)]
pub enum Word {
    /// The game's word runs before the hook (the hook reads or changes its result).
    Before,
    /// The game's word runs after the hook (the hook changes memory or registers it reads).
    After,
    /// The hook does what the word did.
    Replaced,
    /// The site is a function's first word: the hook returns whether the function is skipped (the caller gets control back at once).
    Skip,
}

pub struct Site {
    pub at: usize,
    pub word: u32,
    pub when: Word,
    pub id: u32,
}

fn stp_x(a: u32, b: u32, off: u32) -> u32 {
    0xa900_0000 | (off / 8) << 15 | b << 10 | 31 << 5 | a
}
fn ldp_x(a: u32, b: u32, off: u32) -> u32 {
    0xa940_0000 | (off / 8) << 15 | b << 10 | 31 << 5 | a
}
fn stp_d(a: u32, b: u32, off: u32) -> u32 {
    0x6d00_0000 | (off / 8) << 15 | b << 10 | 31 << 5 | a
}
fn stp_q(a: u32, b: u32, off: u32) -> u32 {
    0xad00_0000 | (off / 16) << 15 | b << 10 | 31 << 5 | a
}
fn ldp_q(a: u32, b: u32, off: u32) -> u32 {
    0xad40_0000 | (off / 16) << 15 | b << 10 | 31 << 5 | a
}

/// Puts the sites in main (at `base`): the word at each must be the one given (none is changed otherwise). `hook` is the engine's function (a
/// trampoline for it is made); returns the first error.
///
/// # Safety
/// `base` is the running game's main; `hook` takes (frame address, site id).
pub unsafe fn install(
    base: usize,
    mem_space: &mut GuestMemorySpace,
    sites: &[Site],
    hook: *const (),
) -> Result<(), String> {
    for s in sites {
        if std::ptr::read((base + s.at) as *const u32) != s.word {
            return Err(format!("main+{:#x}: unexpected code", s.at));
        }
    }
    let tramp = mem_space.make_hle_trampoline(hook) as usize;
    for s in sites {
        let site = (base + s.at) as *mut u32;
        let mut code: Vec<u32> = Vec::new();
        if s.when == Word::Before {
            code.push(s.word);
        }
        code.push(0xd100_03ff | (FRAME as u32) << 10); // sub sp, sp, #FRAME
        for r in (0..18).step_by(2) {
            code.push(stp_x(r, r + 1, r * 8));
        }
        code.push(stp_x(19, 20, X19 as u32));
        code.push(stp_x(21, 22, X19 as u32 + 0x10));
        code.push(stp_x(23, 24, X19 as u32 + 0x20));
        code.push(0xd53b_4209); // mrs x9, nzcv
        code.push(stp_x(30, 9, 0xc0));
        code.push(stp_d(8, 9, D8 as u32));
        code.push(stp_d(10, 11, D8 as u32 + 0x10));
        for k in 0..4 {
            code.push(stp_q(2 * k, 2 * k + 1, Q0 as u32 + 0x20 * k));
        }
        for k in 0..8 {
            code.push(stp_q(16 + 2 * k, 17 + 2 * k, Q16 as u32 + 0x20 * k));
        }
        code.push(0x9100_03e0); // mov x0, sp
        code.push(0xd280_0001 | s.id << 5); // mov x1, #id
        let call = code.len();
        code.push(0x9400_0000); // bl hook
        let mut restore: Vec<u32> = Vec::new();
        for k in (0..8).rev() {
            restore.push(ldp_q(16 + 2 * k, 17 + 2 * k, Q16 as u32 + 0x20 * k));
        }
        for k in (0..4).rev() {
            restore.push(ldp_q(2 * k, 2 * k + 1, Q0 as u32 + 0x20 * k));
        }
        restore.push(ldp_x(30, 9, 0xc0));
        restore.push(0xd51b_4209); // msr nzcv, x9
        for r in (0..18).step_by(2).rev() {
            restore.push(ldp_x(r, r + 1, r * 8));
        }
        restore.push(0x9100_03ff | (FRAME as u32) << 10); // add sp, sp, #FRAME
        if s.when == Word::Skip {
            // x0 holds the hook's answer: zero goes on, else the registers are restored and the function returns.
            code.push(0xb400_0000 | (restore.len() as u32 + 2) << 5); // cbz x0, past the return
            code.extend(restore.iter());
            code.push(0xd65f_03c0); // ret
        }
        code.extend(restore.iter());
        if s.when == Word::After || s.when == Word::Skip {
            code.push(s.word);
        }
        let back = code.len();
        code.push(0x1400_0000);
        let block = mem_space.make_code_block(code.len()) as *mut u32;
        let rel = |from: usize, to: usize| -> Result<u32, String> {
            let d = to as i64 - from as i64;
            if d.abs() >= 1 << 27 {
                return Err(format!("main+{:#x}: out of branch range", s.at));
            }
            Ok((d >> 2) as u32 & 0x03ff_ffff)
        };
        code[call] |= rel(block as usize + call * 4, tramp)?;
        code[back] |= rel(block as usize + back * 4, site as usize + 4)?;
        let to_block = 0x1400_0000 | rel(site as usize, block as usize)?;
        for (k, c) in code.iter().enumerate() {
            std::ptr::write(block.add(k), *c);
        }
        crate::platform::os::flush_icache(block as usize, code.len() * 4);
        std::ptr::write(site, to_block);
        crate::platform::os::flush_icache(site as usize, 4);
    }
    Ok(())
}
