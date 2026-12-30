// A static compound file (.bphsc) as bytes: Phive's header with the offsets and sizes of its sections, the sections (the lists of
// bodies and their counts, the entries a map entry's hash names, the hash table of them, the instance records, other tables,
// then a Havok tagfile for each body, and what follows), each a whole number of 16 bytes. The records of an entry name its
// instances in the bodies' compound shapes; this takes an entry out, or makes one like another, and writes the file as it read it
// when nothing changed.

use crate::profile::libs::hk::tagfile::Tagfile;
use crate::profile::libs::hknp::compound_data::{CompoundData, Instance};

const MAGIC: &[u8] = b"Phive\0";
/// Where the header has the offsets of the sections and their sizes, how many it has room for, and its own size.
const OFFSETS: usize = 0xc;
const SIZES: usize = 0x18c;
const SLOTS: usize = 96;

/// The sections the loader names.
const BODIES: usize = 0;
const ENTRIES: usize = 1;
const KEYS: usize = 2;
const INDICES: usize = 3;
const RECORDS: usize = 4;
/// The box of the section it is of: its size, then its centre (three floats and a word each).
const SECTION_BOX: usize = 7;

/// In the bodies section: the lists of entity and sensor bodies (u32 each: a group in byte 2, a collision layer in byte 3), their
/// room, and the counters after them.
const SENSOR_LIST: usize = 0x2000;
const LIST_ROOM: usize = 0x800;
const ENTITY_RECORDS: usize = 0x4000;
const SENSOR_RECORDS: usize = 0x4004;
const ENTITY_BODIES: usize = 0x4008;
const SENSOR_BODIES: usize = 0x400c;
const ENTRY_COUNT: usize = 0x4010;
const RECORD_COUNT: usize = 0x4014;

const ENTRY: usize = 0x20;
const RECORD: usize = 0x14;
/// How many groups the loader tells apart when it picks a body.
const GROUPS: u32 = 0x40;
const NONE: u32 = u32::MAX;

/// A section: bytes, or a Havok tagfile.
#[derive(Clone, PartialEq, Debug)]
pub enum Section {
    Raw(Vec<u8>),
    Tag(Tagfile),
}

impl Section {
    fn size(&self) -> usize {
        match self {
            Section::Raw(b) => b.len(),
            Section::Tag(t) => t.root.size() + t.tail.len(),
        }
    }
}

/// An entry: the records of a map entry's collision (the first and the last, or none), its hash and the second hash the file
/// keeps, and what picks its bodies (the 12 bytes after them: an id, then the group in the low byte).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Entry {
    pub first: u32,
    pub last: u32,
    pub hash: u64,
    pub second_hash: u32,
    pub rest: [u32; 3],
}

impl Entry {
    fn read(b: &[u8]) -> Entry {
        let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        Entry {
            first: u(0),
            last: u(4),
            hash: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            second_hash: u(0x10),
            rest: [u(0x14), u(0x18), u(0x1c)],
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.first.to_le_bytes());
        out.extend_from_slice(&self.last.to_le_bytes());
        out.extend_from_slice(&self.hash.to_le_bytes());
        out.extend_from_slice(&self.second_hash.to_le_bytes());
        self.rest.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
    }

    /// The number of records, 0 for an entry with no collision.
    pub fn records(&self) -> usize {
        if self.first == NONE {
            0
        } else {
            (self.last - self.first + 1) as usize
        }
    }

    /// The group that picks its bodies.
    fn group(&self) -> u32 {
        self.rest[1] & 0xffff
    }
}

/// An instance record: 0x14 bytes. The tag (its own index), the kind of body (entity or sensor), the collision layer wanted, two
/// more bytes, the entry that has it, the instance's id in its compound shape, and two numbers that select tables.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Record(pub [u8; RECORD]);

impl Record {
    pub fn tag(&self) -> u32 {
        u32::from_le_bytes(self.0[..4].try_into().unwrap())
    }

    fn set_tag(&mut self, v: u32) {
        self.0[..4].copy_from_slice(&v.to_le_bytes());
    }

    pub fn is_sensor(&self) -> bool {
        self.0[4] != 0
    }

    pub fn layer(&self) -> u8 {
        self.0[5]
    }

    pub fn owner(&self) -> usize {
        u16::from_le_bytes([self.0[8], self.0[9]]) as usize
    }

    fn set_owner(&mut self, v: usize) {
        self.0[8..10].copy_from_slice(&(v as u16).to_le_bytes());
    }

    pub fn id(&self) -> usize {
        u16::from_le_bytes([self.0[10], self.0[11]]) as usize
    }

