// agl and gsys: the scene's drawing, buffers and environment parameters. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::libs;
use crate::profile::games::totk::enhancements::aspect;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    libs::agl::utility::dev_tools::AT.give(libs::agl::utility::dev_tools::At {
        context_size: 0x80,
        depth_test: 0x0,
        depth_write: 0x1,
        cull_face: 0x65,
        graphics_context_new: 0x688a38,
        graphics_context_apply: 0x74d980,
        begin_draw_imm: 0xdd0f6c,
        draw_line_imm: 0xd9a954,
        draw_axis_imm: 0x21eb234,
    });
    libs::agl::utility::dev_tools::CONTROLLER.give(libs::agl::utility::dev_tools::Controller {
        buttons_held: 0x114,
        left_stick: 0x120,
        right_stick: 0x128,
        button_rise: 1 << 0,
        button_sink: 1 << 1,
        button_nearer: 1 << 3,
        button_farther: 1 << 4,
        control: Some(0x21f4b00),
        drag: Some(0x21f555c),
        move_camera: None,
        speed: Some(0x45b8684),
    });
    libs::gsys::model_scene::install(
        base,
        mem_space,
        libs::gsys::model_scene::At {
            scene_env: 0x238,
            env_unit_count: 0x608,
            env_units: 0x610,
            unit_set_count: 0x4c0,
            unit_sets: 0x4c8,
            set_size: 0x228,
            set_name: 0x8,
            unit_active_set: 0x518,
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
            draw_debug: Some(0x222570c),
            step_delegate: None,
            viewport_apply: 0x74474c,
            barrier_targets: 0xc26458,
            scene_slots: 0x4722c68,
            slot_count: 0x40,
            slot_array: 0x48,
            slot_stride: 0x60,
            scene_env_obj_mgr: 0x4390,
            apply_env_set: 0x11828d4,
        },
    );
    libs::gsys::model_scene::LAYER_AT.give(libs::gsys::model_scene::LayerAt {
            world_layer: "Main_3D_0",
            camera_matrix: 0x8,
            camera_position: 0x38,
            projection_matrix: 0xc,
        });
    // DevTools::drawCapsule (main+0x13ac858): agl's program "draw_capsule" and how it is drawn.
    libs::agl::utility::dev_tools::CAPSULE.give(libs::agl::utility::dev_tools::Capsule {
        programs: 0x4634e40,
        program_array: 0x10,
        program_count: 0x8,
        program: 0x1f0,
        apply: 0x7ef4b8,
        primitive_shape: 0x46323a0,
        attrib_state: 0x8a4,
        stream_state: 0x8e8,
        set_matrix44: 0xa55704,
        set_vector4: 0x97973c,
        set_float: 0xe99f20,
        set_line_width: 0x21f45fc,
        graphics_driver: 0x462bbf0,
        mul_matrix34: 0x9f3524,
        mul_matrix44_34: 0xe99e94,
        bind_vertex_attrib_state: 0x4613be0,
        bind_vertex_stream_state: 0x4613be8,
        bind_vertex_buffer: 0x4613c30,
        buffer_get_address: 0x4613b68,
        command_buffer: 0xb8,
    });
    // As Phive's draw shapes (main+0x23144a0, main+0x2314c0c) make theirs.
    libs::agl::common::gpu_mem_block::AT.give(libs::agl::common::gpu_mem_block::At {
        size: 0x40,
        ctor: libs::agl::common::gpu_mem_block::Ctor::Call(0xc84a50),
        alloc: libs::agl::common::gpu_mem_block::Alloc::Args(0x74ac2c),
        dtor: 0x10ce6cc,
        alignment: 8,
        addr: libs::agl::common::gpu_mem_block::Addr::Call { addr: 0xcade40, byte_offset: 0xcade88 },
        pool: 0x10,
        pool_memory: 0x100,
        // main+0x74ad68 takes an allocation's pool size over the allocator's and rounds it to pages; main+0xcb2b40
        // allocates the pool's object, main+0xcb240c the heap's.
        page: 0x1000,
        pool_object: 0x180,
        heap_pools: 0x90,
        pool_size: None,
    });
    libs::agl::common::vertex_buffer::AT.give(libs::agl::common::vertex_buffer::At {
        size: 0x120,
        ctor: 0xc84044,
        set_up_buffer: 0xc83650,
        dtor: 0x13f1a10,
        nvn_buffer: 0x8,
        buffer_size: 0x118,
    });
    libs::agl::common::index_stream::AT.give(libs::agl::common::index_stream::At {
        size: 0x60,
        ctor: libs::agl::common::index_stream::Ctor::Call(0xc84a70),
        set_up_stream: 0xff2c28,
        draw: libs::agl::common::index_stream::Draw::Call(0x966e70),
        dtor: 0x13f1960,
        format: 0x8,
        primitive: 0xc,
    });
    if crate::settings::get().debug.agl_debug_heap {
        libs::agl::layer::renderer::install(
            base,
            mem_space,
            libs::agl::layer::renderer::At {
                debug_heap: libs::agl::layer::renderer::DebugHeap::InitArg {
                    call: 0xca6d24,
                    call_code: 0x9400_146f, // bl main+0xcabee0
                    initialize: 0xcabee0,
                    arg_heap: 0x0,
                    arg_debug_heap: 0x10,
                },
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
                heap_create: 0x8d0944,
                renderer: 0x47157a0,
                change_state: 0x21fdca4,
                asked_fovy: aspect::asked_fovy,
            },
        );
    }
    libs::agl::utility::parameter::AT.give(libs::agl::utility::parameter::At {
        slot_get_type: 0x38,
        slot_ptr: 0x58,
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
    });
    libs::agl::environment::env_obj_mgr::AT.give(libs::agl::environment::env_obj_mgr::At {
        list: 0x90,
        type_list_index: 0x48,
        type_info_stride: 0x28,
        type_info_icon: 0x18,
        type_info: 0x4714040,
        icon_names: 0x45b7178,
    });
    // agl::env::EnvObjMgr::applyResource_ and the call that applies a newly switched env set.
    libs::agl::environment::env_obj_mgr::install_env_apply(base, mem_space, libs::agl::environment::env_obj_mgr::EnvApply { function: 0xf0b2e8, site: 0xf0aee8 });
}
