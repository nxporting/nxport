// BancModule: the module that loads the map files (Banc), with a record of each file it has loaded: the file's path in
// the developers' tree, where it is placed, and the entries it placed.

use crate::guest::memory::{read_cstr, read_u32, read_u64};
use crate::profile::given::{in_main, Given};

/// A map file (a RomFS path) and where it is placed: a 3x4 matrix, by rows, which the places in the file are relative to
/// (identity for most).
#[derive(Clone)]
pub struct PlacedFile {
    pub file: String,
    pub placed: [f32; 12],
}

/// The game's BancModule.
#[derive(Clone, Copy)]
pub struct BancModule(pub u64);

/// A record of a map file it loaded.
#[derive(Clone, Copy)]
struct Record(u64);

impl BancModule {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.instance)).filter(|&m| m != 0).map(Self)
    }

    // Members.

    fn records(&self) -> Option<impl Iterator<Item = Record>> {
        let at = AT.get()?;
        let room = read_u32(self.0 + at.room)?.min(4096) as u64;
        let first = read_u64(self.0 + at.records)?;
        Some((0..room).map(move |i| Record(first + i * at.record_stride)))
    }

    // Added methods.

    /// What its records say of the entries placed so far (each record's ring: where it is, its start and count), as one
    /// number: it changes as the loader places an entry or a file goes. None where the records cannot be read whole.
    pub fn placed_stamp(&self) -> Option<u64> {
        let at = AT.get()?;
        let room = read_u32(self.0 + at.room)?.min(4096) as u64;
        let first = read_u64(self.0 + at.records)?;
        // The array is the game's, live while it holds the module: checked once, then read as the game reads it.
        if !crate::guest::memory::readable(first, room * at.record_stride) {
            return None;
        }
        let mut stamp = 0xcbf2_9ce4_8422_2325u64;
        for i in 0..room {
            let record = first + i * at.record_stride;
            // SAFETY: inside the array checked above.
            let words = unsafe {
                [
                    crate::guest::memory::load::<u64>(record + at.ring),
                    crate::guest::memory::load::<u32>(record + at.ring_start) as u64,
                    crate::guest::memory::load::<u32>(record + at.ring_count) as u64,
                ]
            };
            for w in words {
                stamp = (stamp ^ w).wrapping_mul(0x100_0000_01b3);
            }
        }
        Some(stamp)
    }

    /// The loaded map file that has the entry `hash`.
    pub fn map_entry(&self, hash: u64) -> Option<PlacedFile> {
        let record = self.records()?.find(|r| r.has_entry(hash))?;
        let name = record.path()?;
        let name = name.strip_prefix("Work/Banc/Scene/")?.strip_suffix(".json")?;
        Some(PlacedFile { file: format!("Banc/{name}.byml"), placed: record.placed()? })
    }

    /// The map file the module has loaded as `name` ("MainField/I-7_Dynamic"), by its record of the file.
    pub fn map_file(&self, name: &str) -> Option<PlacedFile> {
        let wanted = format!("Work/Banc/Scene/{name}.bcett.json");
        let record = self.records()?.find(|r| r.path().as_deref() == Some(wanted.as_str()))?;
        Some(PlacedFile { file: format!("Banc/{name}.bcett.byml"), placed: record.placed()? })
    }

    /// The group of the map file `file` (a RomFS path) in the PlacementMgr, while its entries are placed.
    pub fn group_of(&self, file: &str) -> Option<u32> {
        let wanted = format!("Work/{}", file.strip_suffix(".byml")?.replacen("Banc/", "Banc/Scene/", 1)) + ".json";
        self.records()?.find(|r| r.path().as_deref() == Some(wanted.as_str()))?.group()
    }

    /// Whether the entries of the file of `group` are all placed (so what is added takes no room from them).
    pub fn placed_all(&self, group: u32) -> bool {
        self.records().is_some_and(|mut r| r.any(|r| r.group() == Some(group)))
    }
}

impl Record {
    /// Its file's group in the PlacementMgr, once all its entries are placed.
    fn group(&self) -> Option<u32> {
        let at = AT.get()?.group.as_ref()?;
        let state = read_u32(self.0 + at.state)? & at.state_bits;
        read_u32(self.0 + at.group).filter(|&g| g != at.no_group && state == 0)
    }

    /// The file's path in the developers' tree ("Work/Banc/Scene/....json").
    fn path(&self) -> Option<String> {
        read_cstr(read_u64(self.0 + AT.get()?.record_path)?, 256)
    }

    /// Where the file is placed: a 3x4 matrix, by rows.
    fn placed(&self) -> Option<[f32; 12]> {
        let at = self.0 + AT.get()?.record_transform;
        // The record may go with its map file meanwhile (another thread unloads it).
        if !crate::profile::readable(at as usize, 48) {
            return None;
        }
        // SAFETY: readable just now.
        Some(unsafe { (at as *const [f32; 12]).read_unaligned() })
    }