    fn set_id(&mut self, v: usize) {
        self.0[10..12].copy_from_slice(&(v as u16).to_le_bytes());
    }
}

/// A static compound file.
#[derive(Clone, PartialEq, Debug)]
pub struct Bphsc {
    head: Vec<u8>,
    sections: Vec<Section>,
}

/// Where an entry's instance is: the body, the id in its compound shape, and its record.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placed {
    pub body: usize,
    pub id: usize,
    pub record: usize,
}

fn pad(n: usize) -> usize {
    n.div_ceil(16) * 16
}

fn word(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

impl Bphsc {
    pub fn parse(file: &[u8]) -> Result<Bphsc, String> {
        if !file.starts_with(MAGIC) || file.len() < SIZES + 4 * SLOTS {
            return Err("not a static compound file".to_string());
        }
        let offsets: Vec<usize> = (0..SLOTS).map(|i| word(file, OFFSETS + 4 * i) as usize).take_while(|&o| o != 0).collect();
        let [first, .., end] = offsets[..] else { return Err("a static compound file has no sections".to_string()) };
        if end != file.len() || offsets.windows(2).any(|w| w[0] > w[1]) || first > OFFSETS + 8 * SLOTS + 4 {
            return Err("the sections of a static compound file are not in order".to_string());
        }
        let mut sections = Vec::new();
        for (i, w) in offsets.windows(2).enumerate() {
            let bytes = &file[w[0]..w[1]];
            if word(file, SIZES + 4 * i) as usize != bytes.len() {
                return Err(format!("section {i} of a static compound file is not the size the header says"));
            }
            sections.push(if bytes.len() > 8 && &bytes[4..8] == b"TAG0" { Section::Tag(Tagfile::parse(bytes)?) } else { Section::Raw(bytes.to_vec()) });
        }
        if sections.len() <= RECORDS || file[6] < 2 {
            return Err("a static compound file lacks its entries".to_string());
        }
        Ok(Bphsc { head: file[..first].to_vec(), sections })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut head = self.head.clone();
        head[OFFSETS..SIZES].fill(0);
        head[SIZES..SIZES + 4 * SLOTS].fill(0);
        let mut at = head.len();
        let mut put = |slot: usize, v: usize| head[slot..slot + 4].copy_from_slice(&(v as u32).to_le_bytes());
        for (i, s) in self.sections.iter().enumerate() {
            put(OFFSETS + 4 * i, at);
            put(SIZES + 4 * i, s.size());
            at += s.size();
        }
        put(OFFSETS + 4 * self.sections.len(), at);
        let mut out = head;
        for s in &self.sections {
            match s {
                Section::Raw(b) => out.extend_from_slice(b),
                Section::Tag(t) => out.extend_from_slice(&t.write()),
            }
        }
        out
    }

    fn raw(&self, i: usize) -> Result<&[u8], String> {
        match self.sections.get(i) {
            Some(Section::Raw(b)) => Ok(b),
            _ => Err(format!("section {i} of a static compound file is not bytes")),
        }
    }

    /// The section that is a Phive file of its own: the shape of a map section's ground.
    pub fn ground(&self) -> Option<&[u8]> {
        self.sections.iter().find_map(|s| match s {
            Section::Raw(b) if b.starts_with(MAGIC) => Some(&b[..]),
            _ => None,
        })
    }

    pub fn set_ground(&mut self, file: Vec<u8>) -> Result<(), String> {
        let ground = self.sections.iter_mut().find_map(|s| match s {
            Section::Raw(b) if b.starts_with(MAGIC) => Some(b),
            _ => None,
        });
        *ground.ok_or("a static compound file has no ground")? = file;
        Ok(())
    }

    /// The tagfile sections: the first of them are the bodies' compound shapes.
    fn tag_sections(&self) -> Vec<usize> {
        (0..self.sections.len()).filter(|&i| matches!(self.sections[i], Section::Tag(_))).collect()
    }

    pub fn entries(&self) -> Result<Vec<Entry>, String> {
        let n = word(self.raw(BODIES)?, ENTRY_COUNT) as usize;
        let b = self.raw(ENTRIES)?;
        if b.len() != n * ENTRY {
            return Err("the entries of a static compound file are not as many as it says".to_string());
        }
        Ok(b.chunks(ENTRY).map(Entry::read).collect())
    }

    pub fn records(&self) -> Result<Vec<Record>, String> {
        let n = word(self.raw(BODIES)?, RECORD_COUNT) as usize;
        let b = self.raw(RECORDS)?;
        if b.len() != pad(n * RECORD) {
            return Err("the records of a static compound file are not as many as it says".to_string());
        }
        Ok(b[..n * RECORD].chunks(RECORD).map(|c| Record(c.try_into().unwrap())).collect())
    }

    /// The index of the entry of map entry `hash`.
    pub fn entry_of(&self, hash: u64) -> Result<Option<usize>, String> {
        Ok(self.entries()?.iter().position(|e| e.hash == hash))
    }

    /// The compound shape of the instance a record of `entry` names, as the loader picks it: the first body of its kind whose
    /// group is the entry's and whose collision layer is the record's.
    fn body_of(&self, entry: &Entry, record: &Record) -> Result<usize, String> {
        let b = self.raw(BODIES)?;
        let (entities, sensors) = (word(b, ENTITY_BODIES) as usize, word(b, SENSOR_BODIES) as usize);
        let (list, count, first) = if record.is_sensor() { (SENSOR_LIST, sensors, entities) } else { (0, entities, 0) };
        let group = |g: u32| if g < GROUPS { g } else { 0 };
        (0..count.min(LIST_ROOM))
            .find(|&k| {
                let d = word(b, list + 4 * k);
                group((d >> 16) & 0xff) == group(entry.group()) && ((d >> 24) as u8 as i8 as i32) & 0x3f == i32::from(record.layer() as i8)
            })
            .map(|k| first + k)
            .ok_or_else(|| "a record names a body the file has not".to_string())
    }

    /// The instances of entry `entry`, in the order of its records.
    pub fn placed(&self, entry: usize) -> Result<Vec<Placed>, String> {
        let (entries, records) = (self.entries()?, self.records()?);
        let e = entries.get(entry).ok_or("an entry is not in the file")?;
        (0..e.records())
            .map(|i| {
                let record = e.first as usize + i;
                let r = records.get(record).ok_or("an entry has records the file has not")?;
                Ok(Placed { body: self.body_of(e, r)?, id: r.id(), record })
            })
            .collect()
    }

    /// The compound shape of body `body`.
    pub fn compound(&self, body: usize) -> Result<CompoundData, String> {
        let at = *self.tag_sections().get(body).ok_or("a body's compound shape is not in the file")?;
        let Section::Tag(t) = &self.sections[at] else { unreachable!() };
        CompoundData::new(t.clone())
    }

    /// Makes the instances of entry `hash` as `place` gives them (it takes the instance as it is, and its ordinal in the entry).
    pub fn replace_placed(&mut self, hash: u64, place: impl Fn(usize, &Instance) -> Instance) -> Result<bool, String> {
        let Some(entry) = self.entry_of(hash)? else { return Ok(false) };
        let mut work = Work::load(self)?;
        let placed = self.placed(entry)?;
        let mut by_body: Vec<Vec<(usize, Instance)>> = vec![Vec::new(); work.compounds.len()];
        for (ordinal, p) in placed.iter().enumerate() {
            let now = place(ordinal, &work.compounds[p.body].instance(p.id));
            by_body[p.body].push((p.id, now));
        }
        for (k, replace) in by_body.iter().enumerate().filter(|(_, r)| !r.is_empty()) {
            work.compounds[k].edit(&[], replace, &[])?;
        }
        work.store(self)?;
        Ok(true)
    }

    /// Takes the entry of map entry `hash` out, with its records and instances. False if the file has no such entry.
    pub fn remove_entry(&mut self, hash: u64) -> Result<bool, String> {
        let Some(e) = self.entry_of(hash)? else { return Ok(false) };
        let placed = self.placed(e)?;
        let mut work = Work::load(self)?;
        let entry = work.entries[e];
        let count = entry.records();
        // The instances go first, from every compound shape they are in; the ids of the others in it follow.
        let mut emptied = Vec::new();
        for k in 0..work.compounds.len() {
            let ids: Vec<usize> = placed.iter().filter(|p| p.body == k).map(|p| p.id).collect();
            if ids.is_empty() {
                continue;
            }
            // Shipped files have no compound without an instance: its body is left out of the file.
            if ids.len() == work.compounds[k].len() {
                emptied.push(k);
                continue;
            }
            let (map, _) = work.compounds[k].edit(&ids, &[], &[])?;
            let mut changes = Vec::new();
            for (j, r) in work.records.iter().enumerate() {
                if (entry.first as usize..entry.first as usize + count).contains(&j) {
                    continue;
                }
                if work.body_of_raw(&work.entries[r.owner()], r)? == k {
                    changes.push((j, map[r.id()].ok_or("an instance of another entry was taken out")?));
                }
            }
            for (j, id) in changes {
                work.records[j].set_id(id);
            }
        }
        if count > 0 {
            work.records.drain(entry.first as usize..entry.first as usize + count);
            for other in work.entries.iter_mut().filter(|o| o.first != NONE && o.first > entry.last) {
                other.first -= count as u32;
                other.last -= count as u32;
            }
        }
        work.entries.remove(e);
        for r in work.records.iter_mut().filter(|r| r.owner() > e) {
            r.set_owner(r.owner() - 1);
        }
        work.drop_compounds(&emptied)?;
        work.retag()?;
        work.store(self)?;
        Ok(true)
    }

    /// Adds an entry for map entry `hash` whose collision is that of `template` (an entry of this file with some): each of its
    /// instances again, as `place` makes them from the template's (its ordinal and the instance). `second_hash` is what the file
    /// keeps beside the hash.
    pub fn copy_entry(&mut self, template: u64, hash: u64, second_hash: u32, place: impl Fn(usize, &Instance) -> Instance) -> Result<(), String> {
        let t = self.entry_of(template)?.ok_or("the entry to copy the collision of is not in the file")?;
        if self.entry_of(hash)?.is_some() || hash == 0 {
            return Err("the file has an entry of this hash".to_string());
        }
        let placed = self.placed(t)?;
        if placed.is_empty() {
            return Err("the entry to copy the collision of has none".to_string());
        }
        let mut work = Work::load(self)?;
        let template = work.entries[t];
        let new_entry = work.entries.len();
        let first = work.records.len();
        let mut adds: Vec<Vec<(Instance, usize, crate::profile::libs::hknp::compound_data::Aabb)>> = vec![Vec::new(); work.compounds.len()];
        let mut records = Vec::new();
        for (ordinal, p) in placed.iter().enumerate() {
            let source = &work.compounds[p.body];
            let mut instance = place(ordinal, &source.instance(p.id));
            instance.set_tag((first + ordinal) as u16);
            let child = source.child(p.id);
            adds[p.body].push((instance, child, source.instance_box(&instance, child)?));
            records.push(work.records[p.record]);
        }
        let mut ids = vec![0usize; placed.len()];
        for (k, list) in adds.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            let (_, added) = work.compounds[k].edit(&[], &[], list)?;
            let mut next = added.into_iter();
            for (i, _) in placed.iter().enumerate().filter(|(_, p)| p.body == k) {
                ids[i] = next.next().ok_or("an instance was not added")?;
            }
        }
        for (i, mut r) in records.into_iter().enumerate() {
            r.set_owner(new_entry);
            r.set_id(ids[i]);
            r.set_tag((first + i) as u32);
            work.records.push(r);
        }
        work.entries.push(Entry { first: first as u32, last: (first + placed.len() - 1) as u32, hash, second_hash, rest: template.rest });
        work.store(self)?;
        Ok(())
    }
}

