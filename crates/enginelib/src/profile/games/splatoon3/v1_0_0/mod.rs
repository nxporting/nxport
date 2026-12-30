// Splatoon 3 1.0.0 (main build id 19FE149D2955756C21EEF824F9C7D966): where it keeps what the engine's code uses.

mod actor;
mod ares;
mod banc;
mod drawn;
mod editor;
mod enhancements;
mod graphics;
mod physics;
mod sead;
mod spl;
mod system;
mod ui;

/// Installs this version's hooks, before the game's code runs.
pub unsafe fn install_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    enhancements::install(base, mem_space);
    sead::install(base, mem_space);
    ares::give();
    system::install(base, mem_space);
    actor::install(base, mem_space);
    banc::install(base, mem_space);
    drawn::install(base, mem_space);
    physics::give();
    graphics::install(base, mem_space);
    ui::give();
    spl::install(mem_space);
    editor::install(base, mem_space);
}
