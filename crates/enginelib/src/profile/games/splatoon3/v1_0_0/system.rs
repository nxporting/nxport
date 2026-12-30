// The module system and the pause. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    modulesystem::engine::module::module_system::install(
        base,
        mem_space,
        modulesystem::engine::module::module_system::At { step: 0x3dac8b4, last_step_call: 0x3dac544 },
    );
    // engine::system::PauseMgr (types of 0x20 bytes: stops a u64 at +0x10, askers +0x18; things are records sorted by
    // hash, a thing's bit its index), and the editor's freeze through the game's own DebugPause (PauseConfig).
    modulesystem::engine::system::pause_mgr::AT.give(modulesystem::engine::system::pause_mgr::At {
        instance: 0x59aadd8,
        hash: 0xf7694c,
        release: 0x3e0a60c,
        type_count: 0x0,
        types: 0x8,
        things: 0x18,
        things_kind: modulesystem::engine::system::pause_mgr::Things::Records { stride: 0x10 },
        things_size: 0x10,
        told: 0x38,
        type_stops: 0x10,
        stop_words: 1,
        type_asked: 0x18,
    });
    modulesystem::engine::system::map_edit_pause::EDITOR_PAUSE.give(modulesystem::engine::system::map_edit_pause::EditorPause::Game(c"DebugPause"));
}