/// A file taken apart to be changed and put together again.
struct Work {
    entries: Vec<Entry>,
    records: Vec<Record>,
    compounds: Vec<CompoundData>,
    bodies: Vec<u8>,
    /// The bodies (by their index when the file was read) taken out.
    dropped: Vec<usize>,
}

impl Work {
    fn load(file: &Bphsc) -> Result<Work, String> {
        let bodies = file.raw(BODIES)?.to_vec();
        let count = (word(&bodies, ENTITY_BODIES) + word(&bodies, SENSOR_BODIES)) as usize;
        let compounds = (0..count).map(|k| file.compound(k)).collect::<Result<Vec<_>, _>>()?;
        Ok(Work { entries: file.entries()?, records: file.records()?, compounds, bodies, dropped: Vec::new() })
    }

    fn body_of_raw(&self, entry: &Entry, record: &Record) -> Result<usize, String> {
        // The same pick as `Bphsc::body_of`, from the bodies held here.
        let b = &self.bodies;
        let (entities, sensors) = (word(b, ENTITY_BODIES) as usize, word(b, SENSOR_BODIES) as usize);
        let (list, count, first) = if record.is_sensor() { (SENSOR_LIST, sensors, entities) } else { (0, entities, 0) };
        let group = |g: u32| if g < GROUPS { g } else { 0 };
        (0..count.min(LIST_ROOM))
            .find(|&k| {
                let d = word(b, list + 4 * k);
                group((d >> 16) & 0xff) == group(entry.group()) && ((d >> 24) as u8 as i8 as i32) & 0x3f == i32::from(record.layer() as i8)
            })
            .map(|k| first + k)
            .ok_or_else(|| "a record names a body the file has not".to_string())
    }

