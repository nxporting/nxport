// Profile and hooks for The Legend of Zelda: Tears of the Kingdom v1.1.2.
// NSO Build ID: 9a10ed9435c06733da597d8094d9000ab5d3ee60

// The hook writes code of its own into trampolines: native runtime only.
#[cfg(nx_native)]
pub mod font_draw;
#[cfg(nx_native)]
pub mod model;

use crate::profile::VersionProfile;

use super::aspect;
use super::frame_time::{self, Sites};

pub static PROFILE: VersionProfile = VersionProfile {
    version_string: "1.1.2",
    build_id_prefix: "9a10ed9435c06733da597d8094d9000a",
    #[cfg(nx_runtime)]
    install_hooks: Some(install_v1_1_2_hooks),
    #[cfg(not(nx_runtime))]
    install_hooks: None,
    heap_instance_offset: Some(0x047137d0),
    allocator_pool_offset: Some(0x0466e500),
    #[cfg(nx_native)]
    draw_item: Some(draw_item),
    #[cfg(not(nx_native))]
    draw_item: None,
};

/// Frame pacing and game time (frame_time.rs): the pacer at main+0x8f6670, the time manager's update at main+0x7f7a28.
pub static SITES: Sites = Sites {
    lowest: 0xea87e0,
    veto: 0x8f67f8,
    step: 0x7f7a38,
    step_code: frame_time::step_code(0xd001_f1c8),           // adrp x8, main+0x4631000
    input: 0x8f633c,
    input_code: frame_time::input_code(0xf001_ea08, 0xf945_cd08), // adrp x8, main+0x4639000; ldr x8, [x8, #0xb98]
    camera_rate: Some((0x1d3675c, 0xc54)),
    ground_carry: Some((0xbbb4b4, 0xf940_0348)), // ldr x8, [x26]
    cloth: None, // 1.1.2 leaves that clock unset
    equip_cooldown: Some((0xa02330, 0xa0232c)),
    rotate_check: Some((0x2134264, 0x10b34c0, 0x2134454)), // the update main+0x2134244 (vtable main+0x4593ed8 + 0x110)
    // The map screen's update main+0xf1bdbc: the stick at [x27], the old x in w25.
    map_pan: Some((0xf1d64c, frame_time::map_pan_code(0xbd40_0361, 0xbd40_0762, 0x1e27_0320, 0xbd47_0904, 0xd001_4788))),
    gyro_pitch: Some((0x1d49fac, 0xbd44_3ac9, 0x1d49eb4)), // the aim update main+0x1d49e24; ldr s9, [x22, #0x438]
};

/// Screen shapes other than 16:9 (aspect.rs, hud.rs).
pub static ASPECT_SITES: aspect::Sites = aspect::Sites {
    aspect_const: 0x3813d0c,
    ratio: [0x19b5480, 0x1ece314],
    show: [(0x1ae042c, 0x1ae0454), (0x1adf824, 0x1adf868)],
    moved: 0x1ae4c24,
    floor: [0x12c2410, 0x12c2828],
    camera: [0xccbcb8, 0x1255594],
    fovy: 0x1a61bd4, // in sead::PerspectiveProjection::setFovy_ (main+0x1a61b94)
    layout: [0x79d818, 0x40e38], // in main+0x79d804 and main+0x40e24
    movie: [0x247dd54, 0x247dd84], // in main+0x247dc40, the event movie's draw
};

/// --log-draw-items: main+0x763718 takes (renderer, item, ...), keeps the item at [x29 - 0x20] and calls the renderer's
/// draw callback (return address main+0x763798); most of the frame's draws come through it.
#[cfg(nx_native)]
unsafe fn draw_item() -> u32 {
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let mut fp: usize;
    std::arch::asm!("mov {}, x29", out(reg) fp, options(nomem, nostack));
    for _ in 0..16 {
        if fp < 0x1000 || fp & 7 != 0 {
            break;
        }
        let next = *(fp as *const usize);
        let ret = *((fp + 8) as *const usize);
        if ret == base + 0x763798 && next > 0x1000 && next & 7 == 0 {
            let item = *((next - 0x20) as *const usize);
            return ((item >> 3) as u32) | 1;
        }
        if next <= fp {
            break;
        }
        fp = next;
    }
    0
}

