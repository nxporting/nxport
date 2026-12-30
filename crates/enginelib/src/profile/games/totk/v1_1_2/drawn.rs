// Model units and what is drawn of them. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    modulesystem::engine::model::drawn_object::install(base, mem_space, modulesystem::engine::model::drawn_object::At {
        drawn_unit: 0x8,
        context_buffer: 0x20,
        buffer_nvn: 0xb8,
        // main+0x6883c0 walks a model's units so: min(+0x10, u16 +0x248) entries of 0x38 bytes from [+0x18].
        actor_model: modulesystem::engine::model::drawn_object::ActorModel {
            components: 0x228,
            component: 0x8,
            method: 0xe8,
            units: modulesystem::engine::model::drawn_object::Units { count: 0x10, cap: 0x248, list: 0x18, stride: 0x38 },
        },
        model: (0x45bdf40, 0x688c68),
        copies: Some((0x45c2a90, 0x2a47078)),
        model_class: 0x45bd1b8,
    });
    // The model unit's vtable (main+0x45bd1b8): its bone and material methods (slots read in their bodies), and the
    // material table of a unit (+0x180: entries of 0x80, each beginning with its resource).
    modulesystem::engine::model::unit::UNIT_AT.give(modulesystem::engine::model::unit::UnitAt {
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
    modulesystem::engine::model::unit::give_callback(mem_space.make_hle_trampoline(crate::hle!(modulesystem::engine::model::unit::callback(_, _))) as usize);
}