    /// Takes bodies out: their places in the lists of bodies, and their compound shapes. `bodies` are indices into the
    /// compounds as they are now.
    fn drop_compounds(&mut self, bodies: &[usize]) -> Result<(), String> {
        for &k in bodies.iter().rev() {
            let entities = word(&self.bodies, ENTITY_BODIES) as usize;
            let (list, at, count_at) = if k < entities { (0, k, ENTITY_BODIES) } else { (SENSOR_LIST, k - entities, SENSOR_BODIES) };
            let count = word(&self.bodies, count_at) as usize;
            let base = list + 4 * at;
            let end = list + 4 * count;
            self.bodies.copy_within(base + 4..end, base);
            self.bodies[end - 4..end].fill(0);
            self.bodies[count_at..count_at + 4].copy_from_slice(&(count as u32 - 1).to_le_bytes());
            self.compounds.remove(k);
            let original = (0..).filter(|i| !self.dropped.contains(i)).nth(k).unwrap();
            self.dropped.push(original);
        }
        Ok(())
    }

    /// Gives every record its index as its tag, and the instance it names.
    fn retag(&mut self) -> Result<(), String> {
        for j in 0..self.records.len() {
            self.records[j].set_tag(j as u32);
            let owner = self.entries[self.records[j].owner()];
            let k = self.body_of_raw(&owner, &self.records[j])?;
            self.compounds[k].set_tag(self.records[j].id(), j as u16);
        }
        Ok(())
    }

