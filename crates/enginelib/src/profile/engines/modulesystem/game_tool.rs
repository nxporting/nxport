// The module ModuleSystem's development tools were in: GameToolModule. Retail games still make it and run it, its methods
// emptied; what the editor has the game do each frame is done in them again.

/// Where the game's are (main + offset).
pub struct Addrs {
    /// GameToolModule's update, empty: (module, context).
    pub update: usize,
}

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    const RET: u32 = 0xd65f_03c0;
    const B: u32 = 0x1400_0000;
    let (at, hook) = (addrs.update, crate::hle!(update(_, _)));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, at, &[RET], vec![B], 0, hook) {
        println!("[!] GameToolModule: main+{at:#x}: {e}");
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn update(_module: u64, _context: u64) {
    crate::editor::game_thread::run_pending();
}
