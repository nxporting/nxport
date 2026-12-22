// Splatoon 3 1.0.0 (main build id 19FE149D2955756C21EEF824F9C7D966): where it keeps what the engine's code uses.

/// Installs this version's hooks, before the game's code runs.
pub unsafe fn install_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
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
    crate::profile::engines::modulesystem::placement_mgr::RECORD_AT.give(crate::profile::engines::modulesystem::placement_mgr::RecordAt {
        actor_record: 0x348,
        document: 0,
        node: 8,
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
    crate::profile::engines::modulesystem::editor::drawn_object::install(base, mem_space, crate::profile::engines::modulesystem::editor::drawn_object::At {
        drawn_unit: 0x8,
        context_buffer: 0x20,
        buffer_nvn: 0xb8,
        actor_model: crate::profile::engines::modulesystem::editor::drawn_object::ActorModel::Member { part: 0x7f8, unit: 0x2b0 },
        model: (0x5727f68, 0x36bf13c),
        copies: None,
        model_class: 0x5727180,
    });
    crate::profile::engines::modulesystem::editor::picking::install();
    crate::profile::engines::modulesystem::editor::install(crate::profile::engines::modulesystem::editor::Addrs { known_as: |_| None });
    crate::profile::engines::modulesystem::editor::ui::register();
}
