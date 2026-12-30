// Phive, and the Havok worlds under it. Where Splatoon 3 1.0.0 keeps them.

use crate::profile::engines::modulesystem;
use crate::profile::libs;

pub(super) fn give() {
    // Phive's draw-shape thread (main+0x3b0dddc) builds at level of detail 1.
    modulesystem::engine::physics::physics_draw::install(
        modulesystem::engine::physics::physics_draw::At {
            level_of_detail: 1,
            // By PhiveConfig's LayerEntityCollection. Its sensors have no layers of their own.
            roles: &[(
                modulesystem::engine::physics::physics_draw::Kind::Character,
                libs::phive::config::Layers::Entity,
                &["SplPlayer", "MissionEnemy", "SplCoopEnemy"],
            )],
        },
    );
    libs::phive::system::AT.give(libs::phive::system::At {
        instance: 0x57906f0,
        config: 0x18,
        dynamics_framework: 0xe8,
        worlds: 0xb8,
        hknp_world: 0xc0,
        filter: None,
    });
    libs::phive::config::AT.give(libs::phive::config::At {
        entity_names: 0x318,
        entity_colors: 0x458,
        sensor_names: 0x338,
        sensor_colors: 0x468,
        sub_entity: None,
        nav_mesh_materials: None,
        nav_mesh_characters: None,
    });
    // hknpBody and hkGeometry members from the game's own reflection data.
    libs::hknp::world::AT.give(libs::hknp::world::At {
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
    libs::phive::rigid_body::AT.give(libs::phive::rigid_body::At {
        filter_info_holder: [0x180, 0x188],
        filter_info: 0x8,
        actor: None,
    });
    // As Phive's draw-shape builder calls it (main+0x3c2665c).
    libs::hknp::shape::AT.give(libs::hknp::shape::At {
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
}
