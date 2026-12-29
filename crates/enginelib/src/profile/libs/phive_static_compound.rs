// Static compound sets: the collision of a loaded .bphsc file (one per map section), whose entries are map entries'
// collision as instances in Havok compound shapes. A map entry names its own by a handle (set id, entry). The file is a
// resource of its own, which the set is made from and keeps. The binary does not name these classes.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::{in_main, Given};
use crate::profile::libs::hknp_compound_shape::HknpCompoundShape;
use crate::profile::libs::phive_system::PhiveSystem;

/// A handle with no entry.
const NONE: u64 = u64::MAX;

/// How many body groups a set has (a list of each).
const GROUPS: u64 = 0x40;

/// A static compound set.
#[derive(Clone, Copy, PartialEq)]
pub struct StaticCompoundSet(pub u64);

impl StaticCompoundSet {
    /// The set a map entry's handle names, and the entry's index in it.
    pub fn of(handle: u64) -> Option<(Self, u64)> {
        (handle != NONE).then_some(())?;
        Some((Self::by_id(handle as u32)?, handle >> 48))
    }

    /// The set with id `id`.
    fn by_id(id: u32) -> Option<Self> {
        let at = AT.get()?;
        Self::find(|set| read_u32(set + at.set_id) == Some(id))
    }

    /// The live set made from `file`, if there is one.
    pub fn of_file(file: StaticCompoundFile) -> Option<Self> {
        let at = AT.get()?;
        Self::find(|set| read_u64(set + at.set_info) == Some(file.0))
    }

    /// The object that owns the sets and the records of the sections they were made for.
    fn owner() -> Option<u64> {
        let at = AT.get()?;
        let mgr = read_u64(crate::profile::given::in_main(at.instance as usize)).and_then(read_u64)?;
        read_u64(mgr + at.sets_owner).filter(|&o| o != 0)
    }

    /// The first set `pick` takes, in the owner's list.
    fn find(mut pick: impl FnMut(u64) -> bool) -> Option<Self> {
        let at = AT.get()?;
        let sets = Self::owner()?;
        // A sead::OffsetList: its head, and where each set's link is.
        let head = sets + at.sets;
        let offset = u64::from(read_u32(sets + at.sets_offset)?);
        let mut node = read_u64(head + 8)?;
        for _ in 0..4096 {
            if node == 0 || node == head {
                return None;
            }
            let set = node.wrapping_sub(offset);
            if pick(set) {
                return Some(Self(set));
            }
            node = read_u64(node + 8)?;
        }
        None
    }

    /// The live sets, each with its id.
    pub fn all() -> Vec<(Self, u32)> {
        let mut out = Vec::new();
        if let Some(at) = AT.get() {
            Self::find(|set| {
                out.extend(read_u32(set + at.set_id).map(|id| (Self(set), id)));
                false
            });
        }
        out
    }

    // Members.

    /// The file it was made from.
    pub fn file(&self) -> Option<StaticCompoundFile> {
        read_u64(self.0 + AT.get()?.set_info).filter(|&f| f != 0).map(StaticCompoundFile)
    }

    /// Its loaded file, where it is in memory and its size.
    pub fn loaded_file(&self) -> Option<(u64, usize)> {
        self.file()?.loaded_file()
    }

    /// The path (RomFS, without ".zs") the game loaded the set's file from: the owner keeps a record for each section it
    /// loads, with the set made of it and the resource it loaded, which holds the path it was asked for.
    pub fn path(&self) -> Option<String> {
        let at = AT.get()?;
        let owner = sections()?;
        at.record_banks.iter().flat_map(|&bank| (0..at.records_per_bank).map(move |i| owner + bank + i * at.record_size)).find_map(|r| {
            (read_u64(r + at.record_set)? == self.0).then_some(())?;
            let resource = read_u64(r + at.record_resource).filter(|&u| u != 0)?;
            crate::guest::memory::read_cstr(read_u64(resource + at.resource_path).filter(|&p| p != 0)?, 256)
        })
    }

    // Added methods.

