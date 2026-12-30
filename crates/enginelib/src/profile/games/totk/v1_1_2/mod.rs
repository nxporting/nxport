// Profile and hooks for The Legend of Zelda: Tears of the Kingdom v1.1.2.
// NSO Build ID: 9a10ed9435c06733da597d8094d9000ab5d3ee60

// The hook writes code of its own into trampolines: native runtime only.
#[cfg(nx_native)]
pub mod font_draw;
#[cfg(nx_native)]
pub mod model;
#[cfg(nx_native)]
mod occlusion_query;

use crate::profile::VersionProfile;

use super::enhancements::aspect;
use super::enhancements::frame_time::{self, Sites};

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
    #[cfg(nx_runtime)]
    pacing_log: Some(pacing_log),
    #[cfg(not(nx_runtime))]
    pacing_log: None,
    nvn_coverage: Some(nvn_coverage),
};

mod nvn_funcs;

/// Every function start of main, ascending: varint deltas in units of 4 bytes.
static MAIN_FUNCS: &[u8] = include_bytes!("main_funcs.bin");

/// --log-nvn-coverage: the functions of main that issue NVN calls and all function starts of main (nvn::coverage).
fn nvn_coverage() -> Option<(&'static [(u32, u8)], &'static [u8], bool)> {
    let d = &crate::settings::get().totk.diagnostics;
    d.log_nvn_coverage.then_some((&nvn_funcs::NVN_FUNCS[..], MAIN_FUNCS, d.native_render_lists))
}

