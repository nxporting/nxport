// sead's heap and archives. Where TotK 1.1.2 keeps them.

use crate::profile::libs;

pub(super) fn give() {
    libs::sead::heap::exp_heap::AT.give(libs::sead::heap::exp_heap::At {
        // ExpHeap::create (main+0xeaa448, as the root heap is made); its tryAlloc (main+0xb6971c) rounds to 8.
        create_at: 0xeaa448,
        head: 0x100,
        block_header: 0x20,
        size_granularity: 8,
    });
    libs::sead::resource::archive_res::AT.give(libs::sead::resource::archive_res::At {
        get_file: 0x30,
        try_get_file_path: 0x40,
        file_count: 0x38,
    });
}