    /// Tells the physics world that the ground's shape changed: the mesh at `offset` in the loaded file.
    pub fn ground_changed(&self, offset: usize) -> Result<(), String> {
        let shape = self.loaded_file().ok_or("a section's file is not loaded")?.0 + offset as u64;
        let world = PhiveSystem::instance().and_then(|s| s.dynamics_framework()).and_then(|f| f.world(0)).and_then(|w| w.hknp_world());
        let world = world.ok_or("the physics world was not found")?;
        let body = world.bodies().into_iter().find(|b| b.shape().is_some_and(|s| s.0 == shape)).ok_or("a section's ground is not in the physics world")?;
        world.static_shape_changed(body).ok_or("the physics world cannot be told of a changed shape")?;
        Ok(())
    }

    /// The compound shapes and Havok instance ids of entry `entry`, as the game finds them when it switches the entry's
    /// collision on or off.
    pub fn entry_instances(&self, entry: u64) -> Vec<(HknpCompoundShape, u16)> {
        let (Some(at), Some(file)) = (AT.get(), self.file()) else { return Vec::new() };
        let base = crate::guest::loader::main_base() as u64;
        let set = self.0;
        file.instances_by(entry, |layer, i, _| {
            // SAFETY: the game's function, with a live set.
            unsafe { crate::guest::call((base + at.body_of) as usize, &[set, layer, u64::from(i)]) }
        })
    }
}

/// The object that loads the sections' static compound files: the system registry's entry for it, as the game's getter
/// takes it from the registry's owner. On the game's thread.
fn sections() -> Option<u64> {
    let at = AT.get()?;
    let main = crate::guest::loader::main_base() as u64;
    let registry = read_u64(read_u64(in_main(at.systems as usize))?)?;
    // SAFETY: the game's getter, with its live registry owner.
    let owner = unsafe { crate::guest::call((main + at.section_owner_of) as usize, &[registry]) };
    (owner != 0).then_some(owner)
}

/// Whether each section around the loader's centre is loaded and in the world, or has no file: what the loader finds at its
/// update. True where it does not load by a centre. On the game's thread.
pub fn around_loaded() -> bool {
    let (Some(at), Some(owner)) = (AT.get(), sections()) else { return true };
    let by_centre = read_u32(owner + at.load_kind) == Some(1);
    !by_centre || read_u32(owner + at.around_loaded).is_none_or(|v| v as u8 != 0)
}

/// The name of the field whose sections it loads ("MainField"), the folder of their files.
pub fn field() -> Option<String> {
    let at = AT.get()?;
    crate::guest::memory::read_cstr(read_u64(sections()? + at.field_name).filter(|&p| p != 0)?, 64)
}

/// The ground of a map section's static compound file: where the file has its hknpMeshShape, and the corner and the size of the
/// section it is of (x and z). None for a file without one.
pub fn ground_mesh(file: &[u8]) -> Option<(usize, [f32; 2], [f32; 2])> {
    const MAGIC: &[u8] = b"Phive\0";
    /// Where a file has the offsets of its parts, and which of them is the section's box (its size, then its centre).
    const PARTS: usize = 0xc;
    const BOX: usize = 7;
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    let float = |at: usize| word(at).map(|v| f32::from_bits(v as u32));
    file.starts_with(MAGIC).then_some(())?;
    // The part that is a file of its own is the ground; its first part is a Havok file.
    let parts = (0..).map(|i| word(PARTS + i * 4)).take_while(|&o| o.is_some_and(|o| o != 0 && o < file.len()));
    let ground = parts.flatten().find(|&o| file[o..].starts_with(MAGIC))?;
    let tagfile = ground + word(ground + PARTS)?;
    // A Havok file: parts within parts, each its size (big-endian, the top bits flags) and its name; the first object of DATA is
    // the shape.
    let mut at = tagfile + 8;
    let end = tagfile + part_size(file, tagfile)?;
    while at + 8 <= end.min(file.len()) {
        if &file[at + 4..at + 8] == b"DATA" {
            let of = word(PARTS + BOX * 4)?;
            let size = [float(of)?, float(of + 8)?];
            let centre = [float(of + 12)?, float(of + 20)?];
            return Some((at + 8, [centre[0] - size[0] * 0.5, centre[1] - size[1] * 0.5], size));
        }
        at += part_size(file, at)?.max(8);
    }
    None
}

