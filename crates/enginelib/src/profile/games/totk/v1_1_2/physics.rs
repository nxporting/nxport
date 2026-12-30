// Phive, and the Havok worlds under it. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::engines::modulesystem::engine::system::system_registry;
use crate::profile::libs;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    libs::hknp::compound_shape::AT.give(libs::hknp::compound_shape::At {
        update_instances: 0x100a520,
        instances: 0x48,
        instance_count: 0x5c,
        instance_size: 0x40,
        rotation: 0x0,
        translation: 0x10,
        scale: 0x20,
        shape: 0x30,
        flags: 0x1c,
        flag_enabled: 0x40,
        vtable: 0x41f31f0,
    });
    libs::phive::static_compound::AT.give(libs::phive::static_compound::At {
        field_corner: [-5000.0, -4000.0],
        field_sections: [10, 8],
        section_size: 1000.0,
        instance: 0x462ac90,
        sets_owner: 200,
        sets: 0x208,
        sets_offset: 0x21c,
        set_id: 0x28,
        set_info: 0x30,
        file_base: 0x8,
        file_size: 0x10,
        entry_count: 0x28,
        entries: 0x30,
        entry_size: 0x20,
        entry_layer: 0x18,
        entry_hash: 0x8,
        instance_count: 0x60,
        instances: 0x68,
        instance_size: 0x14,
        instance_id: 0xa,
        hash_keys: 0x38,
        hash_indices: 0x40,
        hash_slots: 0x4c,
        bodies: 0x20,
        listed_entries: 0x4010,
        part_count: 0xa0,
        parts: 0xa8,
        body_of: 0x748060,
        // The section loader's records (system 9, by its getter main+0x11af654; main+0x99b634 walks 16 in each of two banks, 0x48 bytes apiece): the handle on the
        // file's resource at +0x8 (its unit at +0x10), the set at +0x30; the unit's path string (main+0x77e3c8 names the
        // file by it) at +0x2d8.
        sections: || system_registry::system(9),
        field_name: 0x940,
        load_kind: 0x93c,
        around_loaded: 0xb60,
        record_banks: &[0x30, 0x4b0],
        records_per_bank: 16,
        record_size: 0x48,
        record_set: 0x30,
        record_resource: 0x10,
        resource_path: 0x2d8,
        body_holder: 0x78,
        component_key: 0x463bac0,
        part_shape: 0x10,
    });
    libs::phive::system::AT.give(libs::phive::system::At {
        instance: 0x462ac90,
        config: 0x18,
        dynamics_framework: 0xc8,
        worlds: 0xc0,
        hknp_world: 0xe0,
        filter: Some(libs::phive::system::FilterAt { filter: 0x28, hit: 0x895b5c, layers: 0x10 }),
    });
    libs::phive::config::AT.give(libs::phive::config::At {
        entity_names: 0x310,
        entity_colors: 0x450,
        sensor_names: 0x330,
        sensor_colors: 0x460,
        sub_entity: Some((0x320, 0x480)),
        nav_mesh_materials: Some((0x3d0, 0x4c0)),
        // CostScaleTable is read there by the pathfinding (main+0x8501bc in TotK 1.1.2).
        nav_mesh_characters: Some(libs::phive::config::NavMeshCharacters { names: 0x3e0, colors: 0x4b0, cost_scales: 0x410 }),
    });
    // hknpBody and hkGeometry members from the game's own reflection data.
    // A step (main+0xb07a78) gives the world's signal (world+0x800) before anything else it does with the world.
    libs::hknp::world::install(base, mem_space, 0xb07bb4, 0x1cdef0);
    libs::hknp::world::AT.give(libs::hknp::world::At {
        bodies: 0x38,
        body_count: 0x40,
        body_size: 0xc0,
        transform: 0x0,
        index: 0x50,
        flags: 0x54,
        flags_added: 0x3,
        shape: 0x78,
        user_data: 0xb8,
        // What the world's step calls for a static body whose shape says its bounds changed (main+0x1da3c0).
        // Set to 1 by the step's functions when they are done (main+0x1cd8bc).
        state: Some(0x830),
        set_body_shape: Some(0x153b40),
        ray: Some(libs::hknp::world::RayAt {
            // Phive's character controller casts a ray at main+0x2bb010 (its call at main+0x2bb178), and a node of the
            // game's logic graphs at main+0x1183c48; both build the collector and query as read here.
            cast_ray: 0x400,
            ray_collector: 0x461d4d8,
            ray_collector_vtable: 0x10,
            ray_collector_init: 0x28,
            ray_constants: 0x46160f0,
            ray_unit: 0x60,
            query_ray: 0x40,
            query_data: 0x20,
            query_data_value: 0x00f3_0801,
            query_data_ids: 0x10,
            // The controller's probe (main+0x2bb010) stores 0xffff in the ids word of its query; its frame holds the
            // collector (0xb0 bytes, as main+0x7e2c4c resets it) and the query (0x80 bytes); 0x7f7fffee is the constant
            // the probe and the logic node main+0x1183c48 put for a zero component of the inverse way.
            query_ids_value: 0xffff,
            collector_size: 0xb0,
            query_size: 0x80,
            ray_infinity: 0x7f7f_ffee,
            collector_hits: 0xc,
            collector_result: 0x20,
            result_point: 0x0,
            result_normal: 0x10,
            result_fraction: 0x20,
            result_body: 0x58,
        }),
    });
    // As Phive's collision filters read them: bodies main+0xc18398, sensors main+0x895990.
    libs::phive::rigid_body::AT.give(libs::phive::rigid_body::At {
        filter_info_holder: [0x140, 0x148],
        filter_info: 0x8,
        actor: Some((0x110, 0x8)),
    });
    libs::hknp::shape::AT.give(libs::hknp::shape::At {
        shape_type: 0x18,
        shape_functions: 0x461c4e0,
        shape_functions_size: 0x200,
        build_surface_geometry: 0x120,
        memory: 0x4615330,
        geometry_size: 0x38,
        geometry_ctor: 0xf354f4,
        geometry_vertices: 0x18,
        geometry_triangles: 0x28,
        remove_reference: 0x7e3a50,
        add_reference: Some(0x6883c0),
    });
    // As main+0xf3532c makes a mesh of another shape's surface.
    libs::hknp::mesh_shape_build::AT.give(libs::hknp::mesh_shape_build::At {
        info_ctor: 0xf35520,
        build: 0xf355d0,
        geometry_vertices: 0x18,
        geometry_triangles: 0x28,
        size: 0x8,
        user_data: 0x28,
        held_shape: 0x28,
        referenced_shape: 0x40,
    });
    // The AI world's holder: Havok AI's step (main+0xa5f390) is given its first member as the hkaiWorld. Members from
    // the game's own reflection data; instances read as Havok's accessors read them (main+0x2524868, main+0x25017f4).
    // As main+0x112e238 gets it; its slots as its update main+0x104e2a8 walks them (TotK 1.1.2).
    libs::phive::nav_mesh_mgr::AT.give(libs::phive::nav_mesh_mgr::At {
        instance: || system_registry::system(8),
        files: 0x4c8,
        slots: 0x18,
        tile_slots: 10,
        slot_size: 0x78,
        slot_mesh: 0x8,
        mesh_instance: 0x10,
    });
    libs::hkai::world::AT.give(libs::hkai::world::At {
        holder: 0x462ab88,
        holder_world: 0x0,
        streaming_collection: 0x130,
        instances: 0x38,
        instance_info_size: 0x110,
        info_instance: 0x0,
        instance_data: 0x20,
        reference_frame: 0x60,
        original_faces: 0x18,
        num_original_faces: 0x20,
        original_edges: 0x28,
        num_original_edges: 0x30,
        original_vertices: 0x38,
        num_original_vertices: 0x40,
        original_face_data: 0x48,
        face_data_striding: 0x50,
        original_mesh: 0x68,
        edge_map: 0x70,
        face_map: 0x90,
        instanced_faces: 0xb0,
        instanced_edges: 0xc0,
        owned_faces: 0xd0,
        owned_edges: 0xe0,
        owned_vertices: 0xf0,
        face_flags: 0x100,
        instanced_face_data: 0x120,
        owned_face_data: 0x140,
        face_hidden: 0x1,
        mesh_aabb: 0x90,
        face_size: 0xc,
        face_start_edge: 0x0,
        face_num_edges: 0x8,
        edge_size: 0x14,
        edge_a: 0x0,
        edge_b: 0x4,
        edge_opposite_face: 0xc,
    });
    // Silhouette generators (TotK 1.1.2): the allocator pointer main+0x4615330, the physics-body generator's size 0xd0, its
    // constructor main+0xd9ebc0, point setter main+0xd9ea40, orientation setter main+0xd9ed30, bounds main+0x101220; hkaiWorld add
    // main+0xa65140 and remove main+0x23e8370, release main+0x7e3a50; main+0xd9e4ec gives a static obstacle's generator the
    // extrusion 3.0, mask -1 and flags 0x101; the world's generators are an array at +0x200.
    libs::hkai::silhouette::AT.give(libs::hkai::silhouette::At {
        allocator: 0x4615330,
        size: 0xd0,
        construct: 0xd9ebc0,
        set_shape: 0xd9ea40,
        set_transform: 0xd9ed30,
        bounds_over: 0x101220,
        shape_changed_slot: 0x30,
        add: 0xa65140,
        remove: 0x23e8370,
        release: 0x7e3a50,
        mask: 0x24,
        flags: 0xa7,
        bounds: 0x50,
        fresh: 0xa6,
        setting_flag: 0x90,
        setting_value: 0x94,
        setting_source: 0x20,
        extrusion: 0xbc,
        points: 0x70,
        extrusion_value: 3.0,
        mask_value: u32::MAX,
        flags_value: 0x101,
        generators: 0x200,
    });
    // Phive's draw-shape thread (main+0x2341bd8) builds at level of detail 1.
    modulesystem::engine::physics::physics_draw::install(
        modulesystem::engine::physics::physics_draw::At {
            level_of_detail: 1,
            // By PhiveConfig's LayerEntityCollection, SubLayerEntityCollection and LayerSensorCollection: what an attack
            // layer hits in LayerSensorFilterTable is a target.
            roles: {
                use crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind;
                &[
                    (Kind::Helper, libs::phive::config::Layers::SubEntity, &["AirWall"]),
                    (Kind::Character, libs::phive::config::Layers::Entity, &["Player", "Friendly", "Character", "HugeCharacter", "RiddenRaumiGolem"]),
                    (
                        Kind::Target,
                        libs::phive::config::Layers::Sensor,
                        &["Object", "SmallObject", "Player", "Enemy", "EnemyZonau", "NPC", "Friendly", "Animal", "TgtHitAll", "Tree"],
                    ),
                    (
                        Kind::Attack,
                        libs::phive::config::Layers::Sensor,
                        &["PlayerAttack", "EnemyAttack", "EnemyZonauAttack", "NPCAttack", "FriendlyAttack", "AttackAll"],
                    ),
                    (
                        Kind::Area,
                        libs::phive::config::Layers::Sensor,
                        &["InDoor", "StaticGeneralArea", "GeneralArea", "ForbidAutoPlacementArea", "Miasma", "Fluid", "Tar"],
                    ),
                    (Kind::Chemical, libs::phive::config::Layers::Sensor, &["ChemicalObject", "ChemicalElement", "SpecialChemical"]),
                    (Kind::Perception, libs::phive::config::Layers::Sensor, &["PerceptionSensor", "PerceptionEmitter"]),
                ]
            },
        },
    );
    // A face's material as the pathfinding query reads it (main+0x1b85ba0): the top bits, up to the last material.
    modulesystem::engine::physics::navmesh_draw::install(
        modulesystem::engine::physics::navmesh_draw::At { material_shift: 26, material_max: 0x18 },
    );
}
