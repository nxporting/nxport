// The world manager: weather, the blood moon. Where TotK 1.1.2 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::games::totk;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    totk::wm::module::AT.give(totk::wm::module::At { instance: 0x462ada0, set_weather: 0x1e0e7d0, reset_weather: 0x1e0e8e0 });
    totk::wm::weather::install();
    totk::wm::blood_moon::install(base, mem_space, 0x43ebf30, 0x1b57624, 0x10aba58);
}