fn part_size(file: &[u8], at: usize) -> Option<usize> {
    Some((u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?) & 0x3fff_ffff) as usize)
}

/// The files of the sections of `field` that have ground in the rectangle (x0, z0, x1, z1), as the loader names them: by the
/// section's letter along x and its number along z, and the quarter of it in each direction.
pub fn section_files(field: &str, area: [f32; 4]) -> Vec<String> {
    let Some(at) = AT.get() else { return Vec::new() };
    let [columns, rows] = at.field_sections.map(|n| n * 4);
    let quarter = at.section_size / 4.0;
    let across = |k: usize, count: u32| {
        let of = |v: f32| ((v - at.field_corner[k]) / quarter).floor();
        (of(area[k]).max(0.0) as u32)..((of(area[k + 2]) + 1.0).clamp(0.0, count as f32) as u32)
    };
    across(0, columns)
        .flat_map(|x| across(1, rows).map(move |z| (x, z)))
        .map(|(x, z)| {
            let (letter, number) = ((b'A' + (x / 4) as u8) as char, z / 4 + 1);
            format!("Phive/StaticCompoundBody/{field}/{field}_{letter}-{number}_X{}_Z{}.Nin_NX_NVN.bphsc.zs", x % 4, z % 4)
        })
        .collect()
}

/// A loaded static compound file (the resource a .bphsc is loaded as).
#[derive(Clone, Copy, PartialEq)]
pub struct StaticCompoundFile(pub u64);

impl StaticCompoundFile {
    /// The file a loaded resource is, checked against the class's type info as the game checks before it makes a set.
    pub fn of_resource(resource: u64) -> Option<Self> {
        let at = AT.get()?;
        (resource != 0).then_some(())?;
        // The type info is made on first use; the game has made sets by the time the editor saves.
        let guard = read_u64(in_main(at.file_type_guard as usize)).and_then(read_u32)?;
        let info = read_u64(in_main(at.file_type_info as usize))?;
        (guard & 1 != 0).then_some(())?;
        let check = read_u64(read_u64(resource)?)?;
        // SAFETY: the resource's own first virtual, the cast the game makes with this type info.
        let cast = unsafe { crate::guest::call(check as usize, &[resource, info]) };
        (cast != 0).then_some(Self(cast))
    }

    // Members.

    /// Where it is in memory and its size: the game loads it in place, so an instance record of it is at its file offset
    /// from there. None unless it starts as the file does ("Phive").
    pub fn loaded_file(&self) -> Option<(u64, usize)> {
        let at = AT.get()?;
        let (base, size) = (read_u64(self.0 + at.file_base)?, read_u32(self.0 + at.file_size)?);
        (read_u32(base)? == u32::from_le_bytes(*b"Phiv") && size > 0).then_some((base, size as usize))
    }

    /// The index of the entry of map entry `hash`, as the game looks it up when it hands a placed entry its handle: in the
    /// file's hash table, else through the entries.
    pub fn entry_of(&self, hash: u64) -> Option<u64> {
        let at = AT.get()?;
        let entries = read_u64(self.0 + at.entries)?;
        let entry_count = read_u32(self.0 + at.entry_count)?;
        let keys = read_u64(self.0 + at.hash_keys)?;
        let index = |i: u32| (i < entry_count).then_some(u64::from(i));
        if keys == 0 {
            let bodies = read_u64(self.0 + at.bodies)?;
            let count = read_u32(bodies + at.listed_entries)? & 0xffff;
            return (0..count).find(|&i| read_u64(entries + u64::from(i) * at.entry_size + at.entry_hash) == Some(hash)).and_then(index);
        }
        let (slots, indices) = (read_u32(self.0 + at.hash_slots)?, read_u64(self.0 + at.hash_indices)?);
        if hash == 0 || slots == 0 || indices == 0 {
            return None;
        }
        let start = (hash % u64::from(slots)) as u32;
        let mut i = start;
        loop {
            match read_u64(keys + u64::from(i) * 8)? {
                k if k == hash => return index(read_u32(indices + u64::from(i) * 2)? & 0xffff),
                0 => return None,
                _ => {}
            }
            i = if i + 1 < slots { i + 1 } else { 0 };
            if i == start {
                return None;
            }
        }
    }