    fn store(self, file: &mut Bphsc) -> Result<(), String> {
        let n = self.entries.len();
        let slots = 2 * n;
        let mut entries = Vec::with_capacity(n * ENTRY);
        self.entries.iter().for_each(|e| e.write(&mut entries));
        let (mut keys, mut indices) = (vec![0u64; slots], vec![0u16; slots]);
        for (i, e) in self.entries.iter().enumerate() {
            if e.hash == 0 {
                return Err("an entry has no hash".to_string());
            }
            let mut s = (e.hash % slots as u64) as usize;
            while keys[s] != 0 {
                if keys[s] == e.hash {
                    return Err("two entries have the same hash".to_string());
                }
                s = (s + 1) % slots;
            }
            (keys[s], indices[s]) = (e.hash, i as u16);
        }
        let mut key_bytes: Vec<u8> = keys.iter().flat_map(|k| k.to_le_bytes()).collect();
        let mut index_bytes: Vec<u8> = indices.iter().flat_map(|k| k.to_le_bytes()).collect();
        index_bytes.resize(pad(index_bytes.len()), 0);
        key_bytes.resize(pad(key_bytes.len()), 0);
        let mut records: Vec<u8> = self.records.iter().flat_map(|r| r.0).collect();
        records.resize(pad(records.len()), 0);
        let mut bodies = self.bodies;
        let sensors = self.records.iter().filter(|r| r.is_sensor()).count();
        for (at, v) in [
            (ENTITY_RECORDS, self.records.len() - sensors),
            (SENSOR_RECORDS, sensors),
            (ENTRY_COUNT, n),
            (RECORD_COUNT, self.records.len()),
        ] {
            bodies[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
        }
        let tags = file.tag_sections();
        let kept: Vec<usize> = (0..self.compounds.len() + self.dropped.len()).filter(|i| !self.dropped.contains(i)).collect();
        for (c, &k) in self.compounds.into_iter().zip(&kept) {
            file.sections[tags[k]] = Section::Tag(c.into_file());
        }
        let mut gone: Vec<usize> = self.dropped.iter().map(|&k| tags[k]).collect();
        gone.sort_unstable_by(|a, b| b.cmp(a));
        // The compound shapes come after the tables, so the tables keep their places.
        for g in gone {
            file.sections.remove(g);
        }
        file.sections[BODIES] = Section::Raw(bodies);
        file.sections[ENTRIES] = Section::Raw(entries);
        file.sections[KEYS] = Section::Raw(key_bytes);
        file.sections[INDICES] = Section::Raw(index_bytes);
        file.sections[RECORDS] = Section::Raw(records);
        Ok(())
    }
}

/// The ground of a map section's file: where the file has its hknpMeshShape, and the corner and the size of the section it is of
/// (x and z). None for a file without one.
pub fn ground_mesh(file: &[u8]) -> Option<(usize, [f32; 2], [f32; 2])> {
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    let float = |at: usize| word(at).map(|v| f32::from_bits(v as u32));
    file.starts_with(MAGIC).then_some(())?;
    // The part that is a file of its own is the ground; its first part is a tagfile, whose first object is the shape.
    let parts = (0..SLOTS).map_while(|i| word(OFFSETS + i * 4).filter(|&o| o != 0 && o < file.len()));
    let ground = parts.into_iter().find(|&o| file[o..].starts_with(MAGIC))?;
    let tagfile = ground + word(ground + OFFSETS)?;
    let shape = tagfile + crate::profile::libs::hk::tagfile::data_at(file.get(tagfile..)?)?;
    let of = word(OFFSETS + SECTION_BOX * 4)?;
    let (size, centre) = ([float(of)?, float(of + 8)?], [float(of + 12)?, float(of + 20)?]);
    Some((shape, [centre[0] - size[0] * 0.5, centre[1] - size[1] * 0.5], size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::libs::hknp::compound_data::{find, Aabb};
    use std::path::{Path, PathBuf};

    /// The shipped files, from the folder named by STATIC_COMPOUND_DIR (decompressed .bphsc files, searched down), every
    /// STATIC_COMPOUND_EVERY'th. None where it is not set.
    fn shipped() -> Option<Vec<PathBuf>> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(read) = std::fs::read_dir(dir) else { return };
            for e in read.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "bphsc") {
                    out.push(p);
                }
            }
        }
        let dir = std::env::var("STATIC_COMPOUND_DIR").ok()?;
        let every: usize = std::env::var("STATIC_COMPOUND_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let mut all = Vec::new();
        walk(Path::new(&dir), &mut all);
        all.sort();
        Some(all.into_iter().step_by(every.max(1)).collect())
    }

