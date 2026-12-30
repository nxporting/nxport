// Map files: the module that loads them, what they place, rails. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::games::splatoon3;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    // A live actor made from a map entity points at its record; a record holds the loaded map and the entity's node.
    modulesystem::engine::banc::placement_mgr::RECORD_AT.give(modulesystem::engine::banc::placement_mgr::RecordAt { document: 0, node: 8 });
    // The record keeps the entity's placement as TotK's PreActor does; the actor takes it again at main+0x3cc1f1c (its
    // vtable's 41st method, through overrides such as main+0xf720e4).
    modulesystem::engine::banc::pre_actor::PLACEMENT_AT.give(modulesystem::engine::banc::pre_actor::PlacementAt {
        position: 0x40,
        rotation: 0x4c,
        scale: 0x70,
        actor_pre_actor: 0x348,
        actor_method_replace: 41,
    });
    // Rail manager: static main+0x59a9100, the same layout as TotK 1.1.2's (slots of 0x60, rails of 0x48, points of 0x50
    // with Translate +0x10 and Control1 +0x1c, as the point parser main+0x3db8f44 stores them). Lookup by hash
    // main+0x3db8268; the slot lock's write lock / unlock main+0x3e9c160 / main+0x3e9c170, as the builder main+0x3db85c4
    // takes it.
    {
        use crate::profile::engines::modulesystem::engine::banc::placement_rail_mgr;
        placement_rail_mgr::AT.give(placement_rail_mgr::At {
            instance: 0x59a9100,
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
            find: 0x3db8268,
            lock_write: 0x3e9c160,
            unlock_write: 0x3e9c170,
        });
    }
    // PlacementMgr and its PreActors: add / spawn / free / show as TotK 1.1.2's; let go has
    // no function of its own here (free alone), take out and ask to spawn are inline in the game (composed the same way).
    // Checked live: groups step 0x50, PreActors 0x110, hash +0x98, actor +0x88 pointing back through actor +0x348.
    {
        use crate::profile::engines::modulesystem::engine::banc::{placement_mgr, pre_actor};
        placement_mgr::AT.give(placement_mgr::At {
            instance: 0x59a3ea0,
            add: 0x3ce87dc,
            let_go: None,
            free: 0x3ce76a0,
            spawn: 0x3ce4870,
            ask_spawn: placement_mgr::AskSpawn::Spawn,
            take_out: placement_mgr::TakeOut::Inline { flags: 0xa8, taken_out: 1 << 23, hidden: 0x80_0700, hide: 0x3ce4ec0 },
            show: 0x3ce4ba0,
            group_tables: [(0x78, 0x80), (0x88, 0x90)],
            group_stride: 0x50,
            group_capacity: 0,
            group_pre_actors: 8,
            no_group: 0xffff_ffff,
            // The loader asks at main+0x3cfb31c.
            by_distance: 0x59a3e90,
            by_distance_flags: 0xf4,
            by_distance_sort: [0x4000, 0x800],
        });
        pre_actor::AT.give(pre_actor::At {
            size: 0x110,
            actor_type: 0x80,
            actor: 0x88,
            hash: 0x98,
            type_name: 0x10,
            type_name_held: true,
            flags: 0xa8,
            flag_taken_out: 1 << 23,
            flags_hidden: 0x80_0700,
            flag_of_entry: 1 << 28,
            in_use: 0x110,
            group: Some(0x100),
            // SRTHash, the entry's Dynamic and Phive (document, node), its GroupGUID index, its Name.
            copied: [(0xa0, 4), (0xb0, 16), (0xc0, 16), (0x10c, 2), (0xf8, 8)],
            static_compound: 0x108,
            own_bodies: None,
            flag_only_drawn: None,
        });
        // The scene file loader's delegate that fills a PreActor in from its entry (vtable main+0x575cdf0, its method
        // main+0x3d01298; entry: Translate +0, Rotate +0xc, Scale +0x18, Hash +0x38).
        modulesystem::engine::banc::live_edits::install(
            base,
            mem_space,
            0x575cdf0,
            modulesystem::engine::banc::live_edits::At {
                delegate_entry: 0x18,
                delegate_placed: 0x20,
                entry_position: 0x0,
                entry_rotation: 0xc,
                entry_scale: 0x18,
                entry_hash: 0x38,
                fill_in: 0x3d01298,
                // Its map loader's (main+0x3cfd608), which makes the record and the delegate as TotK 1.1.2's does.
                new: Some(modulesystem::engine::banc::live_edits::NewAt {
                    vtable: 0x575cdf0,
                    delegate_size: 0x30,
                    delegate_next: 0x8,
                    entry_size: 0x80,
                    entry_name: 0x30,
                    entry_read_well: 0x75,
                    read_entry: 0x3d03768,
                    node: modulesystem::engine::banc::live_edits::NodeAt::Address,
                }),
            },
        );
    }
    // The editor's stand-in shapes for model-less actors: the game's locator table (no primitive models named here).
    modulesystem::engine::banc::banc_primitive::STAND_IN.give(splatoon3::game::locator_info::stand_in);
    // BancModule as TotK's, its records grown: the instance's static is what main+0xfcdc64 reaches through GOT
    // main+0x5790f88; each record's file is loaded at main+0x3cfcfc0 ("Banc/%s.byml" of the record's path).
    modulesystem::engine::banc::banc_module::AT.give(modulesystem::engine::banc::banc_module::At {
        instance: 0x59a4098,
        room: 0x148,
        records: 0x150,
        record_stride: 0x2f0,
        record_path: 0x38,
        record_transform: 0x260,
        ring: 0x2a8,
        ring_room: 0x2b0,
        ring_start: 0x2b4,
        ring_count: 0x2b8,
        ring_stride: 0x10,
        // As the loader's job claims one and says how far it is (main+0x3cfb1ec; 3: to be placed, 4: being placed).
        group: Some(modulesystem::engine::banc::banc_module::GroupAt { group: 0x290, no_group: 0x8000_0000, state: 0x2e8, state_bits: 7 }),
    });
    // Map files are in their scene's pack ("Pack/Scene/%s.pack", main+0x49079d5).
    modulesystem::engine::banc::bcett::STORAGE.give(modulesystem::engine::banc::bcett::Storage::ScenePack("Pack/Scene/", ".pack"));
}
