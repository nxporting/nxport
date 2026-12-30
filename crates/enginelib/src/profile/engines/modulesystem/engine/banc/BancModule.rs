// BancModule: the module that loads the map files (Banc), with a record of each file it has loaded: the file's path in
// the developers' tree, where it is placed, and the entries it placed.

use crate::profile::engines::modulesystem::scene::{banc_load_mgr::BancLoadMgr, static_compound_body_mgr::StaticCompoundBodyMgr};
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
        let room = read_u32(self.0 + at.room)? as u64;
        let first = read_u64(self.0 + at.records)?;
        Some((0..room).map(move |i| Record(first + i * at.record_stride)))
    }

    // Added methods.

    /// What its records say of the entries placed so far (each record's ring: where it is, its start and count), as one
    /// number: it changes as the loader places an entry or a file goes. None where the records cannot be read whole.
    pub fn placed_stamp(&self) -> Option<u64> {
        let at = AT.get()?;
        let room = read_u32(self.0 + at.room)? as u64;
        let first = read_u64(self.0 + at.records)?;
        let mut stamp = 0xcbf2_9ce4_8422_2325u64;
        for i in 0..room {
            let record = first + i * at.record_stride;
            let words = [read_u64(record + at.ring)?, read_u32(record + at.ring_start)?.into(), read_u32(record + at.ring_count)?.into()];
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
        super::pre_actor::floats(self.0 + AT.get()?.record_transform)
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
        // (Its ring may go with its map file meanwhile: another thread unloads it.)
        (0..count).any(|i| read_u64(ring + (start + i) % room * at.ring_stride) == Some(hash))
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
    let maps = BancLoadMgr::instance().ok_or("the game's BancLoadMgr is not there")?;
    let area = maps.area_at(position).ok_or("the place is outside the map grid")?;
    // An area's actors are in its Dynamic file (scenery in its Static one), which the map module has a record of while it is
    // loaded, in the folder of the field.
    let field = StaticCompoundBodyMgr::instance().and_then(|m| m.field()).ok_or("the game's field is not known")?;
    banc.map_file(&format!("{field}/{area}_Dynamic")).ok_or_else(|| format!("{area}'s Dynamic map file is not loaded"))
}
