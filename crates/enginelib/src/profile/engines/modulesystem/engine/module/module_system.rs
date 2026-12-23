// engine::module::ModuleSystem: its per-frame module calc ("ModuleSystem::moduleCalc_", a job on the game's threads),
// which runs the frame's steps and ends with the last.

// Hooks: moduleCalc_'s last step (a tail call) now goes through last_step, which runs it and then the work queued for
// the game's threads (game_thread), as a module's update at the end of the frame's calc.

use std::sync::atomic::{AtomicUsize, Ordering};

static STEP: AtomicUsize = AtomicUsize::new(0);

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    const B: u32 = 0x1400_0000;
    let b = |from: usize, to: usize| B | ((to as i64 - from as i64) >> 2) as u32 & 0x03ff_ffff;
    STEP.store(base + at.step, Ordering::Relaxed);
    let hook = crate::hle!(last_step(_, _));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, at.last_step_call, &[b(at.last_step_call, at.step)], vec![B], 0, hook) {
        println!("[!] ModuleSystem: main+{:#x}: {e}", at.last_step_call);
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn last_step(system: u64, last: u64) -> u64 {
    let r = crate::guest::call(STEP.load(Ordering::Relaxed), &[system, last]);
    crate::profile::game_thread::run_pending_and_between();
    r
}

/// Where a version keeps it (main + offset).
pub struct At {
    /// A step of the frame's calc (system, is the last), and moduleCalc_'s tail call of the last step.
    pub step: usize,
    pub last_step_call: usize,
}
