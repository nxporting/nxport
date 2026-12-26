// The frame rate of the plaza. The framework runs the game's logic at 60 Hz; while gsys::SystemTask's request bit
// (+0x458 bit 0, which scenes set and clear) is copied into the framework (+0x222 bit 0, in the task's pre-calc), each
// present takes two bodies, the first only calc: 30 fps. With the setting above 30 fps the request is dropped right
// after the game sets it, so the framework presents every body (the dynamic controller then picks its own interval).
// The 30 fps setting keeps what the game asked for. Splatoon 3 1.0.0.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::profile::given::{in_main, Given};

/// Where a version keeps it (main + offset).
pub struct At {
    /// The task's pre-calc call that checks the framework's type, before it copies the request into it: its three words
    /// are `ldr x8, [x8]; ldr x1, [x1, ...]; blr x8` (the call's x0 is the framework, x1 its type).
    pub before_copy: usize,
    pub before_copy_code: [u32; 3],
    /// The task's static (the pointer to gsys::SystemTask) and the request word in the task.
    pub task: usize,
    pub request: u64,
}

pub static AT: Given<At> = Given::new();

/// The request bit this frame rate setting overrides.
const BIT: u8 = 1;

/// The game asked for the half rate and the engine dropped it, so the 30 fps setting can give it back.
static DROPPED: AtomicBool = AtomicBool::new(false);

const LDR_X2_FROM_X8: u32 = 0xf940_0102;
const BL: u32 = 0x9400_0000;

/// Replaces the type check's call with one that settles the request first.
///
/// # Safety
/// `base` is the running game's main.
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    let Some(a) = AT.get() else { return };
    let code = vec![LDR_X2_FROM_X8, a.before_copy_code[1], BL];
    match crate::guest::hook::replace_with_call(base, mem_space, a.before_copy, &a.before_copy_code, code, 2, crate::hle!(before_copy(_, _, _))) {
        Ok(()) => println!("[+] Frame rate: the half-rate request is dropped above the 30 fps setting"),
        Err(e) => println!("[!] Frame rate: main+{:#x}: {e}; the game keeps its half rate", a.before_copy),
    }
}

unsafe extern "C" fn before_copy(framework: u64, ty: u64, check: u64) -> u64 {
    settle();
    crate::guest::call(check as usize, &[framework, ty])
}

fn settle() {
    use crate::guest::memory::{read_u64, read_u8, write_u8};
    let Some(a) = AT.get() else { return };
    let Some(task) = read_u64(in_main(a.task)).filter(|&t| t != 0) else { return };
    let Some(request) = read_u8(task + a.request) else { return };
    if crate::host::overlay::fps_mode() == crate::settings::FpsMode::Stock30 {
        if DROPPED.swap(false, Ordering::Relaxed) {
            write_u8(task + a.request, request | BIT);
        }
    } else if request & BIT != 0 {
        DROPPED.store(true, Ordering::Relaxed);
        write_u8(task + a.request, request & !BIT);
    }
}
