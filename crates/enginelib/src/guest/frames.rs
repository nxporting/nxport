// Guest call chains: the frame-record chain from an HLE function's frame, through its entry stub, into the guest's
// stack.

use std::sync::atomic::{AtomicUsize, Ordering};

/// The HLE trampoline pool (native execution; lifted code calls HLE functions directly, without stubs).
static STUBS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

pub(crate) fn set_hle_stubs(start: usize, end: usize) {
    STUBS[0].store(start, Ordering::Release);
    STUBS[1].store(end, Ordering::Release);
}

/// Whether `addr` lies in the HLE trampoline pool (a return address there is an HLE entry stub's).
pub(crate) fn in_hle_stubs(addr: usize) -> bool {
    addr >= STUBS[0].load(Ordering::Acquire) && addr < STUBS[1].load(Ordering::Acquire)
}

/// Whether `a` can be a frame record of the calling thread: on its guest stack, or on its host stack above the current
/// stack pointer. x29 is not always a frame pointer (code built without frame pointers keeps data in it), so walks check
/// every record before reading it.
pub(crate) fn frame_ok(a: usize) -> bool {
    if a & 7 != 0 || a < 0x1_0000_0000 {
        return false;
    }
    if let Some((lo, hi)) = crate::horizon::thread_stack::current_bounds() {
        if a >= lo && a + 16 <= hi {
            return true;
        }
    }
    let sp: usize;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags))
    };
    #[cfg(not(target_arch = "aarch64"))]
    {
        let x = 0u8;
        sp = &x as *const u8 as usize;
    }
    a >= sp && a < sp + (16 << 20)
}

/// Calls `f` with each return address up the frame-record chain from `fp` (x29 inside an HLE function, or a guest frame
/// pointer), innermost first, over at most `max` records; HLE entry stubs are skipped. The chain must go up the stack,
/// except from a stub's frame, which returns into the guest's stack (another stack natively). `f` returns false to stop.
pub(crate) unsafe fn walk(mut fp: usize, max: usize, mut f: impl FnMut(usize) -> bool) {
    for _ in 0..max {
        if !frame_ok(fp) {
            return;
        }
        let next = *(fp as *const usize);
        let ret = *((fp + 8) as *const usize);
        let stub = in_hle_stubs(ret);
        if !stub && !f(ret) {
            return;
        }
        if next <= fp && !stub {
            return;
        }
        fp = next;
    }
}

/// `addr`'s offset in main's image, when it lies there (never before main is loaded: its size is 0 until then).
pub(crate) fn main_offset(addr: usize) -> Option<usize> {
    let base = crate::guest::loader::main_base();
    let size = crate::guest::loader::main_size();
    (addr >= base && addr - base < size).then(|| addr - base)
}

/// Up to `out.len()` return addresses into main (main offsets, innermost first) up the chain from `fp`.
pub(crate) unsafe fn main_callers(fp: usize, out: &mut [u32]) -> usize {
    let mut n = 0;
    walk(fp, 64, |ret| {
        if n == out.len() {
            return false;
        }
        if let Some(off) = main_offset(ret) {
            out[n] = off as u32;
            n += 1;
        }
        true
    });
    n
}

/// The return addresses up the chain from `fp` as text (main's as main+offset), at most `max`.
pub(crate) unsafe fn chain_text(fp: usize, max: usize) -> String {
    let mut chain = Vec::new();
    walk(fp, 64, |ret| {
        chain.push(match main_offset(ret) {
            Some(off) => format!("main+{off:#x}"),
            None => format!("{ret:#x}"),
        });
        chain.len() < max
    });
    chain.join(" <- ")
}