    /// How many instance records entry `entry` has.
    pub fn record_count(&self, entry: u64) -> Option<u32> {
        let at = AT.get()?;
        (entry < u64::from(read_u32(self.0 + at.entry_count)?)).then_some(())?;
        let e = read_u64(self.0 + at.entries)? + entry * at.entry_size;
        let (first, last, count) = (read_u32(e)?, read_u32(e + 4)?, read_u32(self.0 + at.instance_count)?);
        Some(if first as i32 >= 0 { (last.min(count.saturating_sub(1)) + 1).saturating_sub(first) } else { 0 })
    }

    // Added methods.

    /// The compound shapes and Havok instance ids of entry `entry`, from the file alone: the bodies a set would make of it,
    /// in the order it makes them, picked as the set picks them (`StaticCompoundSet::entry_instances`).
    pub fn entry_instances(&self, entry: u64) -> Vec<(HknpCompoundShape, u16)> {
        let Some(at) = AT.get() else { return Vec::new() };
        let file = self.0;
        self.instances_by(entry, |layer, _, record| {
            let (Some(bodies), Some(kind)) = (read_u64(file + at.bodies), read_u32(record + at.record_kind)) else { return 0 };
            let (kind, wanted) = ((kind & 0xff) as u8, ((kind >> 8) & 0xff) as u8 as i8);
            let (Some(entities), Some(sensors)) = (read_u32(bodies + at.entity_count), read_u32(bodies + at.sensor_count)) else {
                return 0;
            };
            // With neither, the set makes one body of its own, not from these lists.
            let (list, count, first) = if kind == 0 { (bodies, entities, 0) } else { (bodies + at.sensors, sensors, entities) };
            // A group past the last one is group 0, where the set lists and looks up bodies.
            let group_of = |g: u64| if g < GROUPS { g } else { 0 };
            let picked = (0..count.min(at.list_capacity)).find(|&k| {
                let Some(d) = read_u32(list + u64::from(k) * 4) else { return false };
                let (group, collision) = (u64::from((d >> 16) & 0xff), ((d >> 24) & 0xff) as u8 as i8);
                group_of(group) == group_of(layer) && i32::from(collision) & 0x3f == i32::from(wanted)
            });
            let (Some(k), Some(count), Some(parts)) =
                (picked, read_u32(file + at.part_count), read_u64(file + at.parts)) else { return 0 };
            let k = first + k;
            if k >= count {
                return 0;
            }
            read_u64(parts + u64::from(k) * 8).unwrap_or(0)
        })
    }

    /// The compound shapes the bodies of a set of it are made with. On the game's thread.
    pub fn shapes(&self) -> Vec<HknpCompoundShape> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(count), Some(parts)) = (read_u32(self.0 + at.part_count), read_u64(self.0 + at.parts)) else { return Vec::new() };
        (0..u64::from(count)).filter_map(|k| shape_of(read_u64(parts + k * 8).filter(|&p| p != 0)?)).collect()
    }

    /// Entry `entry`'s instances, each with the body `body_of(group, instance, record)` gives (0 if none).
    fn instances_by(&self, entry: u64, body_of: impl Fn(u64, u32, u64) -> u64) -> Vec<(HknpCompoundShape, u16)> {
        let mut out = Vec::new();
        let Some(at) = AT.get() else { return out };
        let info = self.0;
        let (Some(entries), Some(table)) = (read_u32(info + at.entry_count), read_u64(info + at.entries)) else { return out };
        if entry >= u64::from(entries) {
            return out;
        }
        let e = table + entry * at.entry_size;
        let (Some(first), Some(last), Some(layer)) = (read_u32(e), read_u32(e + 4), read_u32(e + at.entry_layer)) else {
            return out;
        };
        let layer = u64::from(layer & 0xffff);
        let (Some(count), Some(records)) = (read_u32(info + at.instance_count), read_u64(info + at.instances)) else {
            return out;
        };
        if first as i32 >= 0 {
            for i in first..=last.min(count.saturating_sub(1)) {
                let record = records + u64::from(i) * at.instance_size;
                let body = body_of(layer, i, record);
                let Some(shape) = (body != 0).then(|| shape_of(body)).flatten() else { continue };
                let Some(id) = read_u32(record + at.instance_id).map(|v| v as u16) else { continue };
                out.push((shape, id));
            }
        }
        out
    }
}

