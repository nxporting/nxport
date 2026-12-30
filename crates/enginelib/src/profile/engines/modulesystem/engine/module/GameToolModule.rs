// engine::module::GameToolModule: a module retail games make and run with its methods emptied (its name suggests the
// development tools ran in it).

// Hooks: GameToolModule's update (empty in retail) now runs the work queued for the game's threads (game_thread).

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    const RET: u32 = 0xd65f_03c0;
    const B: u32 = 0x1400_0000;
    let (update_at, hook) = (at.update, crate::hle!(update(_, _)));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, update_at, &[RET], vec![B], 0, hook) {
        println!("[!] GameToolModule: main+{update_at:#x}: {e}");
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn update(_module: u64, _context: u64) {
    crate::profile::game_thread::run_pending();
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its update: (module, context).
    pub update: usize,
}
