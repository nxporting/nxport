// Systems of TotK 1.1.2 that copy their parameter file into an object of their own when they start. Added: they take it again
// when the game has read the file again.

use crate::guest::memory::{read_cstr, read_u32, read_u64, write_f32, write_u32, read_f32};
use crate::profile::engines::modulesystem::ares::param_registry;
use crate::profile::engines::modulesystem::editor::systems::{Counts, COUNTS};
use crate::profile::engines::modulesystem::engine::module::module_system::ModuleSystem;
use crate::profile::given::in_main;

/// The references the game opens the files by (main+0x10acac4, main+0xe07040).
pub const CHEMICAL_WORLD: &str = "?Chemical/WorldParam/Default.game__chm__WorldParam.bgyml";
pub const EFFECT_LIMITER: &str = "?Effect/Setting/EffectLimiterGroupList/Default.engine__effect__EffectLimiterGroupList.bgyml";

/// The classes of the two systems' modules.
const CHEMISTRY: usize = 0x42e00b8;
const EFFECT: usize = 0x4600ec0;

/// The parsed object in a file's object.
const CONTENT: u64 = 0x150;

pub fn install() {
    param_registry::TAKEN.give(|path, file| {
        let Some(content) = read_u64(file + CONTENT).filter(|&c| c != 0) else { return };
        if path == &CHEMICAL_WORLD[1..] {
            chemical_world(content);
        } else if path == &EFFECT_LIMITER[1..] {
            effect_limiter(content);
        }
    });
    COUNTS.give(&[Counts { class: EFFECT, label: "Running now", read: running }]);
}

fn module(class: usize) -> Option<u64> {
    ModuleSystem::instance()?.modules().into_iter().find(|m| m.class() == Some(class)).map(|m| m.0)
}

/// The numbers main+0x10ad000 copies into the chemistry world, by the accessor it reads each through and their places there.
/// The files it names (each made into objects there) come with the next load.
fn chemical_world(content: u64) {
    const COPIED: [(usize, u64); 10] = [
        (0x10ad4f0, 0x1e0),
        (0x10ad5a8, 0x1e4),
        (0x10ad5fc, 0x1e8),
        (0x10ad650, 0x1ec),
        (0x10ad6a4, 0x1f0),
        (0x10ad6f8, 0x1f4),
        (0x10ad74c, 0x1f8),
        (0x10ad7a0, 0x1fc),
        (0x10ad8f0, 0x204),
        (0x10ad89c, 0x200),
    ];
    let Some(world) = module(CHEMISTRY).and_then(|m| read_u64(m + 0x40)).filter(|&w| w != 0) else { return };
    for (accessor, at) in COPIED {
        // SAFETY: the game's accessor of the parsed file, which returns the address of the value.
        if let Some(v) = read_f32(unsafe { crate::guest::call(in_main(accessor) as usize, &[content]) }) {
            write_f32(world + at, v);
        }
    }
}

/// The effect system's limiter groups: (count, the first), each `GROUP` bytes.
fn groups(module: u64) -> Option<(u32, u64)> {
    let list = read_u64(module + 0xd8).filter(|&s| s != 0)? + 0x64ea8;
    Some((read_u32(list)?, read_u64(list + 8).filter(|&g| g != 0)?))
}
const GROUP: u64 = 0x70;

/// The limits main+0xe07040 gives each group. A group has room (its +0x50) for the greater of those it was made with: a limit
/// past that comes with the next load.
fn effect_limiter(content: u64) {
    let Some((count, first)) = module(EFFECT).and_then(groups) else { return };
    // SAFETY: the game's accessors of the parsed file: its list, and an entry's two limits, each by address.
    let get = |accessor: usize, of: u64| unsafe { crate::guest::call(in_main(accessor) as usize, &[of]) };
    let list = get(0xe0724c, content);
    let (Some(entries), Some(array)) = (read_u32(list + 8), read_u64(list + 0x10)) else { return };
    for i in 0..count.min(entries) as u64 {
        let (Some(entry), group) = (read_u64(array + 8 * i).filter(|&e| e != 0), first + GROUP * i) else { continue };
        let Some(room) = read_u32(group + 0x50) else { continue };
        for (accessor, at) in [(0xe07338, 0x30), (0xe0738c, 0x34)] {
            if let Some(limit) = read_u32(get(accessor, entry)).filter(|&l| l <= room) {
                write_u32(group + at, limit);
            }
        }
    }
}

/// How many effects of each group there are.
fn running(module: u64) -> Vec<(String, u32)> {
    let Some((count, first)) = groups(module) else { return Vec::new() };
    let one = |g: u64| Some((read_cstr(read_u64(g)?, 96)?, read_u32(g + 0x38)?));
    (0..count as u64).filter_map(|i| one(first + GROUP * i)).collect()
}