    #[test]
    fn shipped_files_are_written_as_read() {
        let Some(files) = shipped() else { return };
        for path in &files {
            let bytes = std::fs::read(path).unwrap();
            let file = Bphsc::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(file.write() == bytes, "{} is not written as read", path.display());
            // Taken apart and put together with nothing changed: the tables, the counters and the sections come back.
            let mut again = file.clone();
            Work::load(&file).unwrap().store(&mut again).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(again.write() == bytes, "{} is not rebuilt as it is", path.display());
        }
        eprintln!("{} files written as read", files.len());
    }

    #[test]
    fn shipped_grounds_keep_their_materials() {
        use crate::profile::libs::hknp::mesh_shape::HknpMeshShape;
        use crate::profile::libs::hknp::mesh_shape_file::{materials, shape_file_with};
        let Some(files) = shipped() else { return };
        let mut grounds = 0;
        for path in &files {
            let bytes = std::fs::read(path).unwrap();
            let Some((at, ..)) = ground_mesh(&bytes) else { continue };
            let part = Bphsc::parse(&bytes).unwrap().ground().unwrap().to_vec();
            let entries = materials(&part).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let shape = HknpMeshShape::new(&bytes, at);
            let (with, without) = (shape_file_with(&part, &shape, Some(&entries)).unwrap(), shape_file_with(&part, &shape, None).unwrap());
            assert!(with == without, "{}: the materials are not written as read", path.display());
            // One entry more: read back, with the rest as it was.
            let mut more = entries.clone();
            more.push([9; 16]);
            let longer = shape_file_with(&part, &shape, Some(&more)).unwrap();
            assert_eq!(materials(&longer).unwrap(), more, "{}", path.display());
            assert!(shape_file_with(&longer, &shape, Some(&entries)).unwrap() == without, "{}: the entry is not taken back", path.display());
            grounds += 1;
        }
        eprintln!("{grounds} grounds");
    }

    #[test]
    fn shipped_trees_find_their_instances() {
        let Some(files) = shipped() else { return };
        let (mut compounds, mut instances, mut contained, mut exact, mut loose) = (0, 0, 0, 0, 0.0f32);
        for path in &files {
            let file = Bphsc::parse(&std::fs::read(path).unwrap()).unwrap();
            let work = Work::load(&file).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for (k, c) in work.compounds.iter().enumerate() {
                compounds += 1;
                let (nodes, boxes) = (c.tree(), c.boxes().unwrap_or_else(|e| panic!("{} {k}: {e}", path.display())));
                for (i, b) in boxes.iter().enumerate() {
                    assert!(find(&nodes, b).contains(&(i as u32)), "{} {k}: the tree does not find instance {i}", path.display());
                    // The box the instance's own shape gives, against the one the file has.
                    let (inst, child) = (c.instance(i), c.child(i));
                    let mine: Aabb = c.instance_box(&inst, child).unwrap_or_else(|e| panic!("{} {k} {i}: {e}", path.display()));
                    instances += 1;
                    let slack = 1e-3 * (1.0 + b.hi.iter().chain(&b.lo).fold(0.0f32, |m, v| m.max(v.abs())));
                    let grown = Aabb { lo: mine.lo.map(|v| v - slack), hi: mine.hi.map(|v| v + slack) };
                    if grown.contains(b) {
                        contained += 1;
                    }
                    let gap = (0..3).map(|a| (mine.lo[a] - b.lo[a]).abs().max((mine.hi[a] - b.hi[a]).abs())).fold(0.0f32, f32::max);
                    if gap <= slack {
                        exact += 1;
                    }
                    loose = loose.max(gap);
                    if !grown.contains(b) {
                        eprintln!("{} {k} {i}: stored {b:?}, mine {mine:?}", path.display());
                    }
                }
            }
        }
        eprintln!("{compounds} compounds, {instances} instances: my box holds the stored one for {contained}, equals it for {exact}, worst gap {loose}");
        assert_eq!(contained, instances);
    }

