// Splatoon 3 1.0.0 (main build id 19FE149D2955756C21EEF824F9C7D966): where it keeps what the engine's code uses.

/// Installs this version's hooks, before the game's code runs.
pub unsafe fn install_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    crate::profile::engines::modulesystem::engine::module::module_system::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::engine::module::module_system::At { step: 0x3dac8b4, last_step_call: 0x3dac544 },
    );
}
