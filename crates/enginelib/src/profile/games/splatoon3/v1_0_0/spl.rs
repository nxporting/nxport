// The game's own classes: gear, the scene manager, locators, the camera module. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::games::splatoon3;

pub(super) unsafe fn install(mem_space: &mut GuestMemorySpace) {
    splatoon3::game::locator_info::AT.give(splatoon3::game::locator_info::At { path: "RSDB/LocatorInfo.Product.100.rstbl.byml" });
    // Gear: spl::PlayerCustomPart behind the gear component (slot 24); a hat's bind matrix +0x380 (read by
    // PlayerCustomHead's placement main+0x26e613c) and model +0x3f0 (world matrix +0x238).
    splatoon3::spl::player_custom_part::AT.give(splatoon3::spl::player_custom_part::At {
        components: 0x208,
        component_count: 0x200,
        gear_component: 0xc0,
        part: 0x20,
        head_vtable: 0x5641998,
        bind: 0x380,
        model: 0x3f0,
        model_world: 0x238,
    });
    // The gear holder: component 39, vtable main+0x5585378 (seen live on the player and plaza NPC players; main+0x1453040
    // installs into it each update); slots +0xf8, 18 of 0x40 bytes: request
    // +0, gear id +8, variation +0xc; a request's actor link +0x28 (main+0x1452bcc reads it). Requests: count +0xd8, array +0xe0; kind +0x10, gear id
    // +0x14, variation +0x18, wanted +0x40, dead +0x41 (the player's gear change main+0x2495244 marks a live one for the
    // same gear wanted instead of asking; asking refuses while one is live, main+0x1450578). Ask main+0x14512a8 (the
    // player's gear change main+0x2495244 asks with mode 1, NPC set-ups such as main+0x2307fa0 with 2), let go
    // main+0x144fd18 (also drops pending requests of the kind). The players' info: static main+0x580e340 (set by
    // main+0x264bb38), count +0xa8, entries +0xb0, an entry's player link +0x8 (seen live). Asked for: head, clothes and
    // shoes, which the player's gear change asks for and nothing more; hair, bottom and eyebrows (it changes a bottom's
    // variation alone) and weapons (it rebuilds the weapon state) are shown only.
    splatoon3::spl::gear_holder::AT.give(splatoon3::spl::gear_holder::At {
        components: 0x208,
        component_count: 0x200,
        component: 39 * 8,
        vtable: 0x5585378,
        slots: 0xf8,
        slot_count: 18,
        slot_size: 0x40,
        slot_request: 0,
        slot_gear: 8,
        slot_variation: 0xc,
        request_actor: 0x28,
        request_count: 0xd8,
        requests: 0xe0,
        request_kind: 0x10,
        request_gear: 0x14,
        request_variation: 0x18,
        request_wanted: 0x40,
        request_dead: 0x41,
        ask: 0x14512a8,
        let_go: 0x144fd18,
        mode_player: 1,
        mode_other: 2,
        players: 0x580e340,
        player_count: 0xa8,
        player_entries: 0xb0,
        entry_actor: 0x8,
        kinds: &[(0, "Hair"), (1, "Main"), (2, "Sub"), (3, "Special"), (4, "Head"), (5, "Clothes"), (6, "Shoes"), (8, "Bottom"), (17, "Eyebrow")],
        asked: &[4, 5, 6],
    });
    // The scene's interrupts as the versus replay pause menu asks for DebugReset (main+0x30a1b70..0x30a1bac).
    splatoon3::game::sequence_interrupt::AT.give(splatoon3::game::sequence_interrupt::At { current_scene: 0x1323040, request: 0x1320f30, delegate_vtable: 0x57955d0 });
    // SplSceneMgr (static main+0x582d908, change request main+0x3028c04 as the sequences' SplSeqChangeScene and the
    // Plaza's walk-through call it), the engine scene manager's pending flag, and the versus settings the Plaza's
    // walk-through sets (main+0x2ff1c00: mode 2, Turf War, 3600 s) under its lock.
    splatoon3::spl::scene_mgr::AT.give(splatoon3::spl::scene_mgr::At {
        instance: 0x582d908,
        change: 0x3028c04,
        busy: 0x2a9,
        engine_instance: 0x59aab20,
        engine_flags: 0x2f0,
        settings: 0x58e42f8,
        settings_writer: 0xd0,
        versus: 0x6548,
        lock: 0xf8,
        lock_fn: 0x3e99fd0,
        unlock_fn: 0x3e99ff0,
        mode: 0x38,
        rule: 0x3c,
        time: 0xa0,
        walk_single: 2,
        turf_war: 0,
        walk_time: 3600,
        stages: &["Vss_Yunohana", "Vss_District00", "Vss_Yagara", "Vss_Temple00", "Vss_Scrap00", "Vss_Kaisou03", "Vss_Upland03", "Vss_Carousel"],
        stage_table: "RSDB/VersusSceneInfo.Product.100.rstbl.byml",
    });
    // The editor's camera takes the main camera as the game's states do (main+0x1010de0 has 31 callers).
    splatoon3::game::camera_module::install(
        mem_space,
        splatoon3::game::camera_module::At {
            module: 0x580c3b0,
            main_camera: 0xe8,
            set_controller: 0x1010de0,
            controller: 0x120,
            state: 0xd4,
            look_at: 0x190,
            projection: 0x220,
            method_update: 0x28,
            method_state: 0x30,
            matrix: 0x8,
            eye: 0x38,
            method_matrix: 0x20,
            projection_fovy: 0xa0,
            projection_aspect: 0xb0,
        },
    );
}