#[cfg(nx_native)]
extern "C" {
    fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
}

/// The hooks every runtime takes (they rewrite instructions and call HLE trampolines, so a lifted game has them too),
/// then natively the ones that write code of their own into trampolines.
#[cfg(nx_runtime)]
pub unsafe fn install_v1_1_2_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    // 1. Screen shapes, installed whatever the settings: the dynamic aspect ratio is switched while the game runs
    //    (host/live.rs), and a lifted game keeps the hooks it was lifted with.
    aspect::install(base, mem_space, &ASPECT_SITES);
    // 2. Game time from real time, and the pacer unlocked; the frame-rate setting caps it while the game runs.
    // Installed whatever the setting, as the aspect hooks.
    frame_time::install(base, mem_space, &SITES);
    // 3. Mouse aiming reads the camera's angles (installed whatever the settings, as above).
    super::camera_angles::install(base, mem_space);
    // 4. Placement jobs paced to the present (a scheduling workaround, not a code hook).
    if crate::settings::get().totk.enhancements.placement_after_present {
        crate::horizon::vi::pace_to_present("PlacementMgr");
    }
    #[cfg(nx_native)]
    if crate::guest::exec::aot::native_rewrites() {
        install_native_hooks(base, mem_space);
    }
    // Register the in-engine editor's game-reading backend. Scene slots: the static the scene setup fills
    // (slot 0 "Master_Field", slot 1 "UI"); EnvObj type info: the table EnvObj::registClass fills; icon names: the
    // table EnvObj::initialize_ tags objects from; env sets: what the scene setup and the environment's reload call to
    // switch a scene's environment; PlacementMgr: what loading a map file spawns its entries through;
    // BancModule: the game's map file loader.
    // The scene's debug drawing (gsys::ModelScene::drawDebug, empty in retail) through agl's DevTools: the map editor's
    // primitive models. PlacementMgr: as for the editor below.
    // What the editor reads of the game is laid out so in this version.
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::main_view::set_layout(crate::profile::engines::modulesystem::editor::main_view::Layout {
        context_frame: 0x28,
        frame_scene: 0x1ec0,
        scene_views: 0x8,
        scene_records: 0x10,
        record_depth: 0x420,
        place_offset: 0x0,
        place_pool: 0x8,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::placement_mgr::set_layout(crate::profile::engines::modulesystem::placement_mgr::Layout {
        pre_actor_type: 0x18,
        pre_actor_actor: 0x20,
        pre_actor_position: 0x40,
        pre_actor_rotation: 0x4c,
        pre_actor_scale: 0x70,
        pre_actor_hash: 0x88,
        pre_actor_flags: 0x98,
        type_name: 0x14,
        flag_taken_out: 1 << 23,
        flags_hidden: 0x80_0783,
        flag_of_entry: 1 << 28,
        no_group: 0xffff_ffff,
        pre_actor_in_use: 0x100,
        delegate_entry: 0x18,
        delegate_placed: 0x20,
        entry_position: 0x0,
        entry_rotation: 0xc,
        entry_scale: 0x18,
        entry_hash: 0x38,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::debug_draw::set_layout(crate::profile::engines::modulesystem::editor::debug_draw::Layout {
        camera_matrix: 0x8,
        camera_position: 0x38,
        projection_matrix: 0xc,
    });
    #[cfg(nx_native)]
    crate::profile::libs::gsys_model_scene::set_layout(crate::profile::libs::gsys_model_scene::Layout {
        info_layer: 0x28,
        info_camera: 0x38,
        info_projection: 0x40,
        info_viewport: 0x48,
        info_draw_context: 0x58,
        layer_name: 0xe0,
        scene_render_context_count: 0x1a0,
        scene_render_contexts: 0x1a8,
        render_context_size: 0x19f0,
        context_enabled: 0x648,
        context_frame_buffer: 0x540,
        render_buffer_bind: 0x48,
        ret: 0xd65f_03c0,
        b: 0x1400_0000,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::terrain::terrain_edit_camera::set_layout(crate::profile::engines::modulesystem::terrain::terrain_edit_camera::Layout {
        priority_editor: 10,
        priority_let_go: 100,
        priority_give_back: 50,
        cameras: 0x238,
        camera_stride: 0x20,
        camera_max: 32,
        look_at: 0x8,
        projection: 0x10,
        matrix: 0x8,
        method_matrix: 0x20,
        eye: 0x38,
        projection_dirty: 0x8,
        component_actor: 0x18,
        component_scene: 0x28,
        projection_near: 0x98,
        projection_far: 0x9c,
        projection_fovy: 0xa0,
        projection_aspect: 0xb0,
        place: 0x38..0x5c,
        place_f64: 0x60..0x90,
        projection_of: 0x98..0xbc,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::drawn_object::set_layout(crate::profile::engines::modulesystem::editor::drawn_object::Layout {
        drawn_unit: 0x8,
        context_buffer: 0x20,
        buffer_nvn: 0xb8,
        actor_components: 0x228,
        model_component: 0x8,
        method_model: 0xe8,
        model_unit: 0x258,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::engine::system::pause_mgr::set_layout(crate::profile::engines::modulesystem::engine::system::pause_mgr::Layout {
        type_count: 0x0,
        types: 0x8,
        things: 0x10,
        thing_bits: 0x18,
        things_size: 0x24,
        told: 0x48,
        type_stride: 0x20,
        type_hash: 0x8,
        type_asked: 0x1c,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::set_layout(crate::profile::engines::modulesystem::editor::Layout {
        slot_count: 0x40,
        slot_array: 0x48,
        slot_stride: 0x60,
        scene_env_obj_mgr: 0x4390,
        resource_sizes: 0x5f0,
        sizes_count: 0x8,
        sizes: 0x10,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::reference_position::set_layout(crate::profile::engines::modulesystem::reference_position::Layout {
        method_reference_positions: 0x90,
        method_set: 0x20,
        method_try_get: 0x38,
        method_set_extra: 0x48,
        method_clear_extra: 0x50,
        player: 0,
        extra: 3,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::engine::actor::actor_mgr::set_layout(crate::profile::engines::modulesystem::engine::actor::actor_mgr::Layout {
        list_node: 0x14,
        state: 0x24,
        state_made: 3,
        pre_actor: 0x370,
        state_awake: 4,
        lists: [0x3c0, 0x3d8, 0x3f0],
        pause_groups: [0x3f4, 0x3f8],
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::engine::framework::sp_step_rate::set_layout(crate::profile::engines::modulesystem::engine::framework::sp_step_rate::Layout {
        type_count: 0x8,
        types: 0x10,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::pre_actor_renderer::set_layout(crate::profile::engines::modulesystem::pre_actor_renderer::Layout {
        pre_actor_slot: 0x28,
        pre_actor_instance_first: 0x30,
        pre_actor_instance_second: 0x38,
        pre_actor_group: 0xac,
        no_group: 0xffff,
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

    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::pre_actor::install(crate::profile::engines::modulesystem::pre_actor::Layout {
        mgr_group_count: 0xa8,
        mgr_groups: 0xb0,
        group_stride: 0x68,
        group_capacity: 0,
        group_pre_actors: 8,
        group_used: 0x10,
        pre_actor_size: 0x100,
        pre_actor_type: 0x18,
        pre_actor_actor: 0x20,
        pre_actor_position: 0x40,
        pre_actor_rotation: 0x4c,
        pre_actor_scale: 0x70,
        pre_actor_hash: 0x88,
        type_name: 0x14,
        actor_position: 0x2b4,
        actor_pre_actor: 0x370,
        actor_method_replace: 41,
        banc_room: 0x140,
        banc_records: 0x148,
        record_stride: 0x2e0,
        record_path: 0x28,
        record_transform: 0x248,
        record_ring: 0x298,
        record_ring_room: 0x2a0,
        record_ring_start: 0x2a4,
        record_ring_count: 0x2a8,
        ring_stride: 0x10,
    });
    #[cfg(nx_native)]
    {
        crate::profile::libs::agl_dev_tools::set_layout(crate::profile::libs::agl_dev_tools::Layout {
            context_size: 0x80,
            depth_test: 0x0,
            depth_write: 0x1,
            cull_face: 0x65,
        });
        crate::profile::libs::agl_dev_tools::set(crate::profile::libs::agl_dev_tools::Addrs {
            graphics_context_new: 0x688a38,
            graphics_context_apply: 0x74d980,
            begin_draw_imm: 0xdd0f6c,
            draw_line_imm: 0xd9a954,
            draw_axis_imm: 0x21eb234,
        });
        crate::profile::libs::gsys_model_scene::install(
            base,
            mem_space,
            crate::profile::libs::gsys_model_scene::Addrs { draw_debug: 0x222570c, viewport_apply: 0x74474c, barrier_targets: 0xc26458 },
        );
        crate::profile::engines::modulesystem::editor::debug_draw::install(
            crate::profile::engines::modulesystem::editor::debug_draw::Addrs { placement_mgr: 0x471f4a8 },
        );
    }
    #[cfg(nx_native)]
    super::editor_hud::install(
        super::editor_hud::Addrs { screens: 0x462cb20, hash: 0x688b3c },
        super::editor_hud::Layout { count: 0x8, array: 0x10, finder: 0x28, method_find: 0x48, visible: 0x170 },
    );
    #[cfg(nx_native)]
    super::npc_names::install(super::npc_names::Addrs { name_of: 0xcfe800 });
    #[cfg(nx_native)]
    super::weather::install(super::weather::Addrs { world: 0x462ada0, set: 0x1e0e7d0, reset: 0x1e0e8e0 });
    #[cfg(nx_native)]
    super::blood_moon::install(base, mem_space, 0x43ebf30, 0x1b57624);
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::reference_position::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::reference_position::Addrs {
            owner: 0x462b058,
            pause: PAUSE,
            kept: 0xb39be4,
            kept_code: [0xb940_8b68, 0xf001_d797, 0xf940_0b73, 0x7100_011f, 0xf941_62f7, 0x5400_034c],
        },
    );
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::engine::module::game_tool_module::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::engine::module::game_tool_module::Addrs { update: 0x28420a0 },
    );
    #[cfg(nx_native)]
    crate::profile::libs::agl_camera_control::set_layout(crate::profile::libs::agl_camera_control::Layout {
        buttons_held: 0x114,
        left_stick: 0x120,
        right_stick: 0x128,
        button_rise: 1 << 0,
        button_sink: 1 << 1,
        button_nearer: 1 << 3,
        button_farther: 1 << 4,
    });
    #[cfg(nx_native)]
    crate::profile::libs::agl_camera_control::install(crate::profile::libs::agl_camera_control::Addrs {
        control: 0x21f4b00,
        drag: 0x21f555c,
        speed: 0x45b8684,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::terrain::terrain_edit_camera::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::terrain::terrain_edit_camera::Addrs {
            manager: 0x462b9f0,
            priority: 0x112714c,
            camera_of: 0x245fd34,
            ask_for: 0x245fb50,
            let_go: 0x245fbdc,
            actor: 0x3787605,
            look_at_camera: 0x45b55a8,
            edited: 0x6aec0c,
            edited_code: [0xb949_4808, 0x3628_00c8, 0x3620_00a8, 0x943e_ff94],
            pause: PAUSE,
            camera: 2,
            view: c"Main_3D_0",
        },
    );
    #[cfg(nx_native)]
    if crate::settings::get().debug.agl_debug_heap {
        crate::profile::libs::agl_debug_camera::install(
            base,
            mem_space,
            crate::profile::libs::agl_debug_camera::Addrs {
                initialize_call: 0xca6d24,
                initialize_call_code: 0x9400_146f, // bl main+0xcabee0
                initialize: 0xcabee0,
                heap_create: 0x8d0944,
                renderer: 0x47157a0,
                change_state: 0x21fdca4,
                asked_fovy: aspect::asked_fovy,
            },
        );
    }
    #[cfg(nx_native)]
    const PAUSE: crate::profile::engines::modulesystem::engine::system::pause_mgr::Addrs =
        crate::profile::engines::modulesystem::engine::system::pause_mgr::Addrs { mgr: 0x47251a8, hash: 0x688b3c, release: 0xf60d28, time_rates: 0x4631410 };
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::pre_actor_renderer::install(crate::profile::engines::modulesystem::pre_actor_renderer::Addrs {
        place_instanced: 0x8b108c,
        drawn_model: 0x853de4,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::placement_mgr::install(base, mem_space, crate::profile::engines::modulesystem::placement_mgr::Addrs {
        mgr: 0x471f4a8,
        add: 0xad9714,
        let_go: 0xadca58,
        free: 0xadb6ec,
        spawn: 0xabb534,
        ask_spawn: 0x124fb20,
        take_out: 0x78cff0,
        show: 0xabe4bc,
        delete_actor: 0x8126f0,
        fill_in_slot: 0x45fd140,
        fill_in: 0x245e8f8,
    });
    #[cfg(nx_native)]
    {
        use crate::profile::engines::modulesystem::ares;
        ares::set_layout(ares::Layout {
            resource_data: 0x8,
            resource_size: 0x10,
            arg_size: 0x68,
            arg_fill: &[(0x8, &[1, 1, 1]), (0x18, &[0, 1, 1, 1, 0, 1, 1, 1, 1])],
            arg_name: 0x10,
            arg_alignment: 0x24,
            arg_heap: 0x60,
        });
        ares::install(ares::Addrs { load: 0x77e3c8, release: 0x77dd18, archive: 0x1130de0, arg_vtable: 0x462c3a8, arg_heap: 0x462ae10 });
        crate::profile::engines::modulesystem::engine::rsdb::actor_table::set_layout(
            crate::profile::engines::modulesystem::engine::rsdb::actor_table::Layout { path: "RSDB/ActorInfo.Product.112.rstbl.byml" },
        );
        crate::profile::libs::gsys::set_layout(crate::profile::libs::gsys::Layout {
            scene_env: 0x238,
            env_unit_count: 0x608,
            env_units: 0x610,
            unit_set_count: 0x4c0,
            unit_sets: 0x4c8,
            set_size: 0x228,
            set_name: 0x8,
            unit_active_set: 0x518,
        });
        crate::profile::libs::agl::set_layout(crate::profile::libs::agl::Layout {
            slot_get_type: 0x38,
            slot_ptr: 0x58,
            slot_size: 0x60,
            next: 0x10,
            name_hash: 0x08,
            obj_param_head: 0x08,
            obj_param_count: 0x18,
            obj_next: 0x20,
            obj_name: 0x28,
            list_obj_head: 0x08,
            list_list_head: 0x18,
            list_next: 0x30,
            list_name: 0x40,
            env_mgr_list: 0x90,
            env_type_list_index: 0x48,
            env_type_info_stride: 0x28,
            env_type_info_icon: 0x18,
        });
        crate::profile::libs::agl_debug_camera::set_layout(crate::profile::libs::agl_debug_camera::Layout {
            arg_heap: 0x0,
            arg_debug_heap: 0x10,
            layer_count: 0x20,
            layers: 0x28,
            flags: 0x200,
            state: 0x4a8,
            control_type: 0x4ac,
            controller: 0x4b0,
            flag_control_types: 1 << 8,
            layer_flags: 0x88,
            layer_debug: 0x1f0,
            flag_print_camera: 1 << 13,
            flag_debug_camera: 1 << 16,
            flag_movable: 1 << 17,
            layer_projection: 0x80,
            debug_camera: 0x98,
            debug_fovy: 0x150,
            debug_aspect: 0x15c,
            projection_aspect: 0xb0,
        });
        crate::profile::libs::sead_archive_res::set_layout(crate::profile::libs::sead_archive_res::Layout {
            get_file: 0x30,
            try_get_file_path: 0x40,
            file_count: 0x38,
        });
    }
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::engine::actor::actor_mgr::install(0x462ab30);
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::main_view::install(base, mem_space, crate::profile::engines::modulesystem::editor::main_view::Addrs {
        pass: 0x96e6fc,
        call: 0x9529fc,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::drawn_object::install(base, mem_space, crate::profile::engines::modulesystem::editor::drawn_object::Addrs {
        model: (0x45bdf40, 0x688c68),
        copies: (0x45c2a90, 0x2a47078),
        model_class: 0x45bd1b8,
    });
    #[cfg(nx_native)]
    crate::profile::engines::modulesystem::editor::picking::install(crate::profile::engines::modulesystem::editor::picking::Addrs {
        mgr: 0x471f4a8,
    });
    #[cfg(nx_native)]
    crate::editor::backend::set(Box::new(crate::profile::engines::modulesystem::editor::ModuleSystemEditor::new(
        crate::profile::engines::modulesystem::editor::Addrs {
            scene_slots: 0x4722c68,
            env_type_info: 0x4714040,
            env_icon_names: 0x45b7178,
            apply_env_set: 0x11828d4,
            placement_mgr: 0x471f4a8,
            banc_module: 0x471f6e0,
            pause: PAUSE,
            resource_mgr: 0x47160d8,
            known_as: crate::profile::games::totk::npc_names::known_as,
            switches: &[
                crate::editor::backend::Switch {
                    label: "HUD",
                    get: super::editor_hud::shown,
                    set: super::editor_hud::show,
                    editing: false,
                },
                crate::editor::backend::Switch {
                    label: "Weather",
                    get: super::weather::own,
                    set: super::weather::set_own,
                    editing: false,
                },
                crate::editor::backend::Switch {
                    label: "Blood moons",
                    get: super::blood_moon::allowed,
                    set: super::blood_moon::allow,
                    editing: false,
                },
            ],
        },
    )));
}

#[cfg(nx_native)]
unsafe fn install_native_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    // 3. --journal-occl-reads (diagnostic): journal every call of the occlusion query read (main+0x10c4d44, which
    // takes its query object in x0) with the state it reads (metal::journal_occl_read). The entry instruction branches
    // to a wrapper in the spare words of an HLE trampoline: the displaced stp, the logger call (x0 saved), back.
    if crate::settings::get().totk.diagnostics.journal_occl_reads {
        const SITE: usize = 0x10c4d44;
        const STP_X29_X30_M40: u32 = 0xa9bc7bfd; // stp x29, x30, [sp, #-0x40]!
        let site = (base + SITE) as *mut u32;
        let tramp =
            mem_space.make_hle_trampoline(crate::hle!(crate::gpu::metal::journal_occl_read(_))) as usize;
        let wrap = tramp + 12; // words 3..7 of the 8-word entry (make_hle_trampoline uses 0..2)
        let b = |from: usize, to: usize, link: bool| -> Option<u32> {
            let d = to as i64 - from as i64;
            (d.abs() < 1 << 27).then(
                || if link { 0x9400_0000 } else { 0x1400_0000 } | ((d >> 2) as u32 & 0x03ff_ffff),
            )
        };
        match (std::ptr::read(site), b(site as usize, wrap, false), b(wrap + 8, tramp, true), b(wrap + 16, site as usize + 4, false)) {
            (STP_X29_X30_M40, Some(to_wrap), Some(call), Some(back)) => {
                let w = wrap as *mut u32;
                std::ptr::write(w, STP_X29_X30_M40);
                std::ptr::write(w.add(1), 0xf81f0fe0); // str x0, [sp, #-16]!
                std::ptr::write(w.add(2), call); // bl <logger trampoline>
                std::ptr::write(w.add(3), 0xf84107e0); // ldr x0, [sp], #16
                std::ptr::write(w.add(4), back); // b site+4
                std::ptr::write(site, to_wrap);
                sys_icache_invalidate(site as *mut libc::c_void, 4);
                println!("[+] Occlusion read journal hook installed at main+{:#x}", SITE);
            }
            (w, ..) => println!("[!] Occlusion read journal hook not installed (main+{:#x} = {:#010x}, or out of branch range)", SITE, w),
        }
    }

    // 4. --log-drawables (RE probe): the render-list loop main+0x12de2a0 calls each entry's
    // drawable through its vtable (entry+0x10, slot 0x60) at main+0x12de360 (`blr x8`, the object in x0). The call
    // branches to a wrapper that saves the argument registers, tells
    // nvn::cmd::note_drawable(object, target, context), restores them and makes the call; draws recorded meanwhile carry the
    // drawable (gfx_cmd note_draw_caller).
    if crate::settings::get().totk.diagnostics.log_drawables {
        const SITE: usize = 0x12de360;
        const BLR_X8: u32 = 0xd63f0100;
        let site = (base + SITE) as *mut u32;
        let tramp =
            mem_space.make_hle_trampoline(crate::hle!(crate::nvn::cmd::note_drawable(_, _, _))) as usize;
        let wrap = mem_space.make_code_block(15) as usize;
        let post = mem_space.make_code_block(8) as usize; // after the call
        let b = |from: usize, to: usize, link: bool| -> Option<u32> {
            let d = to as i64 - from as i64;
            (d.abs() < 1 << 27).then(
                || if link { 0x9400_0000 } else { 0x1400_0000 } | ((d >> 2) as u32 & 0x03ff_ffff),
            )
        };
        match (std::ptr::read(site), b(site as usize, wrap, false), b(wrap + 28, tramp, true), b(wrap + 56, post, false),
               b(post + 20, tramp, true), b(post + 28, site as usize + 4, false)) {
            (BLR_X8, Some(to_wrap), Some(call), Some(back), Some(call2), Some(back2)) => {
                // After the call: note_drawable(0, 0, 0) (no drawable), x0 / x1 kept (the callee's return value).
                let pw = post as *mut u32;
                let pcode: [u32; 8] = [
                    0xa9bf07e0, // stp x0, x1, [sp, #-16]!
                    0xd2800000, // mov x0, #0
                    0xd2800001, // mov x1, #0
                    0xd2800002, // mov x2, #0
                    0xd503201f, // nop
                    call2,      // bl <note_drawable trampoline>
                    0xa8c107e0, // ldp x0, x1, [sp], #16
                    back2,      // b site+4
                ];
                for (k, c) in pcode.iter().enumerate() {
                    std::ptr::write(pw.add(k), *c);
                }
                sys_icache_invalidate(pw as *mut libc::c_void, 32);
                let w = wrap as *mut u32;
                let code: [u32; 15] = [
                    0xa9ba07e0, // stp x0, x1, [sp, #-0x60]!
                    0xa9010fe2, // stp x2, x3, [sp, #0x10]
                    0xa90217e4, // stp x4, x5, [sp, #0x20]
                    0xa9037be8, // stp x8, x30, [sp, #0x30]
                    0xa9041fe6, // stp x6, x7, [sp, #0x40]
                    0xaa0103e2, // mov x2, x1 (the draw context)
                    0xaa0803e1, // mov x1, x8
                    call,       // bl <note_drawable trampoline>
                    0xa9441fe6, // ldp x6, x7, [sp, #0x40]
                    0xa9437be8, // ldp x8, x30, [sp, #0x30]
                    0xa94217e4, // ldp x4, x5, [sp, #0x20]
                    0xa9410fe2, // ldp x2, x3, [sp, #0x10]
                    0xa8c607e0, // ldp x0, x1, [sp], #0x60
                    BLR_X8,     // the original call
                    back,       // b <post>: clear the drawable, then site+4
                ];
                for (k, c) in code.iter().enumerate() {
                    std::ptr::write(w.add(k), *c);
                }
                sys_icache_invalidate(w as *mut libc::c_void, 64);
                std::ptr::write(site, to_wrap);
                sys_icache_invalidate(site as *mut libc::c_void, 4);
                println!("[+] Drawable probe hook installed at main+{:#x}", SITE);
            }
            (w, ..) => println!("[!] Drawable probe hook not installed (main+{:#x} = {:#010x}, or out of branch range)", SITE, w),
        }
    }

    // 5. Text draws (nn::font::RectDrawer)
    let d = &crate::settings::get().totk.diagnostics;
    if d.native_font_draws || d.verify_font_draws {
        font_draw::install(base, mem_space);
    }

    // 6. The model renderer port (main+0x688c68)
    if d.verify_model_draws || d.native_model_draws || d.verify_render_lists || d.native_render_lists {
        model::install(base, mem_space);
    }
}