/// --log-pacing (every 10th call from the pacer): its inputs. The pacer (main+0x8f6670) is called from SITES.input
/// (main+0x8f633c) with its object in the caller's saved x19 (at the caller's frame pointer + 0x38): the measured frame
/// duration in ticks at obj+0x118, the tick frequency (through main+0x462ab50), the state at obj+0x248 (max, min, bias,
/// current interval, lowest allowed, cooldown), and the listeners at state+0x30 that may veto lowering the interval
/// (node {.., next @+8, obj @+0x10}; a delegate at obj+0x28, as main+0x2aea334 calls it: object at +8, member pointer
/// at +0x10, virtual when +0x18 is odd).
#[cfg(nx_runtime)]
unsafe fn pacing_log(interval: i32, fp: usize) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = crate::guest::loader::main_base();
    let caller_fp = *(fp as *const usize);
    if n % 10 != 0 || base == 0 || caller_fp <= 0x1_0000_0000 || *((caller_fp + 8) as *const usize) != base + SITES.input {
        return;
    }
    let obj = *((caller_fp + 0x38) as *const usize);
    let ticks = *((obj + 0x118) as *const i64);
    let freq = **((base + 0x462ab50) as *const *const i64);
    let st = obj + 0x248;
    let (mx, mn, bias, cur) =
        (*(st as *const i32), *((st + 4) as *const i32), *((st + 8) as *const f32), *((st + 0x14) as *const i32));
    let fmt = |f: usize| if f >= base && f < base + 0x5000000 { format!("main+{:#x}", f - base) } else { format!("{:#x}", f) };
    let mut cbs = Vec::new();
    let head = st + 0x30;
    let mut node = *((head + 8) as *const usize);
    while node != head && node > 0x1_0000_0000 && cbs.len() < 8 {
        let obj = *((node + 0x10) as *const usize);
        let f = **((obj + 0x28) as *const *const usize);
        let d = obj + 0x28;
        let (o, mp, adj) = (*((d + 8) as *const usize), *((d + 0x10) as *const usize), *((d + 0x18) as *const isize));
        let this = (o as isize + (adj >> 1)) as usize;
        let target = if adj & 1 != 0 && this > 0x1_0000_0000 { *((*(this as *const usize) + mp) as *const usize) } else { mp };
        cbs.push(format!("{} -> {}", fmt(f), fmt(target)));
        node = *((node + 8) as *const usize);
    }
    println!(
        "[pacing] call {} set {} ticks {} freq {} -> {:.2} vblanks (+bias {:.2}) min {} max {} cur {} lowest-allowed {} cooldown {} listeners {:?}",
        n, interval, ticks, freq, ticks as f64 / freq as f64 * 60.0, bias, mx, mn, cur,
        *((st + 0x18) as *const i32), *((st + 0x20) as *const i32), cbs
    );
}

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
    let base = crate::guest::loader::main_base();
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
    crate::profile::libs::nn_ui2d::layout::AT.give(super::UI2D);
    crate::profile::libs::sead::projection::AT.give(super::SEAD_PROJECTION);
    aspect::install(base, mem_space, &ASPECT_SITES);
    // 2. Game time from real time, and the pacer unlocked; the frame-rate setting caps it while the game runs.
    // Installed whatever the setting, as the aspect hooks.
    frame_time::install(base, mem_space, &SITES);
    // 3. Mouse aiming reads the camera's angles (installed whatever the settings, as above).
    super::enhancements::camera_angles::install(base, mem_space);
    // 4. Placement jobs paced to the present (a scheduling workaround, not a code hook).
    if crate::settings::get().totk.enhancements.placement_after_present {
        crate::horizon::vi::pace_to_present("PlacementMgr");
    }
    #[cfg(nx_native)]
    if crate::guest::exec::aot::native_rewrites() {
        install_native_hooks(base, mem_space);
    }
    // The map editor's addresses. Scene slots: the static the scene setup fills
    // (slot 0 "Master_Field", slot 1 "UI"); EnvObj type info: the table EnvObj::registClass fills; icon names: the
    // table EnvObj::initialize_ tags objects from; env sets: what the scene setup and the environment's reload call to
    // switch a scene's environment; PlacementMgr: what loading a map file spawns its entries through;
    // BancModule: the game's map file loader.
    // The scene's debug drawing (gsys::ModelScene::drawDebug, empty in retail) through agl's DevTools: the map editor's
    // primitive models. PlacementMgr: as for the editor below.
    // What the editor reads of the game is laid out so in this version.
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::editor::main_view::install(base, mem_space, crate::profile::engines::modulesystem::editor::main_view::At {
        context_frame: 0x28,
        frame_scene: 0x1ec0,
        scene_views: 0x8,
        scene_records: 0x10,
        record_depth: 0x420,
        record_viewport: 0x60,
        place_offset: 0x0,
        place_pool: 0x8,
        pass: 0x96e6fc,
        call: 0x9529fc,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::model::drawn_object::install(base, mem_space, crate::profile::engines::modulesystem::engine::model::drawn_object::At {
        drawn_unit: 0x8,
        context_buffer: 0x20,
        buffer_nvn: 0xb8,
        // main+0x6883c0 walks a model's units so: min(+0x10, u16 +0x248) entries of 0x38 bytes from [+0x18].
        actor_model: crate::profile::engines::modulesystem::engine::model::drawn_object::ActorModel {
            components: 0x228,
            component: 0x8,
            method: 0xe8,
            units: crate::profile::engines::modulesystem::engine::model::drawn_object::Units { count: 0x10, cap: 0x248, list: 0x18, stride: 0x38 },
        },
        model: (0x45bdf40, 0x688c68),
        copies: Some((0x45c2a90, 0x2a47078)),
        model_class: 0x45bd1b8,
    });
    // The warp (TotK 1.1.2): entry 0x20 of the system registry, by its getter main+0x12026c0; main+0x198ed5c is what the
    // map screen (main+0x1afe0b0) calls to go to a place.
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::system::warp::AT.give(crate::profile::engines::modulesystem::engine::system::warp::At {
        systems: 0x462add8,
        system_of: 0x12026c0,
        entry: 0x20,
        warp: 0x198ed5c,
    });
    // EventMgr (TotK 1.1.2): the static main+0x47223e8; a request as the sequence node SeqOneShotRequestEvent
    // (main+0x19bafe0) builds it: 0x1b20 bytes, constructor main+0x1047430, its name at +0x1a90 (set by the string copy main+0xb2f164, as the node does), handed to
    // main+0x11ed244 (manager, request), its handles +0x1968 / +0x1950 destroyed by main+0x7611e4.
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::event::event_mgr::AT.give(crate::profile::engines::modulesystem::engine::event::event_mgr::At {
        instance: 0x47223e8,
        request_size: 0x1b20,
        request_init: 0x1047430,
        request: 0x11ed244,
        request_name: 0x1a90,
        string_copy: 0xb2f164,
        request_handles: [0x1968, 0x1950],
        handle_destroy: 0x7611e4,
    });
    // The event table (TotK 1.1.2): the static main+0x4722348 holds it, a tree keyed by the name's hash (nodes: left +0,
    // right +8, record +0xb0, valid +0xbc); EventMgr::request finds an event's setting with main+0xd1e300
    // (table, &name), and the record's vtable slot 0x30 gives its engine::event::EventSettingParam (parsed by
    // main+0x8f8294: name +0, EntryPointName +0x18, FlowchartFileName +0x60, MovieFileName +0x68, TimelineFileName +0x80,
    // EventFileType +0x90, names from the table at main+0x43be1e8, 0 = Flowchart).
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::event::event_setting::AT.give(crate::profile::engines::modulesystem::engine::event::event_setting::At {
        table: 0x4722348,
        root: 0x10,
        left: 0,
        right: 8,
        record: 0xb0,
        valid: 0xbc,
        find: 0xd1e300,
        param_slot: 0x30,
        name: 0,
        entry_point: 0x18,
        flowchart: 0x60,
        movie: 0x68,
        timeline: 0x80,
        file_type: 0x90,
        type_names: 0x43be1e8,
        type_names_at: 0x20,
        flowchart_type: 0,
    });
    // The model unit's vtable (main+0x45bd1b8): its bone and material methods (slots read in their bodies), and the
    // material table of a unit (+0x180: entries of 0x80, each beginning with its resource).
    crate::profile::engines::modulesystem::engine::model::unit::UNIT_AT.give(crate::profile::engines::modulesystem::engine::model::unit::UnitAt {
        bone_count: 0x30,
        bone_name: 0x48,
        bone_parent: 0xa0,
        bone_local: 0x68,
        bone_world: 0x78,
        skeleton: 0x170,
        skeleton_callback_bone: 0x4a,
        skeleton_callback: 0x50,
        callback_target: 0x130,
        callback_object: 0x1e0,
        callback_default: 0x45bd510,
        callback_active: 0x2a3ee08,
        changed: 0x12,
        changed_bit: 0x100,
        callback_flags: 0x354,
        callback_bit: 8,
        material_count: 0xc8,
        material_name: 0xd8,
        material_param_name: 0xe8,
        material_param: 0x150,
        set_material_param: 0x158,
        materials: 0x180,
        material_size: 0x80,
        resource: 0x10,
        params: 0x28,
        descriptors: 0x20,
        descriptor_size: 0x18,
        param_type: 0x12,
        param_float: 12,
    });
    crate::profile::engines::modulesystem::engine::model::unit::give_callback(mem_space.make_hle_trampoline(crate::hle!(crate::profile::engines::modulesystem::engine::model::unit::callback(_, _))) as usize);
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::system::pause_mgr::AT.give(crate::profile::engines::modulesystem::engine::system::pause_mgr::At {
        instance: 0x47251a8,
        hash: 0x688b3c,
        release: 0xf60d28,
        type_count: 0x0,
        types: 0x8,
        things: 0x10,
        things_kind: crate::profile::engines::modulesystem::engine::system::pause_mgr::Things::Table { bits: 0x18 },
        things_size: 0x24,
        told: 0x48,
        type_stops: 0xc,
        stop_words: 2,
        type_asked: 0x1c,
    });
    #[cfg(nx_runtime)]
    // The actor's type name (a C string) and its position (read as floats ~1800 times in main).
    crate::profile::engines::modulesystem::engine::actor::actor::IDENTITY_AT.give(crate::profile::engines::modulesystem::engine::actor::actor::IdentityAt {
        name: 0x218,
        position: 0x2b4,
        // The actor takes its placement into position +0x2b4 and rotation +0x2c0 (vtable slot 41, main+0x2450734).
        rotation: 0x2c0,
    });
    crate::profile::engines::modulesystem::engine::actor::actor::AT.give(crate::profile::engines::modulesystem::engine::actor::actor::At {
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
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::actor::actor_logic::AT.give(crate::profile::engines::modulesystem::engine::actor::actor_logic::At {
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
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::actor::actor_mgr::AT.give(crate::profile::engines::modulesystem::engine::actor::actor_mgr::At {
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
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::actor::actor_mgr::install(base, mem_space);
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::framework::sp_step_rate::AT.give(crate::profile::engines::modulesystem::engine::framework::sp_step_rate::At {
        instance: 0x4631410,
        type_count: 0x8,
        types: 0x10,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::banc::pre_actor_renderer::AT.give(crate::profile::engines::modulesystem::engine::banc::pre_actor_renderer::At {
        pre_actor_slot: 0x28,
        unit_slot: 0x100,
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
        place_instanced: 0x8b108c,
        drawn_model: 0x853de4,
    });
    // The actor takes the placement again at main+0x2450734 (its vtable's 41st method).
    crate::profile::engines::modulesystem::engine::banc::pre_actor::PLACEMENT_AT.give(crate::profile::engines::modulesystem::engine::banc::pre_actor::PlacementAt {
        position: 0x40,
        rotation: 0x4c,
        scale: 0x70,
        actor_pre_actor: 0x370,
        actor_method_replace: 41,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::banc::pre_actor::AT.give(crate::profile::engines::modulesystem::engine::banc::pre_actor::At {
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
        copied: [(0x90, 4), (0xb0, 13), (0xc0, 13), (0xac, 2), (0xf8, 8)],
        static_compound: 0xa8,
        own_bodies: Some((0x9c, 1)),
        // Set from the type at main+0xada014 and main+0xb79f70, refused at main+0x8ad594, cleared at main+0x77b9c0.
        flag_only_drawn: Some(1 << 21),
    });
    crate::profile::engines::modulesystem::engine::module::module_system::MODULES_AT.give(
        crate::profile::engines::modulesystem::engine::module::module_system::ModulesAt {
            instance: 0x4723920,
            count: 0x1f8,
            modules: 0x200,
            name: 0xc8,
            shown_name: 0xd0,
            meta: 0xd8,
            color: 0xf8,
            draw: 0xa8,
            flags: 0x20,
            // Chemistry's drawing (main+0x11fd6f4, main+0x11fd820) tests bit 6; its 2D half does nothing in retail.
            draws: &[(0x42e00b8, 6)],
        },
    );
    crate::profile::engines::modulesystem::engine::module::module_system::install_draws(
        base,
        mem_space,
        0x2aef370,
        crate::profile::libs::gsys::model_scene::is_world_layer,
    );
    // What the systems' own steps ask the pause about: Attention main+0xa57ed0, Perception main+0x191453c, Effect
    // main+0xc232b8 and GameEffect main+0xb8722c, Sound main+0x9b1ad8 and GameSound main+0x125bdfc, GameBalance
    // main+0xbc0934; the chemistry world's main+0xa3a7c0.
    crate::profile::engines::modulesystem::editor::systems::STOPS.give(&[
        (0x42e00b8, c"Custom_Chemical"),
        (0x42e47f0, c"Custom_EffectSystem"),
        (0x42efe98, c"Custom_AttentionSystem"),
        (0x4353a58, c"Custom_GameBalance"),
        (0x4384258, c"Custom_PerceptionCalc"),
        (0x43c33c0, c"Custom_SoundPauseAll"),
        (0x4600ec0, c"Custom_EffectSystem"),
        (0x4609d10, c"Custom_SoundPauseAll"),
    ]);
    {
        use crate::profile::engines::modulesystem::editor::systems::{Field, Kind, Object, Part, Settings, Table, SETTINGS};
        SETTINGS.give(&[
            // Chemistry: main+0x10ad000 copies Chemical/WorldParam into the chemistry world (TotK 1.1.2).
            Settings {
                class: 0x42e00b8,
                object: Object::Module(&[0x40]),
                fields: &[
                    Field { name: 0x376ce8d, at: 0x1e0, kind: Kind::F32, set: None },
                    Field { name: 0x3744b76, at: 0x1e4, kind: Kind::F32, set: None },
                    Field { name: 0x3764fdc, at: 0x1e8, kind: Kind::F32, set: None },
                    Field { name: 0x378dfbb, at: 0x1ec, kind: Kind::F32, set: None },
                    Field { name: 0x378dfce, at: 0x1f0, kind: Kind::F32, set: None },
                    Field { name: 0x3723bf3, at: 0x1f4, kind: Kind::F32, set: None },
                    Field { name: 0x36f13dc, at: 0x1f8, kind: Kind::F32, set: None },
                    Field { name: 0x3712b23, at: 0x1fc, kind: Kind::F32, set: None },
                    Field { name: 0x36d8dfc, at: 0x200, kind: Kind::F32, set: None },
                    Field { name: 0x37551e1, at: 0x204, kind: Kind::F32, set: None },
                ],
                parts: &[],
                tables: &[],
            },
            // Special powers (TotK 1.1.2, class main+0x434b208): Game/SpecialPower/SpecialPowerModuleParam, the parsed struct itself, which the
            // game reads at each use (main+0xac5fc4 and others call the field accessors, e.g. main+0xac90c4): the static at main+0x46aa7d0
            // -> +0x5118 (resource handle) -> +0x150. Value offsets and own-value flag bytes are from its field visitor main+0x12e1620.
            Settings {
                class: 0x434b208,
                object: Object::Static { global: 0x46aa7d0, steps: &[0x5118, 0x150] },
                fields: &[
                        Field { name: 0x379f9b6, at: 0xfc, kind: Kind::F32, set: Some(0x104) },
                        Field { name: 0x376e08d, at: 0xbc, kind: Kind::F32, set: Some(0x10b) },
                        Field { name: 0x379f9e1, at: 0xb0, kind: Kind::F32, set: Some(0x111) },
                        Field { name: 0x37a8552, at: 0xf0, kind: Kind::F32, set: Some(0x114) },
                        Field { name: 0x374de71, at: 0xe4, kind: Kind::F32, set: Some(0x118) },
                        Field { name: 0x36ea3e6, at: 0xf4, kind: Kind::F32, set: Some(0x119) },
                        Field { name: 0x37b893c, at: 0xf8, kind: Kind::F32, set: Some(0x11a) },
                        Field { name: 0x374de89, at: 0x90, kind: Kind::F32, set: Some(0x11b) },
                        Field { name: 0x374dea1, at: 0x98, kind: Kind::F32, set: Some(0x11e) },
                        Field { name: 0x37c8bd2, at: 0x8c, kind: Kind::F32, set: Some(0x11f) },
                        Field { name: 0x375635b, at: 0x34, kind: Kind::F32, set: Some(0x121) },
                        Field { name: 0x37c8bed, at: 0x60, kind: Kind::F32, set: Some(0x123) },
                        Field { name: 0x374debc, at: 0x58, kind: Kind::F32, set: Some(0x124) },
                        Field { name: 0x372cfd3, at: 0x5c, kind: Kind::F32, set: Some(0x125) },
                        Field { name: 0x375e229, at: 0x4c, kind: Kind::F32, set: Some(0x127) },
                        Field { name: 0x37c0dd8, at: 0x50, kind: Kind::F32, set: Some(0x128) },
                        Field { name: 0x36ea402, at: 0x84, kind: Kind::F32, set: Some(0x129) },
                        Field { name: 0x3776370, at: 0x64, kind: Kind::F32, set: Some(0x12a) },
                        Field { name: 0x3745fc8, at: 0x70, kind: Kind::F32, set: Some(0x12c) },
                        Field { name: 0x371c59f, at: 0x44, kind: Kind::F32, set: Some(0x12d) },
                        Field { name: 0x372cff1, at: 0x40, kind: Kind::F32, set: Some(0x12e) },
                        Field { name: 0x36e2514, at: 0x3c, kind: Kind::F32, set: Some(0x12f) },
                        Field { name: 0x37da0e5, at: 0x80, kind: Kind::F32, set: Some(0x130) },
                        Field { name: 0x37b0abf, at: 0x9c, kind: Kind::F32, set: Some(0x131) },
                        Field { name: 0x3745fe4, at: 0xa4, kind: Kind::F32, set: Some(0x133) },
                        Field { name: 0x37b0ada, at: 0x78, kind: Kind::F32, set: Some(0x134) },
                        Field { name: 0x377638f, at: 0x6c, kind: Kind::F32, set: Some(0x135) },
                        Field { name: 0x37c8c06, at: 0x74, kind: Kind::F32, set: Some(0x136) },
                        Field { name: 0x3713cbf, at: 0x68, kind: Kind::F32, set: Some(0x137) },
                        Field { name: 0x3756374, at: 0x38, kind: Kind::F32, set: Some(0x138) },
                ],
                parts: &[],
                tables: &[],
            },
            // Combining (TotK 1.1.2, class main+0x42e2910): Game/Combine/CombineModuleParam, the parsed struct: the module's handle at +0x1df0
            // (main+0xf8fc80), the struct at +0x150. The controller setup main+0x13c7da0 (from main+0x696774 and main+0xf86178) reads these
            // through the field accessors when a combined vehicle's controller is built (Air / Water / Ground / Rope fields), the glider code main+0x1e05a00
            // reads the Wing fields and main+0x140617c SnappingTime. Offsets and flag bytes: its field visitor main+0x13c192c. Fields whose accessors only
            // the visitor and the copy call (AirVclCtrlRollStrength, YUP*, WindResistanceY, LiftWeightRatio, GolemHeadLiftRate, AngularDampingYaw) are not offered.
            Settings {
                class: 0x42e2910,
                object: Object::Module(&[0x1df0, 0x150]),
                fields: &[
                    Field { name: 0x37b7784, at: 0x38, kind: Kind::F32, set: Some(0xd1) },
                    Field { name: 0x373c9b8, at: 0x48, kind: Kind::F32, set: Some(0xd2) },
                    Field { name: 0x37a722c, at: 0x4c, kind: Kind::F32, set: Some(0xd3) },
                    Field { name: 0x37753b5, at: 0x44, kind: Kind::F32, set: Some(0xd4) },
                    Field { name: 0x37d8efb, at: 0x40, kind: Kind::F32, set: Some(0xd5) },
                    Field { name: 0x37753ce, at: 0x34, kind: Kind::F32, set: Some(0xd6) },
                    Field { name: 0x371b3f7, at: 0x30, kind: Kind::F32, set: Some(0xd7) },
                    Field { name: 0x37753e9, at: 0x9c, kind: Kind::F32, set: Some(0xd8) },
                    Field { name: 0x373c9ce, at: 0x98, kind: Kind::F32, set: Some(0xd9) },
                    Field { name: 0x372c194, at: 0xa8, kind: Kind::F32, set: Some(0xda) },
                    Field { name: 0x370aa32, at: 0xac, kind: Kind::F32, set: Some(0xdb) },
                    Field { name: 0x375d089, at: 0xa4, kind: Kind::F32, set: Some(0xdc) },
                    Field { name: 0x371b412, at: 0xa0, kind: Kind::F32, set: Some(0xdd) },
                    Field { name: 0x373c9e8, at: 0x94, kind: Kind::F32, set: Some(0xde) },
                    Field { name: 0x3723cb8, at: 0x90, kind: Kind::F32, set: Some(0xdf) },
                    Field { name: 0x374cbf5, at: 0x64, kind: Kind::F32, set: Some(0xe0) },
                    Field { name: 0x373ca05, at: 0x60, kind: Kind::F32, set: Some(0xe1) },
                    Field { name: 0x37650d0, at: 0x70, kind: Kind::F32, set: Some(0xe2) },
                    Field { name: 0x379635a, at: 0x74, kind: Kind::F32, set: Some(0xe3) },
                    Field { name: 0x376cf7f, at: 0x6c, kind: Kind::F32, set: Some(0xe4) },
                    Field { name: 0x379e91f, at: 0x68, kind: Kind::F32, set: Some(0xe5) },
                    Field { name: 0x3723cd5, at: 0x5c, kind: Kind::F32, set: Some(0xe6) },
                    Field { name: 0x37a7243, at: 0x58, kind: Kind::F32, set: Some(0xe7) },
                    Field { name: 0x373ca20, at: 0x80, kind: Kind::F32, set: Some(0xe8) },
                    Field { name: 0x37d04ef, at: 0x7c, kind: Kind::F32, set: Some(0xe9) },
                    Field { name: 0x37552c6, at: 0x84, kind: Kind::F32, set: Some(0xea) },
                    Field { name: 0x36f149c, at: 0x88, kind: Kind::F32, set: Some(0xeb) },
                    Field { name: 0x37b779c, at: 0xbc, kind: Kind::F32, set: Some(0xec) },
                    Field { name: 0x370aa4b, at: 0xb8, kind: Kind::F32, set: Some(0xed) },
                    Field { name: 0x37d8f14, at: 0xb4, kind: Kind::F32, set: Some(0xee) },
                    Field { name: 0x36f14b8, at: 0xc0, kind: Kind::F32, set: Some(0xef) },
                    Field { name: 0x377d576, at: 0xc4, kind: Kind::F32, set: Some(0xf0) },
                    Field { name: 0x376cf9b, at: 0x8c, kind: Kind::S32, set: Some(0xf7) },
                ],
                parts: &[],
                tables: &[],
            },
            // Game balance (TotK 1.1.2, class main+0x4353a58): the parsed battle parameter struct, the static main+0x46abf50 -> +0x150
            // (main+0xbc443c); main+0xbc1474 reads FramesConsiderNotAttackedRecent through main+0xbc46d0 at each call. Offsets and flag
            // byte from its field visitor main+0x17a0490.
            Settings {
                class: 0x4353a58,
                object: Object::Static { global: 0x46abf50, steps: &[0x150] },
                fields: &[Field { name: 0x377e581, at: 0x58, kind: Kind::F32, set: Some(0x6b) }],
                parts: &[],
                tables: &[],
            },
            // Game effects (TotK 1.1.2, class main+0x42e47f0): System/GameEffect/EffectModuleParam/Default, the parsed struct at
            // [[static main+0x4696cd8]+0x9de8]+0x150, which the cloud colouring main+0xb8d8f4 reads each time it runs. Offsets and flag
            // bytes from the field visitors main+0x13d479c (the struct), main+0x13d4110 (a cloud entry), main+0x13d45a8 (a weather).
            Settings {
                class: 0x42e47f0,
                object: Object::Static { global: 0x4696cd8, steps: &[0x9de8, 0x150] },
                // The areas main+0xd88ecc tests the player's position against (accessors main+0xd8a28c, 0xd8a334, 0xd8a2e0, 0x10b5624, 0xb75ba0).
                fields: &[
                    Field { name: 0x37a72de, at: 0xbc, kind: Kind::Vec3, set: Some(0xf1) },
                    Field { name: 0x370aa82, at: 0xcc, kind: Kind::F32, set: Some(0xf2) },
                    Field { name: 0x376cfc8, at: 0xc8, kind: Kind::F32, set: Some(0xf3) },
                    Field { name: 0x37d0536, at: 0x98, kind: Kind::Vec3, set: Some(0xf5) },
                    Field { name: 0x370aa9f, at: 0xa8, kind: Kind::F32, set: Some(0xf6) },
                    Field { name: 0x37b77c4, at: 0xa4, kind: Kind::F32, set: Some(0xf7) },
                    Field { name: 0x3744c3f, at: 0xe0, kind: Kind::F32, set: Some(0xfa) },
                ],
                parts: &[
                    Part {
                        title: 0x378e099,
                        at: 0x58,
                        pointer: true,
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x64) },
                            Field { name: 0x374cc5c, at: 0x30, kind: Kind::Color, set: Some(0x65) },
                            Field { name: 0x3796384, at: 0x54, kind: Kind::Color, set: Some(0x66) },
                            Field { name: 0x3796390, at: 0x44, kind: Kind::Color, set: Some(0x67) },
                        ],
                    },
                    Part {
                        title: 0x3712bd4,
                        at: 0x90,
                        pointer: true,
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x6c) },
                            Field { name: 0x371b451, at: 0x30, kind: Kind::Color, set: Some(0x6d) },
                            Field { name: 0x3785a2e, at: 0x5c, kind: Kind::Color, set: Some(0x6e) },
                            Field { name: 0x37650ed, at: 0x48, kind: Kind::Color, set: Some(0x6f) },
                            Field { name: 0x37a72b1, at: 0x58, kind: Kind::F32, set: Some(0x70) },
                            Field { name: 0x36e1245, at: 0x44, kind: Kind::F32, set: Some(0x71) },
                        ],
                    },
                    Part {
                        title: 0x37a72c2,
                        at: 0x88,
                        pointer: true,
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x6c) },
                            Field { name: 0x371b451, at: 0x30, kind: Kind::Color, set: Some(0x6d) },
                            Field { name: 0x3785a2e, at: 0x5c, kind: Kind::Color, set: Some(0x6e) },
                            Field { name: 0x37650ed, at: 0x48, kind: Kind::Color, set: Some(0x6f) },
                            Field { name: 0x37a72b1, at: 0x58, kind: Kind::F32, set: Some(0x70) },
                            Field { name: 0x36e1245, at: 0x44, kind: Kind::F32, set: Some(0x71) },
                        ],
                    },
                ],
                tables: &[
                    Table {
                        title: Some(0x377542f),
                        at: 0x60,
                        count: 8,
                        array: 0x10,
                        stride: 8,
                        indirect: true,
                        label: None,
                        row: "Hour",
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x64) },
                            Field { name: 0x374cc5c, at: 0x30, kind: Kind::Color, set: Some(0x65) },
                            Field { name: 0x3796384, at: 0x54, kind: Kind::Color, set: Some(0x66) },
                            Field { name: 0x3796390, at: 0x44, kind: Kind::Color, set: Some(0x67) },
                        ],
                        live: &[],
                    },
                    Table {
                        title: Some(0x379639d),
                        at: 0x30,
                        count: 0x24,
                        array: 0x18,
                        stride: 16,
                        indirect: false,
                        label: None,
                        row: "Hour",
                        fields: &[Field { name: 0x379639d, at: 0, kind: Kind::Color, set: None }],
                        live: &[],
                    },
                ],
            },
            // Game balance, battle tension (TotK 1.1.2, class main+0x4353a58): GameBalance/BattleInfoMgrParam/BattleInfoMgrParam_Default, the parsed
            // struct at [[[static main+0x46abf48]+0x4500]+0x150] (main+0x158e39c reaches the manager at module+0x4500; its first word is the file's handle,
            // set by main+0x115be3c). Read each time by main+0xbc30a0 (tension coefficients, enemy distance) through the accessors of the visitor
            // main+0x179f33c. LifeGaugeLimitDistance has no reader besides the visitor and the copy, and the four *Dist fields main+0x158e240 reads
            // are not at this struct's offsets, so they are not offered.
            Settings {
                class: 0x4353a58,
                object: Object::Static { global: 0x46abf48, steps: &[0x4500, 0x150] },
                fields: &[
                    Field { name: 0x376e20a, at: 0x6c, kind: Kind::F32, set: Some(0x78) },
                    Field { name: 0x378f429, at: 0x74, kind: Kind::F32, set: Some(0x79) },
                    Field { name: 0x377e56d, at: 0x68, kind: Kind::F32, set: Some(0x7a) },
                ],
                parts: &[],
                tables: &[],
            },
            // Effect (TotK 1.1.2, class main+0x4600ec0): the limiter groups of Effect/Setting/EffectLimiterGroupList, which main+0xe07040
            // puts into the effect system ([module+0xd8], list at +0x64ea8: count, array of 0x70-byte records, name pointer first).
            // main+0xd0bd74 tests +0x38 < +0x34 (EmitLimit), main+0x228fff8 +0x38 < +0x30 (FadeLimit), when an effect is emitted.
            Settings {
                class: 0x4600ec0,
                object: Object::Module(&[0xd8]),
                fields: &[],
                parts: &[],
                tables: &[Table {
                    title: None,
                    at: 0x64ea8,
                    count: 0,
                    array: 8,
                    stride: 0x70,
                    indirect: false,
                    label: Some(0),
                    row: "Group",
                    fields: &[
                        Field { name: 0x3752b39, at: 0x34, kind: Kind::S32, set: None },
                        Field { name: 0x372187e, at: 0x30, kind: Kind::S32, set: None },
                    ],
                    live: &[("Running now", 0x38)],
                }],
            },
        ]);
    }
    crate::profile::engines::modulesystem::engine::component::english_names::ENGLISH.give(&[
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
    #[cfg(nx_runtime)]
    crate::profile::libs::hknp::compound_shape::AT.give(crate::profile::libs::hknp::compound_shape::At {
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
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::static_compound::AT.give(crate::profile::libs::phive::static_compound::At {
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
        // The section loader's records (its getter main+0x11af654, as main+0x703b98 gets the map system; main+0x99b634 walks 16 in each of two banks, 0x48 bytes apiece): the handle on the
        // file's resource at +0x8 (its unit at +0x10), the set at +0x30; the unit's path string (main+0x77e3c8 names the
        // file by it) at +0x2d8.
        systems: 0x462add8,
        section_owner_of: 0x11af654,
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
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::system::AT.give(crate::profile::libs::phive::system::At {
        instance: 0x462ac90,
        config: 0x18,
        dynamics_framework: 0xc8,
        worlds: 0xc0,
        hknp_world: 0xe0,
        filter: Some(0x28),
    });
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::config::AT.give(crate::profile::libs::phive::config::At {
        entity_names: 0x310,
        entity_colors: 0x450,
        sensor_names: 0x330,
        sensor_colors: 0x460,
        sub_entity: Some((0x320, 0x480)),
        nav_mesh_materials: Some((0x3d0, 0x4c0)),
        // CostScaleTable is read there by the pathfinding (main+0x8501bc in TotK 1.1.2).
        nav_mesh_characters: Some(crate::profile::libs::phive::config::NavMeshCharacters { names: 0x3e0, colors: 0x4b0, cost_scales: 0x410 }),
    });
    // hknpBody and hkGeometry members from the game's own reflection data.
    #[cfg(nx_runtime)]
    // A step (main+0xb07a78) gives the world's signal (world+0x800) before anything else it does with the world.
    crate::profile::libs::hknp::world::install(base, mem_space, 0xb07bb4, 0x1cdef0);
    crate::profile::libs::hknp::world::AT.give(crate::profile::libs::hknp::world::At {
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
        ray: Some(crate::profile::libs::hknp::world::RayAt {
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
    #[cfg(nx_runtime)]
    crate::profile::libs::phive::rigid_body::AT.give(crate::profile::libs::phive::rigid_body::At {
        filter_info_holder: [0x140, 0x148],
        filter_info: 0x8,
        actor: Some((0x110, 0x8)),
    });
    #[cfg(nx_runtime)]
    crate::profile::libs::hknp::shape::AT.give(crate::profile::libs::hknp::shape::At {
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
    crate::profile::libs::hknp::mesh_shape_build::AT.give(crate::profile::libs::hknp::mesh_shape_build::At {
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
    #[cfg(nx_runtime)]
    // As main+0x112e238 gets it; its slots as its update main+0x104e2a8 walks them (TotK 1.1.2).
    crate::profile::libs::phive::nav_mesh_mgr::AT.give(crate::profile::libs::phive::nav_mesh_mgr::At {
        systems: 0x462add8,
        registry_of: 0xcec860,
        registry_count: 0x50,
        registry_entries: 0x58,
        entry: 8,
        files: 0x4c8,
        slots: 0x18,
        tile_slots: 10,
        slot_size: 0x78,
        slot_mesh: 0x8,
        mesh_instance: 0x10,
    });
    #[cfg(nx_runtime)]
    crate::profile::libs::hkai::world::AT.give(crate::profile::libs::hkai::world::At {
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
    #[cfg(nx_runtime)]
    crate::profile::libs::hkai::silhouette::AT.give(crate::profile::libs::hkai::silhouette::At {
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
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::banc::bcett::STORAGE.give(crate::profile::engines::modulesystem::engine::banc::bcett::Storage::Loose);
    crate::profile::engines::modulesystem::engine::banc::banc_module::AT.give(crate::profile::engines::modulesystem::engine::banc::banc_module::At {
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
    });
    #[cfg(nx_runtime)]
    {
        crate::profile::libs::agl::utl::dev_tools::AT.give(crate::profile::libs::agl::utl::dev_tools::At {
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
        crate::profile::libs::agl::utl::dev_tools::CONTROLLER.give(crate::profile::libs::agl::utl::dev_tools::Controller {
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
        crate::profile::libs::gsys::model_scene::install(
            base,
            mem_space,
            crate::profile::libs::gsys::model_scene::At {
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
                render_buffer_area: None,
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
        crate::profile::libs::gsys::model_scene::LAYER_AT.give(crate::profile::libs::gsys::model_scene::LayerAt {
                world_layer: "Main_3D_0",
                camera_matrix: 0x8,
                camera_position: 0x38,
                projection_matrix: 0xc,
            });
        crate::profile::engines::modulesystem::editor::debug_draw::install();
        // DevTools::drawCapsule (main+0x13ac858): agl's program "draw_capsule" and how it is drawn.
        crate::profile::libs::agl::utl::dev_tools::CAPSULE.give(crate::profile::libs::agl::utl::dev_tools::Capsule {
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
        crate::profile::libs::agl::gpu_mem_block::AT.give(crate::profile::libs::agl::gpu_mem_block::At {
            size: 0x40,
            ctor: crate::profile::libs::agl::gpu_mem_block::Ctor::Call(0xc84a50),
            alloc: crate::profile::libs::agl::gpu_mem_block::Alloc::Args(0x74ac2c),
            dtor: 0x10ce6cc,
            alignment: 8,
            addr: crate::profile::libs::agl::gpu_mem_block::Addr::Call { addr: 0xcade40, byte_offset: 0xcade88 },
            pool: 0x10,
            pool_memory: 0x100,
            // main+0x74ad68 takes an allocation's pool size over the allocator's and rounds it to pages; main+0xcb2b40
            // allocates the pool's object, main+0xcb240c the heap's.
            page: 0x1000,
            pool_object: 0x180,
            heap_pools: 0x90,
            pool_size: None,
        });
        crate::profile::libs::sead::exp_heap::AT.give(crate::profile::libs::sead::exp_heap::At {
            // ExpHeap::create (main+0xeaa448, as the root heap is made); its tryAlloc (main+0xb6971c) rounds to 8.
            create_at: 0xeaa448,
            head: 0x100,
            block_header: 0x20,
            size_granularity: 8,
        });
        crate::profile::libs::agl::vertex_buffer::AT.give(crate::profile::libs::agl::vertex_buffer::At {
            size: 0x120,
            ctor: 0xc84044,
            set_up_buffer: 0xc83650,
            dtor: 0x13f1a10,
            nvn_buffer: 0x8,
            buffer_size: 0x118,
        });
        crate::profile::libs::agl::index_stream::AT.give(crate::profile::libs::agl::index_stream::At {
            size: 0x60,
            ctor: crate::profile::libs::agl::index_stream::Ctor::Call(0xc84a70),
            set_up_stream: 0xff2c28,
            draw: crate::profile::libs::agl::index_stream::Draw::Call(0x966e70),
            dtor: 0x13f1960,
            format: 0x8,
            primitive: 0xc,
        });
        // Phive's draw-shape thread (main+0x2341bd8) builds at level of detail 1.
        crate::profile::engines::modulesystem::engine::physics::physics_draw::install(
            crate::profile::engines::modulesystem::engine::physics::physics_draw::At {
                level_of_detail: 1,
                // By PhiveConfig's LayerEntityCollection, SubLayerEntityCollection and LayerSensorCollection: what an attack
                // layer hits in LayerSensorFilterTable is a target.
                roles: {
                    use crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind;
                    &[
                        (Kind::Helper, crate::profile::libs::phive::config::Layers::SubEntity, &["AirWall"]),
                        (Kind::Character, crate::profile::libs::phive::config::Layers::Entity, &["Player", "Friendly", "Character", "HugeCharacter", "RiddenRaumiGolem"]),
                        (
                            Kind::Target,
                            crate::profile::libs::phive::config::Layers::Sensor,
                            &["Object", "SmallObject", "Player", "Enemy", "EnemyZonau", "NPC", "Friendly", "Animal", "TgtHitAll", "Tree"],
                        ),
                        (
                            Kind::Attack,
                            crate::profile::libs::phive::config::Layers::Sensor,
                            &["PlayerAttack", "EnemyAttack", "EnemyZonauAttack", "NPCAttack", "FriendlyAttack", "AttackAll"],
                        ),
                        (
                            Kind::Area,
                            crate::profile::libs::phive::config::Layers::Sensor,
                            &["InDoor", "StaticGeneralArea", "GeneralArea", "ForbidAutoPlacementArea", "Miasma", "Fluid", "Tar"],
                        ),
                        (Kind::Chemical, crate::profile::libs::phive::config::Layers::Sensor, &["ChemicalObject", "ChemicalElement", "SpecialChemical"]),
                        (Kind::Perception, crate::profile::libs::phive::config::Layers::Sensor, &["PerceptionSensor", "PerceptionEmitter"]),
                    ]
                },
            },
        );
        #[cfg(nx_native)]
        crate::profile::engines::modulesystem::editor::depths_light::LIGHT.give(crate::profile::engines::modulesystem::editor::depths_light::DepthsLight {
            shown: model::lit_areas_shown,
            set: model::show_lit_areas,
        });
        // A face's material as the pathfinding query reads it (main+0x1b85ba0): the top bits, up to the last material.
        crate::profile::engines::modulesystem::engine::physics::navmesh_draw::install(
            crate::profile::engines::modulesystem::engine::physics::navmesh_draw::At { material_shift: 26, material_max: 0x18 },
        );
    }
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::ui::hud_switch::install(crate::profile::engines::modulesystem::engine::ui::hud_switch::At {
        count: 0x8,
        array: 0x10,
        finder: 0x28,
        method_find: 0x48,
        visible: 0x170,
        screens: 0x462cb20,
        hash: 0x688b3c,
        names: HUD_SCREENS,
    });
    #[cfg(nx_runtime)]
    super::npc_names::install(super::npc_names::At { name_of: 0xcfe800 });
    #[cfg(nx_runtime)]
    super::wm::module::AT.give(super::wm::module::At { instance: 0x462ada0, set_weather: 0x1e0e7d0, reset_weather: 0x1e0e8e0 });
    #[cfg(nx_runtime)]
    super::wm::weather::install();
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::terrain::tile_tree::AT.give(crate::profile::engines::modulesystem::terrain::tile_tree::At {
        owner: 0x462bef8,
        tree: 0x9cf8,
        active: 0x9d00,
        child_offsets: 0x4632768,
        root: 0x8,
        origin_x: 0x18,
        origin_z: 0x1c,
        extent: 0x20,
        scale: 0x24,
        shift_x: 0x2c,
        shift_z: 0x34,
        low: 0x38,
        high: 0x3c,
        types_count: 0x78,
        types: 0x80,
        node_parent: 0x18,
        node_children: 0x20,
        node_mask: 0xc,
        node_entries: 0x10,
        node_level: 0,
        node_level_mask: 0xf,
        node_path: 0x8,
        type_object: 0x40,
        entry_resource: 0x8,
        entry_state: 0x12,
        entry_ready: 6,
        entry_changed_byte: 1,
        entry_changed: 0x10,
        materials: 0x70,
        materials_count: 0x57c,
        materials_table: 0x580,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::terrain::height_map_resource::AT.give(crate::profile::engines::modulesystem::terrain::height_map_resource::At {
        clone_slot: 5,
        copy_size: 0x100,
        offsets_slot: 10,
        decode_slot: 13,
        encode_slot: 14,
        range_get_slot: 20,
        range_set_slot: 21,
        header_side: 2,
        header_border: 4,
        level_offsets: 0x80,
        texture_offsets: 0x44,
        info_low: 0x20,
        info_high: 0x24,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::terrain::material_map_resource::AT.give(crate::profile::engines::modulesystem::terrain::material_map_resource::At {
        vtable: 0x45f78d8,
        decode_slot: 13,
        encode_slot: 14,
        header_side: 2,
        header_border: 4,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::terrain::image_resource::AT.give(crate::profile::engines::modulesystem::terrain::image_resource::At {
        views: 0x4b8,
        view_size: 0x20,
        view_memory: 0x8,
        view_pitch: 0x10,
        view_stride: 0x12,
        view_width: 0x14,
        view_inner: 0x18,
        view_border: 0x1c,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::terrain::normal_map::AT.give(crate::profile::engines::modulesystem::terrain::normal_map::At {
        vtable: 0x45f7998,
        manager_global: 0x462bc08,
        manager_member: 0x88,
        schedule: 0xafe3e4,
        request_record: 0x28,
        request_tree: 0x30,
        request_node: 0x38,
        request_type: 0x40,
        entry_loaded: 2,
        cache: 0x1bd0,
        buckets: 256,
        bucket_size: 0x18,
        bucket_head: 8,
        bucket_offset: 0x14,
        record_magic: 0x5445_5241,
        record_tree: 0x88,
        record_node: 0x90,
        record_type: 0x98,
        record_flags: 0x14,
        record_rendered: 0xc0,
        record_link: 0xb8,
    });
    #[cfg(nx_runtime)]
    super::wm::blood_moon::install(base, mem_space, 0x43ebf30, 0x1b57624, 0x10aba58);
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::actor::reference_position::AT.give(crate::profile::engines::modulesystem::engine::actor::reference_position::At {
        owner: 0x462b058,
        method_reference_positions: 0x90,
        method_set: 0x20,
        method_try_get: 0x38,
        method_set_extra: 0x48,
        method_clear_extra: 0x50,
    });
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::actor::load_around::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::engine::actor::load_around::At { kept: 0xb39be4, kept_code: [0xb940_8b68, 0xf001_d797, 0xf940_0b73, 0x7100_011f, 0xf941_62f7, 0x5400_034c],
            // The per-frame distribution of the focus actor's place (the section loader's centre, the nav mesh manager's, ...).
            focus: 0xb3955c,
            focus_code: 0x910a_d2ba,
        },
    );
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::module::game_tool_module::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::engine::module::game_tool_module::At { update: 0x28420a0 },
    );
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::terrain::terrain_edit_camera::install(
        base,
        mem_space,
        crate::profile::engines::modulesystem::terrain::terrain_edit_camera::At {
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
            camera_fovy: aspect::camera_fovy,
            fit_camera: aspect::fit_camera,
            manager: 0x462b9f0,
            priority: 0x112714c,
            camera_of: 0x245fd34,
            ask_for: 0x245fb50,
            let_go: 0x245fbdc,
            actor: 0x3787605,
            look_at_camera: 0x45b55a8,
            edited: 0x6aec0c,
            edited_code: [0xb949_4808, 0x3628_00c8, 0x3620_00a8, 0x943e_ff94],
            camera: 2,
            view: c"Main_3D_0",
        },
    );
    #[cfg(nx_runtime)]
    if crate::settings::get().debug.agl_debug_heap {
        crate::profile::libs::agl::lyr::renderer::install(
            base,
            mem_space,
            crate::profile::libs::agl::lyr::renderer::At {
                debug_heap: crate::profile::libs::agl::lyr::renderer::DebugHeap::InitArg {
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
                projection_aspect: 0xb0,
                heap_create: 0x8d0944,
                renderer: 0x47157a0,
                change_state: 0x21fdca4,
                asked_fovy: aspect::asked_fovy,
            },
        );
    }
    // ActorRenderingProxy: static main+0x46bcfb0; groups (one per actor name) at +0x2a8, their count s32 at +0x2a0;
    // a group's records at +0x38 (pointers), their count s32 at +0x30; a record's PreActor at +0x38 and model at +0x40. The
    // game walks them so in the AI nodes of main+0x157e68c (found by PreActor = actor+0x370).
    #[cfg(nx_runtime)]
    {
        use crate::profile::games::totk::scene::actor_rendering_proxy::{self, ActorRenderingProxy};
        actor_rendering_proxy::AT.give(actor_rendering_proxy::At {
            instance: 0x46bcfb0,
            group_count: 0x2a0,
            groups: 0x2a8,
            group_records_count: 0x30,
            group_records: 0x38,
            record_pre_actor: 0x38,
            record_model: 0x40,
        });
        crate::profile::engines::modulesystem::editor::picking::PROXIES
            .give(|| ActorRenderingProxy::instance().map_or_else(Vec::new, |p| p.drawn()));
    }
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
    // Blackboard: the first component of [actor+0x228], its table at +0x10 (as the area renderer main+0x1581730 reads it).
    crate::profile::engines::modulesystem::engine::component::blackboard::AT.give(
        crate::profile::engines::modulesystem::engine::component::blackboard::At {
            components: 0x228,
            table: 0x10,
            hash: 0x688b3c,
            find_s32: 0x10308c4,
        },
    );
    // An actor's components, as main+0x6d0b1c goes through them; a component names itself by its method +0xc8.
    crate::profile::engines::modulesystem::engine::component::AT.give(crate::profile::engines::modulesystem::engine::component::At {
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
        crate::profile::engines::modulesystem::engine::actor::actor_link::AT.give(crate::profile::engines::modulesystem::engine::actor::actor_link::At {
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
    crate::profile::games::totk::component::equipment_user::AT.give(crate::profile::games::totk::component::equipment_user::At { components: 0x228, component: 0x230, vtable: 0x43287b0, links: 0x20, link_count: 21, link_size: 0x18 });
    crate::profile::engines::modulesystem::engine::component::component_view::GAME_VIEWERS.give(&crate::profile::games::totk::component::equipment_user::VIEWERS);
    // GameDataMgr: static main+0x471e6b8 (GOT main+0x462b038); its Bool setter queues (main+0xac1434), the getter
    // main+0x11aefa8 reads; names hash with main+0x688b3c. DebugParam.IsRequestedResetGimmick is read by the Main sequence's
    // selector (main+0x1087d6c) each frame in play, which runs ResetGimmickImpl and clears it after (test save, Hateno:
    // the ResetGimmick pause held about 140 frames, then the flag read false).
    crate::profile::engines::modulesystem::gmd::game_data_mgr::AT.give(crate::profile::engines::modulesystem::gmd::game_data_mgr::At { instance: 0x471e6b8, hash: 0x688b3c, set_bool: 0xac1434, get_bool: 0x11aefa8 });
    crate::profile::engines::modulesystem::editor::reset::RESET.give(crate::profile::engines::modulesystem::gmd::game_data_mgr::reset_gimmick);
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::engine::banc::placement_mgr::AT.give(crate::profile::engines::modulesystem::engine::banc::placement_mgr::At {
        instance: 0x471f4a8,
        add: 0xad9714,
        let_go: Some(0xadca58),
        free: 0xadb6ec,
        spawn: 0xabb534,
        ask_spawn: crate::profile::engines::modulesystem::engine::banc::placement_mgr::AskSpawn::Call(0x124fb20),
        take_out: crate::profile::engines::modulesystem::engine::banc::placement_mgr::TakeOut::Call(0x78cff0),
        show: 0xabe4bc,
        group_count: 0xa8,
        groups: 0xb0,
        group_stride: 0x68,
        group_capacity: 0,
        group_pre_actors: 8,
        no_group: 0xffff_ffff,
    });
    #[cfg(nx_runtime)]
    // The map grid at +0xed00 of the map system (main+0xab2860's object; main+0xab32b8 maps places to areas "%c-%c" with
    // it): entry 6 of the system registry that [[main+0x462add8]] owns, as main+0x703b98 gets it.
    crate::profile::engines::modulesystem::engine::banc::banc_module::MAP_GRID.give(crate::profile::engines::modulesystem::engine::banc::banc_module::MapGrid {
        systems: 0x462add8,
        system_of: 0x703b98,
        grid: 0xed00,
    });
    crate::profile::engines::modulesystem::engine::banc::live_edits::install(
        base,
        mem_space,
        0x45fd140,
        crate::profile::engines::modulesystem::engine::banc::live_edits::At {
            delegate_entry: 0x18,
            delegate_placed: 0x20,
            entry_position: 0x0,
            entry_rotation: 0xc,
            entry_scale: 0x18,
            entry_hash: 0x38,
            fill_in: 0x245e8f8,
            // The map loader's delegate (main+0xb78cbc) and the entry record of main+0xb7d014; main+0x245e8f8 reads them.
            new: Some(crate::profile::engines::modulesystem::engine::banc::live_edits::NewAt {
                vtable: 0x45fd140,
                delegate_size: 0x30,
                delegate_next: 0x8,
                entry_size: 0x80,
                entry_name: 0x30,
                entry_dynamic: 0x50,
                entry_phive: 0x60,
                entry_read_well: 0x75,
            }),
        },
    );
    #[cfg(nx_runtime)]
    {
        use crate::profile::engines::modulesystem::ares;
        ares::AT.give(ares::At {
            load: 0x77e3c8,
            release: 0x77dd18,
            archive: ares::Archive::Cast(0x1130de0),
            handle_vtable: None,
            arg_vtable: 0x462c3a8,
            heap: 0x462ae10,
            resource_data: 0x8,
            resource_size: 0x10,
            arg_size: 0x68,
            arg_fill: &[(0x8, &[1, 1, 1]), (0x18, &[0, 1, 1, 1, 0, 1, 1, 1, 1])],
            arg_name: 0x10,
            arg_alignment: 0x24,
            arg_heap: 0x60,
            context_vtable: Some(0x46066f0),
            type_registry: Some(0x462b210),
            arg_context: 0x58,
            sizes: Some(ares::SizesAt { resource_system: 0x47160d8, resource_sizes: 0x5f0, count: 0x8, entries: 0x10 }),
        });
        // The registry of parameter files (main+0x47171f8), its lookup by reference (cuts the name and type, as at main+0x8739bc),
        // its release, and the path formatter (main+0x747a98 over main+0x77e02c); a file's content is at +0x150 (main+0x245548c reads it
        // so), the parent file's object at +0x10 of the content (main+0xcfab74 follows it). The content's read of a document
        // (main+0x229f808) visits its plain fields (+0x90) with the reader main+0x45cd420 and the objects in it (+0x80).
        ares::param_registry::AT.give(ares::param_registry::At { registry: 0x47171f8, by_reference: 0x7a3f24, release: 0x8f797c, path_of: ares::param_registry::PathOf::Function(0x747a98), content: 0x150, parent: 0x10, fields: Some(ares::param_registry::Fields { read_slot: 0x20, read: 0x229f808, reader: 0x45cd420, visit_plain: 0x90, visit_inner: 0x80, name: 0, flags: 0x10, inner: 0x28 }) });
        ares::param_registry::install(mem_space);
        crate::profile::engines::modulesystem::engine::rsdb::actor_table::AT
            .give(crate::profile::engines::modulesystem::engine::rsdb::actor_table::At { path: "RSDB/ActorInfo.Product.112.rstbl.byml" });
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
        env_type_info: 0x4714040,
        env_icon_names: 0x45b7178,
    });
    // agl::env::EnvObjMgr::applyResource_ and the call that applies a newly switched env set.
    #[cfg(nx_runtime)]
    crate::profile::libs::agl::utl::parameter::install_env_apply(base, mem_space, crate::profile::libs::agl::utl::parameter::EnvApply { function: 0xf0b2e8, site: 0xf0aee8 });
    #[cfg(nx_runtime)]
    crate::profile::libs::sead::archive_res::AT.give(crate::profile::libs::sead::archive_res::At {
            get_file: 0x30,
            try_get_file_path: 0x40,
            file_count: 0x38,
    });
    }
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::editor::picking::install();
    #[cfg(nx_runtime)]
    crate::profile::engines::modulesystem::editor::install(
        crate::profile::engines::modulesystem::editor::Addrs { known_as: crate::profile::games::totk::npc_names::known_as },
    );
    #[cfg(any(target_os = "macos", target_os = "ios", windows))]
    crate::profile::engines::modulesystem::editor::ui::register();
}

#[cfg(nx_native)]
unsafe fn install_native_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    // 3. --journal-occl-reads (diagnostic): journal every call of the occlusion query read (main+0x10c4d44, which
    // takes its query object in x0) with the state it reads (occlusion_query::journal_read). The entry instruction branches
    // to a wrapper in the spare words of an HLE trampoline: the displaced stp, the logger call (x0 saved), back.
    if crate::settings::get().totk.diagnostics.journal_occl_reads {
        const SITE: usize = 0x10c4d44;
        const STP_X29_X30_M40: u32 = 0xa9bc7bfd; // stp x29, x30, [sp, #-0x40]!
        let site = (base + SITE) as *mut u32;
        let tramp =
            mem_space.make_hle_trampoline(crate::hle!(occlusion_query::journal_read(_))) as usize;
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

    // The map mask's lit-area view (the editor's)
    model::install_lit_areas(base, mem_space);

    // 6. The model renderer port (main+0x688c68)
    if d.verify_model_draws || d.native_model_draws || d.verify_render_lists || d.native_render_lists {
        model::install(base, mem_space);
    }
}

/// The HUD's screens, as the game's scripts name them (Sequence/SetVisibleHUD, CloseHUD).
#[cfg(nx_runtime)]
const HUD_SCREENS: &[&std::ffi::CStr] = &[
    c"AppMap_00",
    c"AttentionBalloon_00",
    c"AttentionLockOn_00",
    c"BalloonMessage_00",
    c"BossLife_00",
    c"CameraPointer_00",
    c"Challenge_00",
    c"CtrlGuide_00",
    c"DoCommand_00",
    c"EnemyInfo_00",
    c"GetWindow_00",
    c"HorseGauge_00",
    c"InstantTips_00",
    c"InstantTipsWithPict_00",
    c"Location_00",
    c"NumDisplay_00",
    c"NumDisplaySecond_00",
    c"PickUp_00",
    c"PlacementShopInfo_00",
    c"Pointer_00",
    c"ReverseRecorderGauge_00",
    c"SimpleInfo_00",
    c"PlayerStatus_00",
    c"PlayerStatus3D_00",
    c"EnvironmentInfo_00",
    c"ActionGuide_00",
    c"AttachTargetSelectCommand_00",
    c"Timer_00",
];

