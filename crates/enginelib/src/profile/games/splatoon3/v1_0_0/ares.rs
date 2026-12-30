// Files: their loader, the registry of parameter files and the resource tables. Where Splatoon 3 1.0.0 keeps them.

use crate::profile::engines::modulesystem;
use crate::profile::libs;

pub(super) fn give() {
    // The registry of parameter files (the static at main+0x599aec0, through the pointer at main+0x5790570 that main+0x2937fa8
    // reads it by), its lookup by reference (cuts the name and type with main+0x38a406c, finds or loads with main+0x38a2248),
    // its release; a file's name text is at +0x40 and its content at +0x158 (main+0x38b27d8 formats the path from them, the
    // type from the content's virtual function at +0x60), the parent file's object at +0x10 of the content (main+0x131f254
    // follows it as TotK 1.1.2's main+0xcfab74 does).
    modulesystem::ares::param_registry::AT.give(modulesystem::ares::param_registry::At {
        registry: 0x599aec0,
        by_reference: 0x38a2518,
        release: 0x38a15e8,
        path_of: modulesystem::ares::param_registry::PathOf::Parts { name: 0x40, type_slot: 0x60 },
        content: 0x158,
        parent: 0x10,
        fields: None,
    });
    modulesystem::engine::rsdb::actor_table::AT
        .give(modulesystem::engine::rsdb::actor_table::At { path: "RSDB/ActorInfo.Product.100.rstbl.byml" });
    // The resource system loads as TotK's, with TotK's load argument (as at main+0x1013f6c); a pack is used as an archive
    // after an inline check of its type (main+0x30260a4).
    {
        use crate::profile::engines::modulesystem::ares;
        ares::AT.give(ares::At {
            load: 0x37b2b28,
            release: 0x37b2804,
            archive: ares::Archive::Checked(0x372234c),
            handle_vtable: Some(0x57909e0),
            arg_vtable: 0x5791940,
            heap: 0x57901f8,
            resource_data: 0x8,
            resource_size: 0x10,
            arg_size: 0x68,
            arg_fill: &[(0x8, &[1, 1, 1]), (0x18, &[0, 1, 1, 1, 0, 1, 1, 1, 1])],
            arg_name: 0x10,
            arg_alignment: 0x24,
            arg_heap: 0x60,
            context_vtable: None,
            type_registry: None,
            arg_context: 0x58,
            sizes: None,
        });
        libs::sead::archive_res::AT.give(libs::sead::archive_res::At { get_file: 0x30, try_get_file_path: 0x40, file_count: 0x38 });
    }
}