    #[test]
    fn rebuilt_shipped_compounds_keep_their_instances() {
        let Some(files) = shipped() else { return };
        let (mut same_fields, mut total) = (0, 0);
        for path in &files {
            let file = Bphsc::parse(&std::fs::read(path).unwrap()).unwrap();
            let work = Work::load(&file).unwrap();
            for (k, c) in work.compounds.iter().enumerate() {
                let mut again = c.clone();
                again.edit(&[], &[], &[]).unwrap_or_else(|e| panic!("{} {k}: {e}", path.display()));
                assert_eq!(again.len(), c.len());
                let (a, b) = (c.boxes().unwrap(), again.boxes().unwrap());
                for i in 0..c.len() {
                    assert_eq!(c.instance(i), again.instance(i).tap_shape(c.instance(i)), "{} {k} {i}", path.display());
                    // Its box is the one made from its shape, which holds the stored one.
                    assert!(b[i].contains(&a[i]) || (0..3).all(|x| (b[i].lo[x] - a[i].lo[x]).abs() < 1e-2 + 1e-4 * a[i].lo[x].abs()), "{} {k} {i}", path.display());
                    // The shape is the same one.
                    assert_eq!(again.file().data().unwrap()[again.child(i) - 0x10..again.child(i) + 0x30], c.file().data().unwrap()[c.child(i) - 0x10..c.child(i) + 0x30]);
                }
                let (x, y) = (c.file().data().unwrap(), again.file().data().unwrap());
                total += 1;
                // The cached values the game keeps: the bit count and the shape keys.
                if x[0x1c] == y[0x1c] && x[0x98..0x9c] == y[0x98..0x9c] {
                    same_fields += 1;
                }
                // What follows the tree is the same bytes.
                let (tx, ty) = (0x110 + 0x40 * c.len() + 0x80 * c.tree().len(), 0x110 + 0x40 * again.len() + 0x80 * again.tree().len());
                assert!(x[tx..] == y[ty..], "{} {k}: the shapes changed", path.display());
            }
        }
        eprintln!("{same_fields} of {total} compounds have the same key bits and shape keys when made again");
        assert_eq!(same_fields, total);
    }

