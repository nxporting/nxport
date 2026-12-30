// Actors, their components and the logic they run. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::games::totk;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    // The actor's type name (a C string) and its position (read as floats ~1800 times in main).
    modulesystem::engine::actor::actor::IDENTITY_AT.give(modulesystem::engine::actor::actor::IdentityAt {
        name: 0x218,
        position: 0x2b4,
        // The actor takes its placement into position +0x2b4 and rotation +0x2c0 (vtable slot 41, main+0x2450734).
        rotation: 0x2c0,
    });
    modulesystem::engine::actor::actor::AT.give(modulesystem::engine::actor::actor::At {
        state: 0x24,
        state_made: 3,
        state_awake: 4,
        pre_actor: 0x370,
        pause_groups: [0x3f4, 0x3f8],
        request_delete: 0x8126f0,
        // What the class check of a map object's actor (main+0x245381c) compares with.
        class: Some(0x462ac70),
    });
    // The logic graph an actor runs: from the actor through three objects to the instance, which points back; the driver's
    // contexts, nodes and node table (TotK 1.1.2, main+0x746370 and main+0x7e659c read them).
    modulesystem::engine::actor::actor_logic::AT.give(modulesystem::engine::actor::actor_logic::At {
        actor_chain: [0x48, 0x228, 0x3c8],
        owner: 0x1f8,
        files_count: 0x18,
        files: 0x20,
        file_size: 0x18,
        observer: 0x40,
        resource: 0x10,
        node_count: 0x60,
        node_objects: 0x68,
        resource_file: 0x10,
        resource_nodes: 0x48,
        entry_size: 0x3c,
        entry_name: 0x8,
        entry_body: 0x14,
        file_strings: 0x24,
        file_header: 0x74,
        file_commands: 0xc,
        file_nodes: 0x10,
        command_size: 0x18,
        file_parameters: 0x34,
        body_parameters: 0x30,
        body_links: 0x90,
        body_link_offsets: 0xa4,
        object_body_slot: 0x98,
        object_state: 0x18,
        // Set after a node's enter callbacks (main+0x746370), cleared with bits 0 and 3 when it is left (main+0x7e659c).
        state_entered: 2,
        object_plug: 0x1e,
    });
    modulesystem::engine::actor::actor_mgr::AT.give(modulesystem::engine::actor::actor_mgr::At {
        instance: 0x462ab30,
        lists: &[0x3c0, 0x3d8, 0x3f0],
        list_node: 0x14,
        register_call: 0xc0f408,
        register: 0xc0f4c4,
        unregister_call: 0xf590dc,
        unregister: 0x10ca8ac,
        registry_lock: 0x2b15370,
        registry_unlock: 0x2b15380,
        registry_mutex: 0,
        registry_count: 0x28,
        registry_root: 0x38,
        node_left: 0,
        node_right: 8,
        actor_type_node: 0x140,
        actor_chain: 0x138,
        chain_next: 0x38,
    });
    modulesystem::engine::actor::actor_mgr::install(base, mem_space);
    modulesystem::engine::framework::sp_step_rate::AT.give(modulesystem::engine::framework::sp_step_rate::At {
        instance: 0x4631410,
        type_count: 0x8,
        types: 0x10,
    });
    modulesystem::engine::component::english_names::ENGLISH.give(&[
        (0x42e00b8, "Chemistry"),
        (0x42e2910, "Combining"),
        (0x42e3538, "Culling"),
        (0x42e47f0, "Game effects"),
        (0x4347180, "Game physics"),
        (0x434b208, "Special powers"),
        (0x436b250, "Game graphics"),
        (0x436b958, "Game graphics rendering"),
        (0x4373cf8, "Grass"),
        (0x4387120, "Game reactions"),
        (0x43ed718, "World manager"),
        // Components.
        (0x432bec8, "Fellable tree"),
        (0x4334b78, "Voice"),
        (0x4321d90, "Actor position calculator"),
        (0x4321e88, "Actor rendering proxy client"),
        (0x4321fb0, "Affiliation"),
        (0x4322100, "AI schedule"),
        (0x43222c8, "Animation-driven movement"),
        (0x4322ee0, "Attachment"),
        (0x4322ff0, "Attention receiver"),
        (0x4323138, "Attention sender"),
        (0x4323428, "Battle staging"),
        (0x4323520, "Bokoblin basket"),
        (0x4323778, "Bow"),
        (0x4324778, "Chemical"),
        (0x4324ae8, "Color variation"),
        (0x4325000, "Coupler"),
        (0x4325280, "Custom house control"),
        (0x43259e8, "Death"),
        (0x4325c60, "Dug fragment info"),
        (0x43260a8, "Drop"),
        (0x43261b0, "Crowd AS"),
        (0x4326440, "Crowd model"),
        (0x4327828, "Dynamic equipment"),
        (0x4327ba8, "Effect blur"),
        (0x4327ca0, "Emotion"),
        (0x4327d98, "Equipment base"),
        (0x43287b0, "Equipment user"),
        (0x43290b8, "ForceNoHit arbiter"),
        (0x43296f0, "Game model controller"),
        (0x43299d0, "Game physics"),
        (0x4329d20, "Game reaction controller"),
        (0x432a218, "Game XLink sub"),
        (0x432a568, "General counter"),
        (0x432a660, "Terrain control"),
        (0x432adc8, "Horse"),
        (0x432b300, "Life"),
        (0x432b4b0, "Liftable"),
        (0x432b790, "Lifter"),
        (0x432c100, "Memory management"),
        (0x432ca08, "Model debug"),
        (0x432cce8, "Navmesh object"),
        (0x432ce20, "Territory management"),
        (0x432d078, "Path finding"),
        (0x432d170, "Perception emitter"),
        (0x432d568, "Perception receiver"),
        (0x432deb0, "Surroundings analysis"),
        (0x432dfa8, "NPC individual info"),
        (0x432e0c0, "Placement correction"),
        (0x432e1b8, "Placement motion"),
        (0x432e2b0, "Player"),
        (0x4330698, "Player camera"),
        (0x4330ab0, "Position vibration check"),
        (0x4330e68, "Pouch content"),
        (0x43310d0, "Quadruped"),
        (0x43313c8, "Mineru golem"),
        (0x4331510, "Replacement model"),
        (0x4331e28, "Sage soul"),
        (0x4332020, "Sensor hit"),
        (0x43322a8, "Sheath"),
        (0x4332430, "Shield"),
        (0x4332688, "Shootable"),
        (0x4332970, "Shooter"),
        (0x4332a68, "Shop"),
        (0x4332b60, "Slotting in"),
        (0x4332c58, "Wing flap sound"),
        (0x4332dc0, "Footsteps"),
        (0x4332eb8, "Sound occlusion"),
        (0x4332fd0, "Special power"),
        (0x4333178, "Special power receiver"),
        (0x4333328, "Special figure"),
        (0x4333550, "Static equipment"),
        (0x4333728, "Crowd"),
        (0x4333860, "Sweeping out"),
        (0x4333cd0, "Sword blur"),
        (0x4333e18, "Target management"),
        (0x4334458, "Traveler"),
        (0x4334f00, "Weapon"),
        (0x4335248, "World info"),
        (0x4336360, "Zonai gear control"),
        (0x45ffcc0, "Event preloading"),
        (0x45ffdc0, "Event member"),
        (0x45fff58, "Event performer"),
        (0x46003e0, "Model"),
        (0x4604e10, "Physics"),
    ]);
    modulesystem::engine::actor::reference_position::AT.give(modulesystem::engine::actor::reference_position::At {
        owner: 0x462b058,
        method_reference_positions: 0x90,
        method_set: 0x20,
        method_try_get: 0x38,
        method_set_extra: 0x48,
        method_clear_extra: 0x50,
    });
    modulesystem::engine::actor::load_around::install(
        base,
        mem_space,
        modulesystem::engine::actor::load_around::At { kept: 0xb39be4, kept_code: [0xb940_8b68, 0xf001_d797, 0xf940_0b73, 0x7100_011f, 0xf941_62f7, 0x5400_034c],
            // The per-frame distribution of the focus actor's place (the section loader's centre, the nav mesh manager's, ...).
            focus: 0xb3955c,
            focus_code: 0x910a_d2ba,
        },
    );
    // Blackboard: the first component of [actor+0x228], its table at +0x10 (as the area renderer main+0x1581730 reads it).
    modulesystem::engine::component::blackboard::AT.give(
        modulesystem::engine::component::blackboard::At {
            components: 0x228,
            table: 0x10,
            hash: 0x688b3c,
            find_s32: 0x10308c4,
        },
    );
    // An actor's components, as main+0x6d0b1c goes through them; a component names itself by its method +0xc8.
    modulesystem::engine::component::AT.give(modulesystem::engine::component::At {
        count: 0x220,
        table: 0x228,
        own_count: 0x230,
        own: 0x238,
        name: 0xc8,
    });
    // ModelBind: component 3 of [actor+0x228], vtable main+0x4600708 (its calc main+0x8ced90 at +0xe8, read by the actor
    // transform update main+0x9d465c after the bound check main+0x9d48a0 of +0x80); offset +0x40; bound-to link +0x70
    // (its handle id +0x80), bone name +0x88, BindType +0x1a0, flags +0x1a4. Not bound by the editor: equipment binds again
    // on its own (main+0x6c76d0 sets bone and offset from the user's EquipmentUser). Actor links as main+0x70488c reads
    // them: handle slot +0x8, id +0x10; a slot's actor +0x40, id +0x48; the actor's state +0x24, states 7..8 going.
    {
        use crate::profile::engines::modulesystem::engine::component::model_bind;
        model_bind::AT.give(model_bind::At {
            components: 0x228,
            component_count: Some(0x220),
            slot: 3,
            vtable: 0x4600708,
            bound: 0x70,
            bound_to: 0x80,
            offset: 0x40,
            bone: 0x88,
            bind_type: 0x1a0,
            flags: 0x1a4,
            bind: Err("bound again by its owner as it updates (equipment sets bone and offset from its user's EquipmentUser)"),
        });
        modulesystem::engine::actor::actor_link::AT.give(modulesystem::engine::actor::actor_link::At {
            slot: 0x8,
            id: 0x10,
            slot_actor: 0x40,
            slot_id: 0x48,
            actor_state: 0x24,
            going: 7..=8,
        });
    }
    // EquipmentUser (TotK 1.1.2): component 70 of [actor+0x228] (offset 0x230), an object of 0x4750 bytes whose constructor
    // (main+0xfe4310) sets its vtable (main+0x43287b0) and initialises 21 actor links, each a vtable, a handle slot and an
    // id (0xffffffff for none), from +0x20 every 0x18 bytes (Player: Weapon_Spear_109, Weapon_Bow_104, Weapon_Shield_103,
    // the armour, Weapon_Quiver_001, accessories and PlayerRaulHand in them).
    totk::component::equipment_user::AT.give(totk::component::equipment_user::At { components: 0x228, component: 0x230, vtable: 0x43287b0, links: 0x20, link_count: 21, link_size: 0x18 });
    modulesystem::engine::component::component_view::GAME_VIEWERS.give(&totk::component::equipment_user::VIEWERS);
}