    /// Whether the entry `hash` is among those it placed (a ring of (hash, index)).
    fn has_entry(&self, hash: u64) -> bool {
        let Some(at) = AT.get() else { return false };
        let (Some(room), Some(count)) = (read_u32(self.0 + at.ring_room), read_u32(self.0 + at.ring_count)) else { return false };
        let (Some(ring), Some(start)) = (read_u64(self.0 + at.ring), read_u32(self.0 + at.ring_start)) else { return false };
        let (room, count, start) = (room as u64, count as u64, start as u64);
        if count == 0 || count > room || start >= room || room > 0x1_0000 {
            return false;
        }
        // The record may go with its map file meanwhile (another thread unloads it): its ring is checked once, then read as
        // the game reads it.
        if !crate::profile::readable(ring as usize, (room * at.ring_stride) as usize) {
            return false;
        }
        // SAFETY: inside the ring, readable just now.
        (0..count).any(|i| unsafe { crate::guest::memory::load::<u64>(ring + (start + i) % room * at.ring_stride) } == hash)
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub instance: usize,
    /// Its records of the map files it loaded: room, array.
    pub room: u64,
    pub records: u64,
    pub record_stride: u64,
    pub record_path: u64,
    pub record_transform: u64,
    pub ring: u64,
    pub ring_room: u64,
    pub ring_start: u64,
    pub ring_count: u64,
    pub ring_stride: u64,
    /// Where a record has its file's group, if known.
    pub group: Option<GroupAt>,
}

pub struct GroupAt {
    /// The group's number; `no_group` before the file has one.
    pub group: u64,
    pub no_group: u32,
    /// What is being done with the file (these bits; 0: nothing, its entries are placed).
    pub state: u64,
    pub state_bits: u32,
}

pub static AT: Given<At> = Given::new();

/// The map file the entry `hash` is in, where it is loaded.
pub fn map_entry(hash: u64) -> Option<PlacedFile> {
    BancModule::instance()?.map_entry(hash)
}

/// The map file a new entry at `position` goes to: the Dynamic file of the map grid area it is in, as the map module has it loaded.
pub fn map_file_near(position: [f32; 3]) -> Result<PlacedFile, String> {
    let Some(banc) = BancModule::instance() else {
        return Err("no map file is loaded".to_string());
    };
    let new = MAP_GRID.get().ok_or("the map grid is not known for this version")?;
    let system = crate::profile::engines::modulesystem::engine::system::system_registry::system(new.system).ok_or("the game's map system is not there")?;
    let area = area_at(system + new.grid, position).ok_or("the place is outside the map grid")?;
    // The map system names its field (the folder of its map files); actors are in an area's Dynamic file (scenery in its
    // Static one), which the map module has a record of while it is loaded.
    let field = crate::profile::libs::phive::static_compound::field().ok_or("the map system's field is not known")?;
    banc.map_file(&format!("{field}/{area}_Dynamic")).ok_or_else(|| format!("{area}'s Dynamic map file is not loaded"))
}

/// The map grid's area containing `position`, named as the game names it ("H-4": column from 'A', row from '1'), from
/// the grid at `grid`: origin x / z, cell size x / z, cell count x / z (i32 each), as the map system maps places
/// to the areas it loads (TotK 1.1.2 main+0xab32b8 does it inline while it loads, unloads or queries the areas around a
/// place, at half-cell resolution, so there is no function of the game's that returns the name).
fn area_at(grid: u64, position: [f32; 3]) -> Option<String> {
    let at = |i: u64| crate::guest::memory::read_u32(grid + 4 * i).map(|v| v as i32);
    let (ox, oz, sx, sz, nx, nz) = (at(0)?, at(1)?, at(2)?, at(3)?, at(4)?, at(5)?);
    if sx <= 0 || sz <= 0 {
        return None;
    }
    let cx = ((position[0] - ox as f32) / sx as f32).floor() as i32;
    let cz = ((position[2] - oz as f32) / sz as f32).floor() as i32;
    ((0..nx).contains(&cx) && (0..nz).contains(&cz)).then(|| format!("{}-{}", (b'A' + cx as u8) as char, (b'1' + cz as u8) as char))
}

/// Where a version keeps the map grid (main + offset).
pub struct MapGrid {
    /// The map system's number in the system registry.
    pub system: u64,
    /// The map grid in the map system: origin x / z, cell size x / z, cell count x / z (i32 each).
    pub grid: u64,
}

pub static MAP_GRID: Given<MapGrid> = Given::new();