    /// Every record names an instance that has its tag, the entries' records follow each other, and the tables find every entry.
    fn consistent(file: &Bphsc) -> Result<(), String> {
        let (entries, records) = (file.entries()?, file.records()?);
        let mut next = 0;
        for (e, en) in entries.iter().enumerate() {
            if en.records() == 0 {
                continue;
            }
            if en.first as usize != next {
                return Err(format!("entry {e} does not start where the last ended"));
            }
            next += en.records();
            if file.entry_of(en.hash)? != Some(e) {
                return Err(format!("entry {e} is not found by its hash"));
            }
            for p in file.placed(e)? {
                let r = &records[p.record];
                let c = file.compound(p.body)?;
                if r.owner() != e || r.tag() as usize != p.record || c.instance(p.id).tag() as usize != p.record {
                    return Err(format!("record {} does not match its instance", p.record));
                }
            }
        }
        if next != records.len() {
            return Err("records no entry has".to_string());
        }
        let bodies = Work::load(file)?.compounds;
        for (k, c) in bodies.iter().enumerate() {
            let (nodes, boxes) = (c.tree(), c.boxes()?);
            for (i, b) in boxes.iter().enumerate() {
                if !find(&nodes, b).contains(&(i as u32)) {
                    return Err(format!("body {k}: the tree does not find instance {i}"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn edited_shipped_files_stay_consistent() {
        let Some(files) = shipped() else { return };
        let (mut removed, mut dropped, mut copied, mut moved) = (0, 0, 0, 0);
        for path in files.iter().step_by(4) {
            let bytes = std::fs::read(path).unwrap();
            let file = Bphsc::parse(&bytes).unwrap();
            let entries = file.entries().unwrap();
            let with: Vec<usize> = (0..entries.len()).filter(|&e| entries[e].records() > 0).collect();
            let Some(&first) = with.first() else { continue };
            consistent(&file).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let tag_sections = |f: &Bphsc| f.tag_sections().len();
            // Removing the entries of the first, the middle and the last place with collision.
            for e in [first, with[with.len() / 2], *with.last().unwrap()] {
                let mut f = file.clone();
                assert!(f.remove_entry(entries[e].hash).unwrap());
                let f = Bphsc::parse(&f.write()).unwrap();
                consistent(&f).unwrap_or_else(|er| panic!("{} remove {e}: {er}", path.display()));
                assert_eq!(f.entries().unwrap().len(), entries.len() - 1);
                assert_eq!(f.entry_of(entries[e].hash).unwrap(), None);
                removed += 1;
                dropped += (tag_sections(&f) < tag_sections(&file)) as usize;
            }
            let t = entries[first].hash;
            let mut f = file.clone();
            f.copy_entry(t, 0x1234_5678_9abc_def0, entries[first].second_hash, |_, i| {
                let mut n = *i;
                let p = i.translation();
                n.set_place(i.rotation(), [p[0] + 1.0, p[1], p[2]], i.scale());
                n
            })
            .unwrap();
            let f = Bphsc::parse(&f.write()).unwrap();
            consistent(&f).unwrap_or_else(|er| panic!("{} copy: {er}", path.display()));
            assert_eq!(f.entry_of(0x1234_5678_9abc_def0).unwrap(), Some(entries.len()));
            copied += 1;
            let mut f = file.clone();
            assert!(f.replace_placed(t, |_, i| {
                let mut n = *i;
                let p = i.translation();
                n.set_place(i.rotation(), [p[0], p[1] + 2.0, p[2]], i.scale());
                n
            })
            .unwrap());
            let f = Bphsc::parse(&f.write()).unwrap();
            consistent(&f).unwrap_or_else(|er| panic!("{} move: {er}", path.display()));
            moved += 1;
        }
        eprintln!("{removed} removals ({dropped} dropped a body), {copied} copies, {moved} moves, all consistent");
    }

    /// A file whose ground part (the nested file in a raw section) is longer, as a saved terrain leaves it, still takes
    /// moves, removals and copies as data, and keeps that part byte for byte.
    #[test]
    fn edits_keep_a_longer_ground_part() {
        let Some(files) = shipped() else { return };
        let mut checked = 0;
        for path in files.iter().step_by(4) {
            let bytes = std::fs::read(path).unwrap();
            let mut file = Bphsc::parse(&bytes).unwrap();
            let entries = file.entries().unwrap();
            let Some(first) = (0..entries.len()).find(|&e| entries[e].records() > 0) else { continue };
            let Some(at) = file.sections.iter().position(|s| matches!(s, Section::Raw(b) if b.starts_with(b"Phive\0"))) else { continue };
            let Section::Raw(ground) = &mut file.sections[at] else { unreachable!() };
            ground.extend((0..4096 + 48).map(|i| (i * 7) as u8));
            let ground = ground.clone();
            let file = Bphsc::parse(&file.write()).unwrap();
            assert!(file.write().len() > bytes.len());
            let t = entries[first].hash;
            let mut moved = file.clone();
            assert!(moved.replace_placed(t, |_, i| {
                let mut n = *i;
                let p = i.translation();
                n.set_place(i.rotation(), [p[0], p[1] + 2.0, p[2]], i.scale());
                n
            })
            .unwrap());
            let mut removed = file.clone();
            assert!(removed.remove_entry(t).unwrap());
            let mut copied = file.clone();
            copied.copy_entry(t, 0x1234_5678_9abc_def0, entries[first].second_hash, |_, i| *i).unwrap();
            for f in [moved, removed, copied] {
                let f = Bphsc::parse(&f.write()).unwrap();
                consistent(&f).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                let Some(Section::Raw(g)) = f.sections.iter().find(|s| matches!(s, Section::Raw(b) if b.starts_with(b"Phive\0"))) else {
                    panic!("{}: the ground part is gone", path.display())
                };
                assert!(*g == ground, "{}: the ground part changed", path.display());
            }
            checked += 1;
        }
        eprintln!("{checked} files with a longer ground part take moves, removals and copies");
    }

    trait TapShape {
        fn tap_shape(self, like: Instance) -> Instance;
    }

    impl TapShape for Instance {
        /// The instance without the offset of its shape, which moves with what follows the tree.
        fn tap_shape(mut self, like: Instance) -> Instance {
            self.0[0x30..0x38].copy_from_slice(&like.0[0x30..0x38]);
            self
        }
    }
}
