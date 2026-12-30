// What is drawn of a model. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    modulesystem::engine::model::drawn_object::install(base, mem_space, modulesystem::engine::model::drawn_object::At {
        drawn_unit: 0x8,
        context_buffer: 0x20,
        buffer_nvn: 0xb8,
        // The model component is [actor+0x208]+8 and its model its method +0xc8 (e.g. main+0x14b56f0); main+0x14b5704 walks
        // the model's units: min(+0x28, u16 +0x288) entries of 0x40 bytes from [+0x30].
        actor_model: modulesystem::engine::model::drawn_object::ActorModel {
            components: 0x208,
            component: 0x8,
            method: 0xc8,
            units: modulesystem::engine::model::drawn_object::Units { count: 0x28, cap: 0x288, list: 0x30, stride: 0x40 },
        },
        model: (0x5727f68, 0x36bf13c),
        copies: None,
        model_class: 0x5727180,
    });
}