/// The compound shape of `body` (a set's, or what a file has for one), from its part holder as the game takes it.
fn shape_of(body: u64) -> Option<HknpCompoundShape> {
    let at = AT.get()?;
    let key = read_u64(in_main(at.component_key as usize)).filter(|&k| read_u64(k).is_some_and(|v| v != 0))?;
    let holder = read_u64(body + at.body_holder).filter(|&h| h != 0)?;
    let get = read_u64(holder).and_then(read_u64)?;
    // SAFETY: the holder's own virtual, as the game calls it.
    let part = unsafe { crate::guest::call(get as usize, &[holder, key]) };
    (part != 0).then(|| read_u64(part + at.part_shape)).flatten().filter(|&s| s != 0).map(HknpCompoundShape)
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The fields' sections: the corner of the first (x, z), how many there are along x and z, and a section's side.
    pub field_corner: [f32; 2],
    pub field_sections: [u32; 2],
    pub section_size: f32,
    /// The owner of the sets (a global pointer to it), where it keeps the object holding them, the list in that, and
    /// where each set's link is.
    pub instance: u64,
    pub sets_owner: u64,
    pub sets: u64,
    pub sets_offset: u64,
    /// A set's id and its file; in that, where the loaded file is and its size.
    pub set_id: u64,
    pub set_info: u64,
    pub file_base: u64,
    pub file_size: u64,
    /// The file class's type info (a pointer to it) and the guard of its first use (a pointer to it).
    pub file_type_info: u64,
    pub file_type_guard: u64,
    /// The file's entries (count, array, size, the u16 that picks the bodies, the map entry's hash) and instance records
    /// (count, array, size, the Havok instance id in one, its body kind and collision layer bytes).
    pub entry_count: u64,
    pub entries: u64,
    pub entry_size: u64,
    pub entry_layer: u64,
    pub entry_hash: u64,
    pub instance_count: u64,
    pub instances: u64,
    pub instance_size: u64,
    pub instance_id: u64,
    pub record_kind: u64,
    /// The entries' hash table: keys (u64, 0 = empty), entry indices (u16) and its size.
    pub hash_keys: u64,
    pub hash_indices: u64,
    pub hash_slots: u64,
    /// The file's body lists (a pointer to them): entity and sensor counts, the sensors' list (the entities' is first),
    /// the room in each, and how many entries the lists cover. A list item is 4 bytes, its group in byte 2 and its
    /// collision layer in byte 3.
    pub bodies: u64,
    pub entity_count: u64,
    pub sensor_count: u64,
    pub sensors: u64,
    pub list_capacity: u32,
    pub listed_entries: u64,
    /// What each body of a set is made from, in the order the set makes them (count, array).
    pub part_count: u64,
    pub parts: u64,
    /// The body of an instance (set, u16, instance); the body's part holder, the key its virtual 0 takes (a global), and
    /// the part's compound shape.
    pub body_of: u64,
    pub body_holder: u64,
    /// The global (a pointer to a pointer) of the system registry's owner, and the game's getter of the object that loads
    /// the sections' files from it. That object's records of the sections it loads: where each bank starts (in it), how many records one has and
    /// the size of a record; in one, the set, and the resource's loading state (a handle), where its resource keeps the
    /// path it was loaded from (a char*).
    pub systems: u64,
    pub section_owner_of: u64,
    pub field_name: u64,
    /// How it loads them (1: those around its centre), and whether all of those are there (a byte).
    pub load_kind: u64,
    pub around_loaded: u64,
    pub record_banks: &'static [u64],
    pub records_per_bank: u64,
    pub record_size: u64,
    pub record_set: u64,
    pub record_resource: u64,
    pub resource_path: u64,
    pub component_key: u64,
    pub part_shape: u64,
}

pub static AT: Given<At> = Given::new();
