// Map files: the module that loads them, what they place, rails. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    modulesystem::engine::banc::pre_actor_renderer::AT.give(modulesystem::engine::banc::pre_actor_renderer::At {
        pre_actor_slot: 0x28,
        unit_slot: 0x100,
        pre_actor_instance_first: 0x30,
        pre_actor_instance_second: 0x38,
        // Multiplied at main+0x8ae694.
        type_scale: 0xb0,
        moving_groups: 0x120,
        handle_instance: 0x8,
        instance_matrix: 0x30,
        instance_scale: 0x60,
        instance_flags: 0x90,
        instance_shown: 1 << 0,
        instance_moved: 1 << 1,
        model_instanced: 0x40,
        model_unit: 0x58,
        unit_size: 0xc,
        model_flags: 0x354,
        model_method_place: 0x2a8,
        drawn_flags: 0x8,
        drawn_shown: 1 << 0,
        instance_block: 0x10,
        instance_slot: 0x92,
        instance_row: 0x7a,
        block_memory: 0x78,
        block_slot_size: 0x38,
        block_slots: 0x40,
        block_buffers: 0x42,
        block_method_alignment: 0x20,
        instanced_list: 0x10,
        instanced_count: 0x22,
        instance_pre_actor: 0x18,
        unit_center: 0x0,
        placed_matrix: 0x24581b4,
        place_instanced: 0x8b108c,
        drawn_model: 0x853de4,
    });
    // The actor takes the placement again at main+0x2450734 (its vtable's 41st method).
    modulesystem::engine::banc::pre_actor::PLACEMENT_AT.give(modulesystem::engine::banc::pre_actor::PlacementAt {
        position: 0x40,
        rotation: 0x4c,
        scale: 0x70,
        actor_pre_actor: 0x370,
        actor_method_replace: 41,
    });
    modulesystem::engine::banc::pre_actor::AT.give(modulesystem::engine::banc::pre_actor::At {
        size: 0x100,
        actor_type: 0x18,
        actor: 0x20,
        hash: 0x88,
        type_name: 0x14,
        type_name_held: false,
        flags: 0x98,
        flag_taken_out: 1 << 23,
        flags_hidden: 0x80_0783,
        flag_of_entry: 1 << 28,
        in_use: 0x100,
        group: Some(0xa4),
        copied: [(0x90, 4), (0xb0, 13), (0xc0, 13), (0xac, 2), (0xf8, 8)],
        static_compound: 0xa8,
        own_bodies: Some((0x9c, 1)),
        // Set from the type at main+0xada014 and main+0xb79f70, refused at main+0x8ad594, cleared at main+0x77b9c0.
        flag_only_drawn: Some(1 << 21),
    });
    modulesystem::engine::banc::bcett::STORAGE.give(modulesystem::engine::banc::bcett::Storage::Loose);
    modulesystem::engine::banc::banc_module::AT.give(modulesystem::engine::banc::banc_module::At {
        instance: 0x471f6e0,
        room: 0x140,
        records: 0x148,
        record_stride: 0x2e0,
        record_path: 0x28,
        record_transform: 0x248,
        ring: 0x298,
        ring_room: 0x2a0,
        ring_start: 0x2a4,
        ring_count: 0x2a8,
        ring_stride: 0x10,
        // As the loader claims one (main+0xb77d70) and says how far it is (3: to be placed, 4: being placed, 5: going).
        group: Some(modulesystem::engine::banc::banc_module::GroupAt { group: 0x278, no_group: 0x8000_0000, state: 0x2d8, state_bits: 7 }),
    });
    // Rail manager: static main+0x47239d8; slot count +0x8, slots +0x10 (0x60 each: rail capacity +0x0, rails +0x8,
    // reader / writer lock +0x30); a rail (0x48) has its point count at +0x10 and its points at +0x18 (0x50 each:
    // Translate +0x10, Control1 +0x1c). Lookup by hash main+0xb834fc; the lock's write lock / unlock main+0x2b15c80 /
    // main+0x2b15c90, as the builder main+0xb81b28 takes it.
    {
        use crate::profile::engines::modulesystem::engine::banc::rail_mgr;
        rail_mgr::AT.give(rail_mgr::At {
            instance: 0x47239d8,
            slot_count: 0x8,
            slots: 0x10,
            slot_size: 0x60,
            slot_capacity: 0x0,
            slot_rails: 0x8,
            slot_lock: 0x30,
            rail_size: 0x48,
            rail_point_count: 0x10,
            rail_points: 0x18,
            point_size: 0x50,
            point_translate: 0x10,
            point_control1: 0x1c,
            find: 0xb834fc,
            lock_write: 0x2b15c80,
            unlock_write: 0x2b15c90,
        });
    }
    modulesystem::engine::banc::placement_mgr::AT.give(modulesystem::engine::banc::placement_mgr::At {
        instance: 0x471f4a8,
        add: 0xad9714,
        let_go: Some(0xadca58),
        free: 0xadb6ec,
        spawn: 0xabb534,
        ask_spawn: modulesystem::engine::banc::placement_mgr::AskSpawn::Call(0x124fb20),
        take_out: modulesystem::engine::banc::placement_mgr::TakeOut::Call(0x78cff0),
        show: 0xabe4bc,
        group_tables: [(0xa8, 0xb0), (0xb8, 0xc0)],
        group_stride: 0x68,
        group_capacity: 0,
        group_pre_actors: 8,
        no_group: 0xffff_ffff,
        // Its worker (main+0x8abc80) sorts them (main+0x8b3990); the loader asks at main+0xb7836c.
        by_distance: 0x471f498,
        by_distance_flags: 0x11c,
        by_distance_sort: [0x4000, 0x800],
    });
    // The map grid at +0xed00 of the map system (main+0xab2860's object; main+0xab32b8 maps places to areas "%c-%c" with
    // it): system 6 (its getter main+0x703b98).
    modulesystem::engine::banc::banc_module::MAP_GRID.give(modulesystem::engine::banc::banc_module::MapGrid {
        system: 6,
        grid: 0xed00,
    });
    modulesystem::engine::banc::live_edits::install(
        base,
        mem_space,
        0x45fd140,
        modulesystem::engine::banc::live_edits::At {
            delegate_entry: 0x18,
            delegate_placed: 0x20,
            entry_position: 0x0,
            entry_rotation: 0xc,
            entry_scale: 0x18,
            entry_hash: 0x38,
            fill_in: 0x245e8f8,
            // The map loader's delegate (main+0xb78cbc) and the entry record of main+0xb7d014; main+0x245e8f8 reads them.
            new: Some(modulesystem::engine::banc::live_edits::NewAt {
                vtable: 0x45fd140,
                delegate_size: 0x30,
                delegate_next: 0x8,
                entry_size: 0x80,
                entry_name: 0x30,
                entry_read_well: 0x75,
                read_entry: 0xb7d014,
                node: modulesystem::engine::banc::live_edits::NodeAt::Offset,
            }),
        },
    );
}
