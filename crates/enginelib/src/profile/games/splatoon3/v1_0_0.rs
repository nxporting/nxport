// Splatoon 3 1.0.0 (main build id 19FE149D2955756C21EEF824F9C7D966): where it keeps what the engine's code uses.

/// Installs this version's hooks, before the game's code runs.
pub unsafe fn install_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    // The 3D buffer's size: gsys::SystemTask's static (main+0x5999df8, the one createResource's caller at main+0x3d9f458
    // reads) with the base size at +0x388, and the GPUStressAnalyzer in the object main+0x59994d8 holds (analyzer = object
    // +0x50; flags +0x1c, current context +0x18, count +8, entries +0x10 of 0x588 bytes, frame scale +0x28 in each), as
    // gsys::RenderBufferContext::update (main+0x3796c28) multiplies the buffer by it.
    super::RENDER_SIZE_AT.give(super::RenderSizeAt {
        task: 0x5999df8,
        base_size: 0x388,
        stress: 0x59994d8,
        analyzer: 0x50,
        analyzer_flags: 0x1c,
        analyzer_current: 0x18,
        analyzer_count: 0x8,
        analyzer_entries: 0x10,
        entry_size: 0x588,
        entry_scale: 0x28,
    });
    // The half-rate request (gsys::SystemTask +0x458 bit 0) is copied into the framework's +0x222 bit 0 by the task's pre-calc
    // (main+0x37a288c); the call before the copy is the framework's type check.
    super::enhancements::frame_rate::AT.give(super::enhancements::frame_rate::At {
        before_copy: 0x37a2a8c,
        before_copy_code: [0xf940_0108, 0xf946_3c21, 0xd63f_0100],
        task: 0x5999df8,
        request: 0x458,
    });
    super::enhancements::frame_rate::install(base, mem_space);
    // agl::utl parameter layout (as TotK 1.1.2's and open-ead agl's, no SEAD_DEBUG members) and agl::env's tables:
    // EnvObjMgr's IParameterList at +0x90 (ModelScene's ctor sets a vtable there), EnvObj::registClass's type table
    // main+0x5997c48 (stride 0x28, icon index +0x18), the icon names main+0x57226d0.
    #[cfg(nx_runtime)]
    crate::profile::libs::agl::utl::parameter::AT.give(crate::profile::libs::agl::utl::parameter::At {
        slot_get_type: 0x38,
        slot_ptr: 0x58,
        slot_size: 0x60,
        next: 0x10,
        name_hash: 0x08,
        obj_param_head: 0x08,
        obj_param_count: 0x18,
        obj_next: 0x20,
        obj_name: 0x28,
            obj_name_hash: 0x1c,
            list_name_hash: 0x28,
        list_obj_head: 0x08,
        list_list_head: 0x18,
        list_next: 0x30,
        list_name: 0x40,
        env_mgr_list: 0x90,
        env_type_list_index: 0x48,
        env_type_info_stride: 0x28,
        env_type_info_icon: 0x18,
        env_type_info: 0x5997c48,
        env_icon_names: 0x57226d0,
    });
    // agl::env::EnvObjMgr::applyResource_ and the call that applies a newly switched env set.
    #[cfg(nx_runtime)]
    crate::profile::libs::agl::utl::parameter::install_env_apply(base, mem_space, crate::profile::libs::agl::utl::parameter::EnvApply { function: 0x35d20bc, site: 0x371ef20 });
    // gsys (scene slots, a scene's environment and its env sets, render contexts), found in the code: as TotK 1.1.2's
    // with Splatoon 3's member offsets. info_layer /
    // info_camera follow the uniform +0x10 against Splatoon 2's agl::lyr::RenderInfo (not seen read here).
    #[cfg(nx_runtime)]
    crate::profile::libs::gsys::model_scene::install(
        base,
        mem_space,
        crate::profile::libs::gsys::model_scene::At {
            scene_env: 0x220,
            env_unit_count: 0x840,
            env_units: 0x848,
            unit_set_count: 0x4c8,
            unit_sets: 0x4d0,
            set_size: 0x230,
            set_name: 0x10,
            unit_active_set: 0x520,
            info_layer: 0x28,
            info_camera: 0x38,
            info_projection: 0x40,
            info_viewport: 0x48,
            info_draw_context: 0x58,
            layer_name: 0xe8,
            scene_render_context_count: 0x188,
            scene_render_contexts: 0x190,
            render_context_size: 0x18b8,
            context_enabled: 0x620,
            context_frame_buffer: 0x520,
            render_buffer_bind: 0x48,
            // agl::RenderBuffer: its virtual size (f32 x2) at +0x8, then its physical area (left, top, right, bottom) at +0x10.
            render_buffer_area: Some(0x10),
            ret: 0xd65f_03c0,
            b: 0x1400_0000,
            draw_debug: None,
            // gsys::Layer3D's constructor stores its step method (main+0x366b154: the dispatcher of the render steps,
            // step 8 = DebugInfo, which calls no drawDebug here) into the delegate at layer+0xd40 (+0xd50 the method);
            // the layer's scene +0xd00, its view a signed byte at +0xd60.
            step_delegate: Some(crate::profile::libs::gsys::model_scene::StepDelegate {
                site: 0x366b0fc,
                method: 0x366b154,
                store: 0xd50,
                debug_step: 8,
                layer_scene: 0xd00,
                layer_view: 0xd60,
            }),
            viewport_apply: 0x358b9d0,
            barrier_targets: 0x35a80c4,
            scene_slots: 0x59a7838,
            slot_count: 0x40,
            slot_array: 0x48,
            slot_stride: 0x68,
            scene_env_obj_mgr: 0x4bb0,
            apply_env_set: 0x371d7d8,
        },
    );
    // The registry of parameter files (the static at main+0x599aec0, through the pointer at main+0x5790570 that main+0x2937fa8
    // reads it by), its lookup by reference (cuts the name and type with main+0x38a406c, finds or loads with main+0x38a2248),
    // its release; a file's name text is at +0x40 and its content at +0x158 (main+0x38b27d8 formats the path from them, the
    // type from the content's virtual function at +0x60), the parent file's object at +0x10 of the content (main+0x131f254
    // follows it as TotK 1.1.2's main+0xcfab74 does).
    crate::profile::engines::modulesystem::ares::param_registry::AT.give(crate::profile::engines::modulesystem::ares::param_registry::At {
        registry: 0x599aec0,
        by_reference: 0x38a2518,
        release: 0x38a15e8,
        path_of: crate::profile::engines::modulesystem::ares::param_registry::PathOf::Parts { name: 0x40, type_slot: 0x60 },
        content: 0x158,
        parent: 0x10,
        fields: None,
    });
    crate::profile::engines::modulesystem::engine::module::module_system::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::engine::module::module_system::At { step: 0x3dac8b4, last_step_call: 0x3dac544 },
    );
    crate::profile::engines::modulesystem::engine::actor::actor_mgr::AT.give(crate::profile::engines::modulesystem::engine::actor::actor_mgr::At {
        instance: 0x57905b8,
        lists: &[],
        list_node: 0,
        register_call: 0x3c7e660,
        register: 0x3c88ad0,
        unregister_call: 0x3c7f7b8,
        unregister: 0x3c88c08,
        registry_lock: 0x3e99fd0,
        registry_unlock: 0x3e99ff0,
        registry_mutex: 0x20,
        registry_count: 0x4c0,
        registry_root: 0x40,
        node_left: 0x8,
        node_right: 0x10,
        actor_type_node: 0x138,
        actor_chain: 0x138,
        chain_next: 0x40,
    });
    crate::profile::engines::modulesystem::engine::actor::actor_mgr::install(base, mem_space);
    // A live actor made from a map entity points at its record; a record holds the loaded map and the entity's node.
    crate::profile::engines::modulesystem::engine::banc::placement_mgr::RECORD_AT.give(crate::profile::engines::modulesystem::engine::banc::placement_mgr::RecordAt { document: 0, node: 8 });
    // The record keeps the entity's placement as TotK's PreActor does; the actor takes it again at main+0x3cc1f1c (its
    // vtable's 41st method, through overrides such as main+0xf720e4).
    crate::profile::engines::modulesystem::engine::banc::pre_actor::PLACEMENT_AT.give(crate::profile::engines::modulesystem::engine::banc::pre_actor::PlacementAt {
        position: 0x40,
        rotation: 0x4c,
        scale: 0x70,
        actor_pre_actor: 0x348,
        actor_method_replace: 41,
    });
    // The world is drawn in one forward pass into the model scene's render buffer, bound with its viewport by one
    // helper (render step, draw context).
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::editor::main_view::install_render_step(base, mem_space, crate::profile::engines::modulesystem::editor::main_view::StepAt {
        bind: 0x36b53cc,
        calls: &[0x36cd0cc, 0x36cdbd0, 0x36cdbdc, 0x36cdf3c, 0x36ce114, 0x36ce1a8, 0x36ce49c, 0x36ce4a8],
        step_buffer: 0x520,
        step_viewport: 0x528,
        buffer_virtual: 0x8,
        buffer_physical: 0x10,
        buffer_depth: 0x60,
        target_place: 0x8,
        place_offset: 0x0,
        place_pool: 0x8,
        viewport_rect: 0x8,
        viewport_posture: 0x18,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::model::drawn_object::install(base, mem_space, crate::profile::engines::modulesystem::engine::model::drawn_object::At {
        drawn_unit: 0x8,
        context_buffer: 0x20,
        buffer_nvn: 0xb8,
        // The model component is [actor+0x208]+8 and its model its method +0xc8 (e.g. main+0x14b56f0); main+0x14b5704 walks
        // the model's units: min(+0x28, u16 +0x288) entries of 0x40 bytes from [+0x30].
        actor_model: crate::profile::engines::modulesystem::engine::model::drawn_object::ActorModel {
            components: 0x208,
            component: 0x8,
            method: 0xc8,
            units: crate::profile::engines::modulesystem::engine::model::drawn_object::Units { count: 0x28, cap: 0x288, list: 0x30, stride: 0x40 },
        },
        model: (0x5727f68, 0x36bf13c),
        copies: None,
        model_class: 0x5727180,
    });
    // The actor's type name (a C string) and its position (read as floats ~800 times in main).
    crate::profile::engines::modulesystem::engine::actor::actor::IDENTITY_AT.give(crate::profile::engines::modulesystem::engine::actor::actor::IdentityAt {
        name: 0x1f8,
        position: 0x28c,
        // TotK 1.1.2's layout 0x28 lower (position +0x2b4 there); the code reads floats through +0x2ac.
        rotation: 0x298,
    });
    crate::profile::engines::modulesystem::editor::picking::install();
    crate::profile::games::splatoon3::game::locator_info::AT.give(crate::profile::games::splatoon3::game::locator_info::At { path: "RSDB/LocatorInfo.Product.100.rstbl.byml" });
    // Rail manager: static main+0x59a9100, the same layout as TotK 1.1.2's (slots of 0x60, rails of 0x48, points of 0x50
    // with Translate +0x10 and Control1 +0x1c, as the point parser main+0x3db8f44 stores them). Lookup by hash
    // main+0x3db8268; the slot lock's write lock / unlock main+0x3e9c160 / main+0x3e9c170, as the builder main+0x3db85c4
    // takes it.
    {
        use crate::profile::engines::modulesystem::engine::banc::rail_mgr;
        rail_mgr::AT.give(rail_mgr::At {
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
    // ModelBind: component 3 (read by the actor transform update main+0xf76f78 through main+0x3d4ff54, calc
    // main+0x3d50af0), vtable main+0x57605c0; bound-to link +0x70 (its handle id +0x80), offset +0x40 (seen live on plaza
    // NPCs' phones), bone name +0x90, BindType +0x1a8, flags +0x1ac. Bind main+0x3d50280 (unbinds first) and unbind
    // main+0x3d4f760; its owners here, such as PlazaNpcPlayerHas main+0x2331484, bind once. Actor links as the link
    // getter main+0xf555c4 reads them: handle slot +0x8, id +0x10; a slot's actor +0x80, id +0x88; the actor's state +0x24,
    // states 7..11 going.
    {
        use crate::profile::engines::modulesystem::engine::component::model_bind;
        model_bind::AT.give(model_bind::At {
            components: 0x208,
            component_count: Some(0x200),
            slot: 3,
            vtable: 0x57605c0,
            bound: 0x70,
            bound_to: 0x80,
            offset: 0x40,
            bone: 0x90,
            bind_type: 0x1a8,
            flags: 0x1ac,
            bind: Ok((0x3d50280, 0x3d4f760)),
        });
        crate::profile::engines::modulesystem::engine::actor::actor_link::AT.give(crate::profile::engines::modulesystem::engine::actor::actor_link::At {
            slot: 0x8,
            id: 0x10,
            slot_actor: 0x80,
            slot_id: 0x88,
            actor_state: 0x24,
            going: 7..=11,
        });
    }
    // Gear: spl::PlayerCustomPart behind the gear component (slot 24); a hat's bind matrix +0x380 (read by
    // PlayerCustomHead's placement main+0x26e613c) and model +0x3f0 (world matrix +0x238).
    crate::profile::games::splatoon3::spl::player_custom_part::AT.give(crate::profile::games::splatoon3::spl::player_custom_part::At {
        components: 0x208,
        component_count: 0x200,
        gear_component: 0xc0,
        part: 0x20,
        head_vtable: 0x5641998,
        bind: 0x380,
        model: 0x3f0,
        model_world: 0x238,
    });
    crate::profile::engines::modulesystem::engine::component::model_bind::ATTACHED.give(crate::profile::games::splatoon3::spl::player_custom_part::attached);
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
    crate::profile::games::splatoon3::spl::gear_holder::AT.give(crate::profile::games::splatoon3::spl::gear_holder::At {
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
    crate::profile::engines::modulesystem::engine::component::component_view::GAME_VIEWERS.give(&crate::profile::games::splatoon3::spl::gear_holder::VIEWERS);
    // The scene's interrupts as the versus replay pause menu asks for DebugReset (main+0x30a1b70..0x30a1bac).
    crate::profile::games::splatoon3::game::sequence_interrupt::AT.give(crate::profile::games::splatoon3::game::sequence_interrupt::At { current_scene: 0x1323040, request: 0x1320f30, delegate_vtable: 0x57955d0 });
    crate::profile::engines::modulesystem::editor::reset::RESET.give(crate::profile::games::splatoon3::game::sequence_interrupt::debug_reset);
    // The screen manager as TotK 1.1.2's (screen +0x170: drawn), and the HUD's screens (in-match and in-field layouts:
    // versus, Salmon Run, hero mode, the hub's; not menus, talk windows, fades or results).
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::ui::hud_switch::install(crate::profile::engines::modulesystem::engine::ui::hud_switch::At {
        count: 0x8,
        array: 0x10,
        finder: 0x28,
        method_find: 0x48,
        visible: 0x170,
        screens: 0x5791080,
        hash: 0xf7694c,
        names: HUD_SCREENS,
    });
    // engine::system::PauseMgr (types of 0x20 bytes: stops a u64 at +0x10, askers +0x18; things are records sorted by
    // hash, a thing's bit its index), and the editor's freeze through the game's own DebugPause (PauseConfig).
    crate::profile::engines::modulesystem::engine::system::pause_mgr::AT.give(crate::profile::engines::modulesystem::engine::system::pause_mgr::At {
        instance: 0x59aadd8,
        hash: 0xf7694c,
        release: 0x3e0a60c,
        type_count: 0x0,
        types: 0x8,
        things: 0x18,
        things_kind: crate::profile::engines::modulesystem::engine::system::pause_mgr::Things::Records { stride: 0x10 },
        things_size: 0x10,
        told: 0x38,
        type_stops: 0x10,
        stop_words: 1,
        type_asked: 0x18,
    });
    // gsys::Model: world matrix +0x238, dirty +0x280, requests +0x281 (bit 2: update), update kind +0x283 (2: world
    // matrices), as the inlined requestUpdate writes them (main+0x10fb200; taken up by Model::updateRequestDraw_
    // main+0x366e914 even while DebugPause holds the scenes, which stops Custom_GSys).
    crate::profile::libs::gsys::model_scene::MODEL_AT.give(crate::profile::libs::gsys::model_scene::ModelAt { matrix: 0x238, dirty: 0x280, requests: 0x281, update_request: 4, update: 0x283, update_world: 2 });
    // Actors: state +0x24 (3 made, 4 awake; the delete main+0xf721b8 takes 4 and 5), PreActor +0x348, pause groups
    // +0x3cc / +0x3d0 (seen live: +0x3cc held the hash of Custom_ActorCalc), delete (actor, 0) as for gear items.
    crate::profile::engines::modulesystem::engine::actor::actor::AT.give(crate::profile::engines::modulesystem::engine::actor::actor::At {
        state: 0x24,
        state_made: 3,
        state_awake: 4,
        pre_actor: 0x348,
        pause_groups: [0x3cc, 0x3d0],
        request_delete: 0xf721b8,
        // The class of the actors' method table main+0x5540368, which the three derived from it check for too.
        class: Some(0x57905c8),
    });
    crate::profile::engines::modulesystem::engine::system::map_edit_pause::EDITOR_PAUSE.give(crate::profile::engines::modulesystem::engine::system::map_edit_pause::EditorPause::Game(c"DebugPause"));
    // PlacementMgr and its PreActors: add / spawn / free / show as TotK 1.1.2's; let go has
    // no function of its own here (free alone), take out and ask to spawn are inline in the game (composed the same way).
    // Checked live: groups step 0x50, PreActors 0x110, hash +0x98, actor +0x88 pointing back through actor +0x348.
    #[cfg(nx_runtime)]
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
            group_count: 0x78,
            groups: 0x80,
            group_stride: 0x50,
            group_capacity: 0,
            group_pre_actors: 8,
            no_group: 0xffff_ffff,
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
            // SRTHash, the entry's Dynamic and Phive (document, node), its GroupGUID index, its Name.
            copied: [(0xa0, 4), (0xb0, 16), (0xc0, 16), (0x10c, 2), (0xf8, 8)],
            static_compound: 0x108,
            own_bodies: None,
            flag_only_drawn: None,
        });
        // The scene file loader's delegate that fills a PreActor in from its entry (vtable main+0x575cdf0, its method
        // main+0x3d01298; entry: Translate +0, Rotate +0xc, Scale +0x18, Hash +0x38).
        crate::profile::engines::modulesystem::engine::banc::live_edits::install(
            base,
            mem_space,
            0x575cdf0,
            crate::profile::engines::modulesystem::engine::banc::live_edits::At {
                delegate_entry: 0x18,
                delegate_placed: 0x20,
                entry_position: 0x0,
                entry_rotation: 0xc,
                entry_scale: 0x18,
                entry_hash: 0x38,
                fill_in: 0x3d01298,
                // Its loader's entry record has not been read.
                new: None,
            },
        );
    }
    crate::profile::engines::modulesystem::engine::rsdb::actor_table::AT
        .give(crate::profile::engines::modulesystem::engine::rsdb::actor_table::At { path: "RSDB/ActorInfo.Product.100.rstbl.byml" });
    // SplSceneMgr (static main+0x582d908, change request main+0x3028c04 as the sequences' SplSeqChangeScene and the
    // Plaza's walk-through call it), the engine scene manager's pending flag, and the versus settings the Plaza's
    // walk-through sets (main+0x2ff1c00: mode 2, Turf War, 3600 s) under its lock.
    crate::profile::games::splatoon3::spl::scene_mgr::AT.give(crate::profile::games::splatoon3::spl::scene_mgr::At {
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
    // A scene's files for a stage saved under a new name: its parameter file in the scene pack (whose StartupMap names the
    // map file), and the RSDB tables that have a row per scene (a versus stage's id and place in the list are numbered).
    crate::profile::engines::modulesystem::editor::new_stage::AT.give(crate::profile::engines::modulesystem::editor::new_stage::At {
        scene_param: ("Scene/", ".engine__scene__SceneParam.bgyml"),
        startup_map: &["Components", "StartupMap"],
        tables: &[
            crate::profile::engines::modulesystem::editor::new_stage::Table { path: "RSDB/SceneInfo.Product.100.rstbl.byml", numbered: &[] },
            crate::profile::engines::modulesystem::editor::new_stage::Table {
                path: "RSDB/VersusSceneInfo.Product.100.rstbl.byml",
                numbered: &["Id", "DisplayOrder"],
            },
        ],
        tags: Some("RSDB/Tag.Product.100.rstbl.byml"),
    });
    // The editor's stand-in shapes for model-less actors: the game's locator table (no primitive models named here).
    crate::profile::engines::modulesystem::engine::banc::banc_primitive::STAND_IN.give(crate::profile::games::splatoon3::game::locator_info::stand_in);
    // agl's DevTools and sead::GraphicsContext as TotK 1.1.2's (the same constructor and apply; beginDrawImm takes agl's
    // draw_imm program at index 58 of its shader table, TotK's 60); the editor's debug drawing into the world layer "Main".
    #[cfg(nx_runtime)]
    {
        crate::profile::libs::agl::utl::dev_tools::AT.give(crate::profile::libs::agl::utl::dev_tools::At {
            context_size: 0x80,
            depth_test: 0x0,
            depth_write: 0x1,
            cull_face: 0x65,
            graphics_context_new: 0x3588f30,
            graphics_context_apply: 0x3588fcc,
            begin_draw_imm: 0x35edf6c,
            draw_line_imm: 0x35edd34,
            draw_axis_imm: 0x35eed94,
        });
        crate::profile::libs::gsys::model_scene::LAYER_AT.give(crate::profile::libs::gsys::model_scene::LayerAt {
            world_layer: "Main",
            camera_matrix: 0x8,
            camera_position: 0x38,
            projection_matrix: 0xc,
        });
        crate::profile::engines::modulesystem::editor::debug_draw::install();
        // DevTools::drawPointLight (main+0x35ef8b4): agl's program "dev_util" and how it is drawn (PrimitiveShape's
        // vertex attribute 6, a position and a normal; the line width as drawLineImm sets it).
        crate::profile::libs::agl::utl::dev_tools::DEV_UTIL.give(crate::profile::libs::agl::utl::dev_tools::DevUtil {
            programs: 0x5791fb8,
            program_array: 0x10,
            program_count: 0x8,
            program: 0x0,
            activate: 0x35ae238,
            primitive_shape: 0x5791e70,
            attrib_state: 0xc64,
            stream_state: 0xca8,
            set_uniforms: 0x35ee3dc,
            light_direction: 0x5791978,
            bind_vertex_attrib_state: 0x57793a0,
            bind_vertex_stream_state: 0x57793a8,
            bind_vertex_buffer: 0x57793c0,
            buffer_get_address: 0x57792e8,
            set_line_width: 0x577a098,
            command_buffer: 0xb8,
        });
        // As Phive's draw shapes (main+0x3a672c0) make theirs: tryAllocBuffer_ (main+0x358fabc) with alignment 8 and
        // no memory attribute. agl sizes the pools (main+0x35909bc): whole pages, at least its manager's default size
        // (the manager made at main+0x3590800); a pool its block fills has an object of 0x250 bytes and a slot of 0x20,
        // and the heap's first block a record of 0x78.
        crate::profile::libs::agl::gpu_mem_block::AT.give(crate::profile::libs::agl::gpu_mem_block::At {
            size: 0x38,
            ctor: crate::profile::libs::agl::gpu_mem_block::Ctor::Inline { vtable: 0x5721728 },
            alloc: crate::profile::libs::agl::gpu_mem_block::Alloc::Sized(0x358fabc),
            dtor: 0x358f614,
            alignment: 8,
            addr: crate::profile::libs::agl::gpu_mem_block::Addr::Inline { memory: 0x8, pool_heap: 0x20, heap_base: 0x10, pool_id: 0x10c },
            pool: 0x18,
            pool_memory: 0x100,
            page: 0x1000,
            pool_object: 0x270,
            heap_pools: 0x78,
            pool_size: Some(crate::profile::libs::agl::gpu_mem_block::PoolSize { manager: 0x59979a8, default_size: 0x58 }),
        });
        crate::profile::libs::sead::exp_heap::AT.give(crate::profile::libs::sead::exp_heap::At {
            // ExpHeap::create (main+0x35118f4, as the root heap is made); its tryAlloc (main+0x3511e7c) rounds to 8.
            create_at: 0x35118f4,
            head: 0x120,
            block_header: 0x20,
            size_granularity: 8,
        });
        crate::profile::libs::agl::vertex_buffer::AT.give(crate::profile::libs::agl::vertex_buffer::At {
            size: 0x120,
            ctor: 0x35b8a38,
            set_up_buffer: 0x35b8c9c,
            dtor: 0x35b8ad8,
            nvn_buffer: 0x8,
            buffer_size: 0x118,
        });
        // Its constructor and draw are inlined (PrimitiveShape main+0x3602c8c, drawPointLight).
        crate::profile::libs::agl::index_stream::AT.give(crate::profile::libs::agl::index_stream::At {
            size: 0x60,
            ctor: crate::profile::libs::agl::index_stream::Ctor::Inline { vtable: 0x5721f50, format: 1, primitive: 4 },
            set_up_stream: 0x35a7eb8,
            draw: crate::profile::libs::agl::index_stream::Draw::Elements {
                draw_elements: 0x5779ff8,
                buffer_get_address: 0x57792e8,
                count: 0x28,
                buffer: 0x30,
                command_buffer: 0xb8,
            },
            dtor: 0x35a7d78,
            format: 0x8,
            primitive: 0xc,
        });
        // Phive's draw-shape thread (main+0x3b0dddc) builds at level of detail 1.
        crate::profile::engines::modulesystem::engine::physics::physics_draw::install(
            crate::profile::engines::modulesystem::engine::physics::physics_draw::At {
                level_of_detail: 1,
                // By PhiveConfig's LayerEntityCollection. Its sensors have no layers of their own.
                roles: &[(
                    crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind::Character,
                    crate::profile::libs::phive::config::Layers::Entity,
                    &["SplPlayer", "MissionEnemy", "SplCoopEnemy"],
                )],
            },
        );
    }
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::system::AT.give(crate::profile::libs::phive::system::At {
        instance: 0x57906f0,
        config: 0x18,
        dynamics_framework: 0xe8,
        worlds: 0xb8,
        hknp_world: 0xc0,
        filter: None,
    });
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::config::AT.give(crate::profile::libs::phive::config::At {
        entity_names: 0x318,
        entity_colors: 0x458,
        sensor_names: 0x338,
        sensor_colors: 0x468,
        sub_entity: None,
        nav_mesh_materials: None,
        nav_mesh_characters: None,
    });
    // hknpBody and hkGeometry members from the game's own reflection data.
    #[cfg(nx_runtime)]
    crate::profile::libs::hknp::world::AT.give(crate::profile::libs::hknp::world::At {
        bodies: 0x38,
        body_count: 0x40,
        body_size: 0xc0,
        transform: 0x0,
        index: 0x50,
        flags: 0x54,
        flags_added: 0x3,
        shape: 0x78,
        user_data: 0x98,
        state: None,
        set_body_shape: None,
        ray: None,
    });
    // As Phive's collision filters read them: bodies main+0x3b19798, sensors main+0x3b19970.
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::rigid_body::AT.give(crate::profile::libs::phive::rigid_body::At {
        filter_info_holder: [0x180, 0x188],
        filter_info: 0x8,
        actor: None,
    });
    // As Phive's draw-shape builder calls it (main+0x3c2665c).
    #[cfg(nx_runtime)]
    crate::profile::libs::hknp::shape::AT.give(crate::profile::libs::hknp::shape::At {
        shape_type: 0x18,
        shape_functions: 0x577dd88,
        shape_functions_size: 0x200,
        build_surface_geometry: 0x118,
        memory: 0x577aaf8,
        geometry_size: 0x38,
        geometry_ctor: 0x900818,
        geometry_vertices: 0x18,
        geometry_triangles: 0x28,
        remove_reference: 0x8b2ac4,
        add_reference: None,
    });
    #[cfg(nx_runtime)]
    if crate::settings::get().debug.agl_debug_heap {
        crate::profile::libs::agl::lyr::renderer::install(
            base,
            mem_space,
            crate::profile::libs::agl::lyr::renderer::At {
                // Retail lacks agl's debug resources (its shader holder would load them with a debug heap): only the
                // layers' initialization sees one, which gives them their debug cameras.
                debug_heap: crate::profile::libs::agl::lyr::renderer::DebugHeap::LayerScoped {
                    call: 0x361f2cc,
                    call_code: 0x97ff_d7ec, // bl main+0x361527c
                    initialize: 0x361527c,
                    globals: 0x57907f8,
                    global_debug_heap: 0x58,
                },
                layer_count: 0x20,
                layers: 0x28,
                flags: 0x224,
                state: 0x4e8,
                control_type: 0x4ec,
                controller: 0x4f0,
                flag_control_types: 1 << 8,
                layer_flags: 0x88,
                layer_debug: 0x1f8,
                flag_print_camera: 1 << 13, // main+0x36175e4 tests it before printing "Camera - Pos ..."
                flag_debug_camera: 1 << 16,
                flag_movable: 1 << 17,
                layer_projection: 0x80,
                debug_camera: 0x98,
                debug_fovy: 0x150,
                debug_aspect: 0x15c,
                projection_aspect: 0xb0,
                heap_create: 0x3511634,
                renderer: 0x5999378,
                change_state: 0x361f014,
                asked_fovy: |fovy, _| fovy,
            },
        );
    }
    // agl's layers move their debug cameras with the controller themselves (main+0x361663c), and the pointer control is
    // inlined too (main+0x35f2104): both end in the camera move main+0x35f14a0.
    crate::profile::libs::agl::utl::dev_tools::CONTROLLER.give(crate::profile::libs::agl::utl::dev_tools::Controller {
        buttons_held: 0x114,
        left_stick: 0x120,
        right_stick: 0x128,
        button_rise: 1 << 0,
        button_sink: 1 << 1,
        button_nearer: 1 << 3,
        button_farther: 1 << 4,
        control: None,
        drag: None,
        move_camera: Some(0x35f14a0),
        speed: None,
    });
    // BancModule as TotK's, its records grown: the instance's static is what main+0xfcdc64 reaches through GOT
    // main+0x5790f88; each record's file is loaded at main+0x3cfcfc0 ("Banc/%s.byml" of the record's path).
    crate::profile::engines::modulesystem::engine::banc::banc_module::AT.give(crate::profile::engines::modulesystem::engine::banc::banc_module::At {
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
    });
    // Its views are sead projections, made into matrices in sead::Projection::updateMatrixImpl (main+0x35899b4); the
    // PerspectiveProjection (vtable main+0x57213b8) and FrustumProjection (main+0x57214b8) matrix functions are their
    // vtables' +0x58 entries.
    #[cfg(nx_runtime)]
    crate::profile::libs::sead::projection_aspect::install(base, mem_space, &ASPECT);
    // nn::ui2d as TotK's (pane name +0xb0) with a pane's size after its scale; the layout calculations: the library's
    // nn::ui2d::Layout::Calculate (main+0x38dc6f8) and the game's layout class's (main+0x858dc0), after their prologue.
    crate::profile::libs::nn_ui2d::layout::AT.give(crate::profile::libs::nn_ui2d::layout::At {
        layout_root: 0x18,
        layout_name: 0x30,
        layout_size: 0x28,
        pane_translate: 0x30,
        pane_scale: 0x48,
        pane_flags: 0x58,
        pane_name: 0xb0,
        pane_children: 0x20,
        pane_size: Some(0x50),
        anim_list: None,
    });
    #[cfg(nx_runtime)]
    crate::profile::libs::nn_ui2d::screen_shape::EDGES.give(super::enhancements::hud::EDGES);
    crate::profile::libs::nn_ui2d::screen_shape::install(base, mem_space, &crate::profile::libs::nn_ui2d::screen_shape::Sites { library: 0x38dc70c, game: 0x858dd4 });
    // Map files are in their scene's pack ("Pack/Scene/%s.pack", main+0x49079d5).
    crate::profile::engines::modulesystem::engine::banc::bcett::STORAGE.give(crate::profile::engines::modulesystem::engine::banc::bcett::Storage::ScenePack("Pack/Scene/", ".pack"));
    // The resource system loads as TotK's, with TotK's load argument (as at main+0x1013f6c); a pack is used as an archive
    // after an inline check of its type (main+0x30260a4).
    #[cfg(nx_runtime)]
    {
        use crate::profile::engines::modulesystem::ares;
        ares::AT.give(ares::At {
            load: 0x37b2b28,
            release: 0x37b2804,
            archive: ares::Archive::Checked(0x372234c),
            handle_vtable: Some(0x57909e0),
            arg_vtable: 0x5791940,
            heap: 0x57901f8,
            resource_data: 0x8,
            resource_size: 0x10,
            arg_size: 0x68,
            arg_fill: &[(0x8, &[1, 1, 1]), (0x18, &[0, 1, 1, 1, 0, 1, 1, 1, 1])],
            arg_name: 0x10,
            arg_alignment: 0x24,
            arg_heap: 0x60,
            context_vtable: None,
            type_registry: None,
            arg_context: 0x58,
            sizes: None,
        });
        crate::profile::libs::sead::archive_res::AT.give(crate::profile::libs::sead::archive_res::At { get_file: 0x30, try_get_file_path: 0x40, file_count: 0x38 });
    }
    // The editor's camera takes the main camera as the game's states do (main+0x1010de0 has 31 callers).
    crate::profile::games::splatoon3::game::camera_module::install(
        mem_space,
        crate::profile::games::splatoon3::game::camera_module::At {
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
    crate::profile::engines::modulesystem::editor::install(crate::profile::engines::modulesystem::editor::Addrs { known_as: |_| None });
    crate::profile::engines::modulesystem::editor::ui::register();
    // The online schedules' two network clients (Splatoon 3 1.0.0): the fest client, vtable main+0x565bd30 (+0x88
    // ready, +0x98 fest schedule request, +0xa8 key request), and the schedule client, vtable main+0x565ca38 (+0x38
    // ready, +0x40 request); SplBoot's WaitSchedule enter main+0x2c79714 checks the connection at main+0x2c79724 and
    // starts the schedule job at main+0x2c79774; the match-type values (GOT main+0x5794ba0); PosixTime to calendar
    // time main+0x358e2ac.
    super::enhancements::schedule::AT.give(super::enhancements::schedule::At {
        fest_ready: (0x565bdb8, 0x296fee0),
        fest_request: (0x565bdc8, 0x296ef48),
        fest_key_request: (0x565bdd8, 0x296f35c),
        schedule_ready: (0x565ca70, 0x2987d54),
        schedule_request: (0x565ca78, 0x2986850),
        wait_schedule: 0x2c79724,
        wait_schedule_code: [0xf940_1808, 0xaa00_03f3, 0xb940_8108, 0x7100_051f, 0x5400_0421, 0xf001_58d4, 0xf940_7e94],
        wait_schedule_start: 0x2c79774,
        match_types: 0x5794ba0,
        to_calendar: 0x358e2ac,
        // The fest client: FixedSafeStrings at +0x70 (fest id), +0x98 (resource id), +0xd0 (revision); times +0x128..+0x148
        // (8 apart); +0x150 tricolor stage count; win points +0x15c; per-team results from +0x16c (0x18 apart); winning
        // teams +0x154 (intermediate), +0x158 (end); status +0x60; +0x65 a request under way.
        fest: super::enhancements::schedule::FestClient {
            fest_id: 0x70,
            resource_id: 0x98,
            revision: 0xd0,
            times: 0x128,
            time_size: 8,
            tricolor_stages: 0x150,
            win_points: 0x15c,
            results: 0x16c,
            result_team_size: 0x18,
            intermediate_win: 0x154,
            final_win: 0x158,
            status: 0x60,
            status_answered: 1,
            request_under_way: 0x65,
        },
        // The schedule client: twelve battle entries of 0x60 bytes from +0x50, ten shifts of 200 bytes from +0x4d0, the
        // season at +0xca0; statuses +0x12f4 (battles), +0x12f8 (shifts), +0x12fc (season), +0x12f0 (all). Salmon Run is
        // match type 9; reward gear kinds 1 head, 2 clothes, 3 shoes. Members as the request methods main+0x2986850 and
        // main+0x296ef48 fill them.
        schedule: super::enhancements::schedule::ScheduleClient {
            vs: super::enhancements::schedule::Entries { first: 0x50, size: 0x60, count: 12 },
            coop: super::enhancements::schedule::Entries { first: 0x4d0, size: 200, count: 10 },
            vs_entry: super::enhancements::schedule::VsEntry {
                start: 0,
                end: 8,
                regular: 0x14,
                bankara: [0x1c, 0x28],
                x: 0x34,
                league: 0x40,
                league_id: 0x4c,
                used: 0x50,
                unused: &[
                    (0x10, 0xffff_ffff_0000_0000),
                    (0x18, 0xffff_ffff),
                    (0x20, u64::MAX),
                    (0x28, 0xffff_ffff_0000_0000),
                    (0x30, 0xffff_ffff),
                    (0x38, u64::MAX),
                    (0x40, 0xffff_ffff_0000_0000),
                    (0x48, u64::MAX),
                ],
            },
            coop_entry: super::enhancements::schedule::CoopEntry {
                start: 0,
                end: 8,
                stage: 0x10,
                boss: 0x14,
                weapons: 0x18,
                match_type: 0x28,
                cleared: 0x30,
                gear_kind: 0x38,
                gear_id: 0x3c,
                used: 0x40,
                records: [0x48, 0x60, 0x78],
                record_unused: 0xffff_ffff_0000_0000,
                id: 0x90,
                valid: 0xb8,
                gear_kinds: [1, 2, 3],
            },
            coop_type: 9,
            season_start: 0xca0,
            season_end: 0xca8,
            season_id: 0xcb0,
            season_cleared: 0xcb4,
            season_valid: 0xcb8,
            status_vs: 0x12f4,
            status_coop: 0x12f8,
            status_season: 0x12fc,
            status_all: 0x12f0,
        },
    });
    super::enhancements::schedule::install(base, mem_space);
}

/// `ldrb w8, [x0, #8]; mov x21, x2; mov x19, x1; mov x20, x0; cbz w8`: the moves kept, the dirty check called.
#[cfg(nx_runtime)]
static ASPECT: crate::profile::libs::sead::projection_aspect::Sites = crate::profile::libs::sead::projection_aspect::Sites {
    updates: &[crate::profile::libs::sead::projection_aspect::Update {
        at: 0x35899c4,
        expected: &[0x3940_2008, 0xaa02_03f5, 0xaa01_03f3, 0xaa00_03f4, 0x3400_0128],
        code: &[0xaa02_03f5, 0xaa01_03f3, 0xaa00_03f4, 0x9400_0000, 0x3400_0120],
        call: 3,
    }],
    perspective: (0x57213b8, 0x3589d74),
    frustum: (0x57214b8, 0x358a0f4),
    world_cameras: None,
    event_manager: None,
    // Two views built from their own field of view and their target's shape (main+0x379e3b0 when its +0x223 flag is
    // clear, and the one calling at main+0x36e99a4), written straight into a view's matrices.
    direct: &[0x36e99a4, 0x379e51c],
    // The dirty check is inlined at 44 places (each ends in the vtable's matrix entry and `strh #0x100` into the
    // flags); the one patched above is a point projection's.
    matrix_entries: true,
    // The camera update's aspect stores (main+0x1010150): from the screen layer's rect (the Main view; the display's
    // resize multiplies its shape by a factor, agl::lyr::Layer::calc_ main+0x36191e8), and from a target's size.
    screen_views: &[
        crate::profile::libs::sead::projection_aspect::ScreenView { at: 0x10104d4, expected: 0xbd02_d260, screen: true },
        crate::profile::libs::sead::projection_aspect::ScreenView { at: 0x10105d4, expected: 0xbd02_d262, screen: false },
    ],
};

/// The HUD's screens (layout names).
#[cfg(nx_runtime)]
const HUD_SCREENS: &[&std::ffi::CStr] = &[
    c"VS_MainTV_00",
    c"VS_Beat_00",
    c"VS_BeatMessage_00",
    c"VS_Beaten_00",
    c"VS_MapLine_00",
    c"VS_BeatenNotice_00",
    c"VS_Emote_00",
    c"VS_PointFlag_00",
    c"VS_PointTrap_00",
    c"VS_PointSpecial_00",
    c"VS_AnnounceAllBeat_00",
    c"VS_AnnounceVsRule_00",
    c"VS_MiiName_00",
    c"VS_Energy_00",
    c"VS_LiftCount_00",
    c"VS_ShachihokoCaution_00",
    c"VS_ShachihokoCount_00",
    c"VS_ShachihokoGoal_00",
    c"VS_ShachihokoCheckPoint_00",
    c"VS_ClamCount_00",
    c"VS_ClamCount_01",
    c"VS_ClamGoal_00",
    c"VS_AutoWatching_00",
    c"Coop_MainTV_00",
    c"Coop_Beaten_00",
    c"Coop_LastOne_00",
    c"Coop_Target_00",
    c"Coop_WaveHeight_00",
    c"Coop_WpnChange_00",
    c"Coop_PlayerName_00",
    c"Coop_MachinePosition_00",
    c"Coop_BossGauge_00",
    c"Coop_GuideBtn_00",
    c"Msn_MainTV_00",
    c"Msn_WdmMainTV_00",
    c"Msn_CheckPoint_00",
    c"Msn_RespawnCount_00",
    c"Msn_Rogaining_00",
    c"Msn_Canning_00",
    c"Msn_LvUPInfo_00",
    c"Msn_PointGuide_00",
    c"Msn_SearchMarker_00",
    c"Msn_BossMarker_00",
    c"Cmn_NoInk_00",
    c"Cmn_GuideBtn_00",
    c"Cmn_GuideActionPoint_00",
    c"Cmn_Balloon_00",
    c"Cmn_InterimAnnounce_00",
    c"Cmn_Status_00",
    c"Lobby_GuideBtn_00",
    c"Shr_Points_00",
    c"Plz_PointerGuide_00",
];
