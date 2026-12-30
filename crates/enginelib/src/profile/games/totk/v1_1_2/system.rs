// The module system, its modules, the pause and the warp. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::libs;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    // The systems main+0x462add8's object owns (+0x1e8, by the getter main+0xcec860, which checks the thread; TotK 1.1.2).
    modulesystem::engine::system::system_registry::AT.give(modulesystem::engine::system::system_registry::At {
        owner: 0x462add8,
        registry_of: 0xcec860,
        count: 0x50,
        systems: 0x58,
    });
    // The warp (TotK 1.1.2): system 0x20 (its getter main+0x12026c0); main+0x198ed5c is what the
    // map screen (main+0x1afe0b0) calls to go to a place.
    modulesystem::engine::system::warp::AT.give(modulesystem::engine::system::warp::At {
        number: 0x20,
        warp: 0x198ed5c,
    });
    modulesystem::engine::system::pause_mgr::AT.give(modulesystem::engine::system::pause_mgr::At {
        instance: 0x47251a8,
        hash: 0x688b3c,
        release: 0xf60d28,
        type_count: 0x0,
        types: 0x8,
        things: 0x10,
        things_kind: modulesystem::engine::system::pause_mgr::Things::Table { bits: 0x18 },
        things_size: 0x24,
        told: 0x48,
        type_stops: 0xc,
        stop_words: 2,
        type_asked: 0x1c,
    });
    modulesystem::engine::module::module_system::MODULES_AT.give(
        modulesystem::engine::module::module_system::ModulesAt {
            instance: 0x4723920,
            count: 0x1f8,
            modules: 0x200,
            name: 0xc8,
            shown_name: 0xd0,
            meta: 0xd8,
            color: 0xf8,
            draw: 0xa8,
            flags: 0x20,
            // Chemistry's drawing (main+0x11fd6f4, main+0x11fd820) tests bit 6; its 2D half does nothing in retail.
            draws: &[(0x42e00b8, 6)],
        },
    );
    modulesystem::engine::module::module_system::install_draws(
        base,
        mem_space,
        0x2aef370,
        libs::gsys::model_scene::is_world_layer,
    );
    modulesystem::engine::module::game_tool_module::install(
        base,
        mem_space,
        modulesystem::engine::module::game_tool_module::At { update: 0x28420a0 },
    );
}
