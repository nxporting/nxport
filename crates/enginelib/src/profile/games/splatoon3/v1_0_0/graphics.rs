// agl and gsys: the scene's drawing, buffers and environment parameters. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::libs;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    // agl::utl parameter layout (as TotK 1.1.2's and open-ead agl's, no SEAD_DEBUG members) and agl::env's tables:
    // EnvObjMgr's IParameterList at +0x90 (ModelScene's ctor sets a vtable there), EnvObj::registClass's type table
    // main+0x5997c48 (stride 0x28, icon index +0x18), the icon names main+0x57226d0.
    libs::agl::utl::parameter::AT.give(libs::agl::utl::parameter::At {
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
    libs::agl::utl::parameter::install_env_apply(base, mem_space, libs::agl::utl::parameter::EnvApply { function: 0x35d20bc, site: 0x371ef20 });
    // gsys (scene slots, a scene's environment and its env sets, render contexts), found in the code: as TotK 1.1.2's
    // with Splatoon 3's member offsets. info_layer /
    // info_camera follow the uniform +0x10 against Splatoon 2's agl::lyr::RenderInfo (not seen read here).
    libs::gsys::model_scene::install(
        base,
        mem_space,
        libs::gsys::model_scene::At {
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
            step_delegate: Some(libs::gsys::model_scene::StepDelegate {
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
    // gsys::Model: world matrix +0x238, dirty +0x280, requests +0x281 (bit 2: update), update kind +0x283 (2: world
    // matrices), as the inlined requestUpdate writes them (main+0x10fb200; taken up by Model::updateRequestDraw_
    // main+0x366e914 even while DebugPause holds the scenes, which stops Custom_GSys).
    libs::gsys::model_scene::MODEL_AT.give(libs::gsys::model_scene::ModelAt { matrix: 0x238, dirty: 0x280, requests: 0x281, update_request: 4, update: 0x283, update_world: 2 });
    // agl's DevTools and sead::GraphicsContext as TotK 1.1.2's (the same constructor and apply; beginDrawImm takes agl's
    // draw_imm program at index 58 of its shader table, TotK's 60); the editor's debug drawing into the world layer "Main".
    libs::agl::utl::dev_tools::AT.give(libs::agl::utl::dev_tools::At {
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
    libs::gsys::model_scene::LAYER_AT.give(libs::gsys::model_scene::LayerAt {
        world_layer: "Main",
        camera_matrix: 0x8,
        camera_position: 0x38,
        projection_matrix: 0xc,
    });
    // DevTools::drawPointLight (main+0x35ef8b4): agl's program "dev_util" and how it is drawn (PrimitiveShape's
    // vertex attribute 6, a position and a normal; the line width as drawLineImm sets it).
    libs::agl::utl::dev_tools::DEV_UTIL.give(libs::agl::utl::dev_tools::DevUtil {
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
    libs::agl::gpu_mem_block::AT.give(libs::agl::gpu_mem_block::At {
        size: 0x38,
        ctor: libs::agl::gpu_mem_block::Ctor::Inline { vtable: 0x5721728 },
        alloc: libs::agl::gpu_mem_block::Alloc::Sized(0x358fabc),
        dtor: 0x358f614,
        alignment: 8,
        addr: libs::agl::gpu_mem_block::Addr::Inline { memory: 0x8, pool_heap: 0x20, heap_base: 0x10, pool_id: 0x10c },
        pool: 0x18,
        pool_memory: 0x100,
        page: 0x1000,
        pool_object: 0x270,
        heap_pools: 0x78,
        pool_size: Some(libs::agl::gpu_mem_block::PoolSize { manager: 0x59979a8, default_size: 0x58 }),
    });
    libs::agl::vertex_buffer::AT.give(libs::agl::vertex_buffer::At {
        size: 0x120,
        ctor: 0x35b8a38,
        set_up_buffer: 0x35b8c9c,
        dtor: 0x35b8ad8,
        nvn_buffer: 0x8,
        buffer_size: 0x118,
    });
    // Its constructor and draw are inlined (PrimitiveShape main+0x3602c8c, drawPointLight).
    libs::agl::index_stream::AT.give(libs::agl::index_stream::At {
        size: 0x60,
        ctor: libs::agl::index_stream::Ctor::Inline { vtable: 0x5721f50, format: 1, primitive: 4 },
        set_up_stream: 0x35a7eb8,
        draw: libs::agl::index_stream::Draw::Elements {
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
    if crate::settings::get().debug.agl_debug_heap {
        libs::agl::lyr::renderer::install(
            base,
            mem_space,
            libs::agl::lyr::renderer::At {
                // Retail lacks agl's debug resources (its shader holder would load them with a debug heap): only the
                // layers' initialization sees one, which gives them their debug cameras.
                debug_heap: libs::agl::lyr::renderer::DebugHeap::LayerScoped {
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
    libs::agl::utl::dev_tools::CONTROLLER.give(libs::agl::utl::dev_tools::Controller {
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
}
