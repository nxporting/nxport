// Events and their settings. Where TotK 1.1.2 keeps them.

use crate::profile::engines::modulesystem;

pub(super) fn give() {
    // EventMgr (TotK 1.1.2): the static main+0x47223e8; a request as the sequence node SeqOneShotRequestEvent
    // (main+0x19bafe0) builds it: 0x1b20 bytes, constructor main+0x1047430, its name at +0x1a90 (set by the string copy main+0xb2f164, as the node does), handed to
    // main+0x11ed244 (manager, request), its handles +0x1968 / +0x1950 destroyed by main+0x7611e4.
    modulesystem::engine::event::event_mgr::AT.give(modulesystem::engine::event::event_mgr::At {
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
    modulesystem::engine::event::event_setting::AT.give(modulesystem::engine::event::event_setting::At {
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
}
