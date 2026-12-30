// Files: their loader, the registry of parameter files and the resource tables. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;

pub(super) unsafe fn install(mem_space: &mut GuestMemorySpace) {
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
    // so), the parent file's object at +0x10 of the content (main+0xcfab74 follows it).
    ares::param_registry::AT.give(ares::param_registry::At { registry: 0x47171f8, by_reference: 0x7a3f24, release: 0x8f797c, path_of: ares::param_registry::PathOf::Function(0x747a98), content: 0x150, parent: 0x10 });
    // An object's read of a document (main+0x229f808) visits its plain fields (+0x90) with the reader main+0x45cd420 and the
    // objects in it (+0x80). The kinds are the accessors' reads of a document (their vtables' +0x20).
    use modulesystem::pp::typed_param::{self, Kind, List};
    typed_param::AT.give(typed_param::At {
        read_slot: 0x20,
        read: 0x229f808,
        reader: 0x45cd420,
        visit_plain: 0x90,
        visit_inner: 0x80,
        name: 0,
        flags: 0x10,
        object: 0x28,
        default: 0x30,
        accessor_value: 0x8,
        kinds: &[
            (0x268566c, Kind::Bool),
            (0x2687850, Kind::S32),
            (0x26891f8, Kind::F32),
            (0x8f8d74, Kind::String),
            (0xf3abcc, Kind::Vec3),
            (0x13d42c8, Kind::Color),
        ],
        objects: List { read: 0x8d5eac, count: 0x8, entries: 0x10 },
        values: List { read: 0x229e14c, count: 0x24, entries: 0x18 },
        read_value_slot: 0x90,
    });
    typed_param::install(mem_space);
    modulesystem::engine::rsdb::actor_table::AT
        .give(modulesystem::engine::rsdb::actor_table::At { path: "RSDB/ActorInfo.Product.112.rstbl.byml" });
}
