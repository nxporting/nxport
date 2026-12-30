// ResourceSizeTable (System/Resource/ResourceSizeTable.Product.<version>.rsizetable): the resource system makes each
// file's buffer as large as this table says, so a file made larger (or added) needs its entry raised, or the game fails
// loading it. The game only reads the table; it is written here in the same format.
//
// Format (decompressed; the shipped file is zstd-compressed with the generic dictionary): header "RESTBL" (6) +
// version u32 (1) + string_block_size u32 (0xA0)
// + crc_count u32 + name_count u32; then crc_count entries {u32 CRC32(path), u32 size} sorted by CRC32 (binary
// searched); then name_count entries {char name[string_block_size], u32 size} for paths kept by name (collisions).

use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::zs_dic;
use crate::profile::libs::sead::hash_crc32::calc_hash;

pub struct ResourceSizeTable {
    pub version: u32,
    pub string_block_size: usize,
    /// (CRC32 of path, size), sorted by CRC32.
    pub crc: Vec<(u32, u32)>,
    /// (path, size) for entries kept by name.
    pub names: Vec<(String, u32)>,
}

type R<T> = Result<T, String>;

/// The game's table (its name has the game's version), as a RomFS path, from the RomFS at `romfs`.
pub fn path(romfs: &std::path::Path) -> Option<String> {
    std::fs::read_dir(romfs.join("System/Resource"))
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|name| name.ends_with(".rsizetable.zs"))
        .map(|name| format!("System/Resource/{name}"))
}

impl ResourceSizeTable {
    pub fn parse(d: &[u8]) -> R<ResourceSizeTable> {
        if d.len() < 0x16 || &d[0..6] != b"RESTBL" {
            return Err("not a RESTBL".into());
        }
        let rd = |o: usize| -> R<u32> {
            Ok(u32::from_le_bytes(d.get(o..o + 4).ok_or("RESTBL truncated")?.try_into().unwrap()))
        };
        let version = rd(6)?;
        let sbs = rd(0xA)? as usize;
        let crc_count = rd(0xE)? as usize;
        let name_count = rd(0x12)? as usize;
        let mut crc = Vec::with_capacity(crc_count);
        let mut p = 0x16;
        for _ in 0..crc_count {
            crc.push((rd(p)?, rd(p + 4)?));
            p += 8;
        }
        let mut names = Vec::with_capacity(name_count);
        for _ in 0..name_count {
            let raw = d.get(p..p + sbs).ok_or("RESTBL name truncated")?;
            let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            names.push((String::from_utf8_lossy(&raw[..end]).into_owned(), rd(p + sbs)?));
            p += sbs + 4;
        }
        Ok(ResourceSizeTable { version, string_block_size: sbs, crc, names })
    }

    /// The recorded size for a resource path, if present (name table first, then the CRC table).
    pub fn get(&self, path: &str) -> Option<u32> {
        if let Some((_, s)) = self.names.iter().find(|(n, _)| n == path) {
            return Some(*s);
        }
        let key = calc_hash(path.as_bytes());
        self.crc.binary_search_by_key(&key, |&(c, _)| c).ok().map(|i| self.crc[i].1)
    }

    /// Set (or insert) a resource path's size. Updates a name-table entry if one matches; else updates the CRC entry
    /// if present; else inserts a new CRC entry (keeping the table sorted). A new path that collides with an existing
    /// CRC is put in the name table instead.
    pub fn set(&mut self, path: &str, size: u32) {
        if let Some(e) = self.names.iter_mut().find(|(n, _)| n == path) {
            e.1 = size;
            return;
        }
        let key = calc_hash(path.as_bytes());
        match self.crc.binary_search_by_key(&key, |&(c, _)| c) {
            Ok(i) => self.crc[i].1 = size,
            Err(i) => {
                // A different path already hashes here -> keep this one by name to avoid an ambiguous collision.
                if self.crc.get(i).map(|&(c, _)| c) == Some(key) {
                    self.names.push((path.to_string(), size));
                } else {
                    self.crc.insert(i, (key, size));
                }
            }
        }
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RESTBL");
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&(self.string_block_size as u32).to_le_bytes());
        out.extend_from_slice(&(self.crc.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.names.len() as u32).to_le_bytes());
        for &(c, s) in &self.crc {
            out.extend_from_slice(&c.to_le_bytes());
            out.extend_from_slice(&s.to_le_bytes());
        }
        for (n, s) in &self.names {
            let mut buf = vec![0u8; self.string_block_size];
            let b = n.as_bytes();
            let k = b.len().min(self.string_block_size - 1);
            buf[..k].copy_from_slice(&b[..k]);
            out.extend_from_slice(&buf);
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }
}

/// The table in a mod, with the sizes of the files the mod changes. The game's table has for each file its size to 32 bytes
/// and an amount more that goes with its type; a changed file gets the amount the game's own has.
pub struct ModSizes<'a> {
    project: &'a Project,
    path: String,
    /// The game's own, and the mod's.
    shipped: ResourceSizeTable,
    now: ResourceSizeTable,
    changed: bool,
}

impl<'a> ModSizes<'a> {
    /// As the mod last had it, else the game's. On the game's main thread.
    pub fn read(staged: &ModBuilder, project: &'a Project) -> R<Self> {
        let path = path(&project.romfs).ok_or("the resource size table was not found")?;
        let now = super::file_to_edit(staged, project, &path).ok_or_else(|| format!("{path} not found"))?;
        let shipped = std::fs::read(project.romfs.join(&path)).and_then(|z| zstd::stream::decode_all(&z[..])).map_err(|e| format!("{path}: {e}"))?;
        Ok(ModSizes { project, shipped: ResourceSizeTable::parse(&shipped)?, now: ResourceSizeTable::parse(&now)?, path, changed: false })
    }

    /// Gives `file` (as the table names it) room for `size` bytes, before it is changed in `staged`. A file of the mod's own
    /// keeps the amount more that it has; one the table does not name is left out of it.
    pub fn give(&mut self, staged: &ModBuilder, file: &str, size: usize) -> R<()> {
        if let Some(own) = self.shipped.get(file) {
            let more = own.saturating_sub(to_32(shipped_size(&self.project.romfs, file)?));
            self.set(file, own.max(to_32(size) + more));
        } else if let (Some(given), Some(was)) = (self.now.get(file), self.project.saved_source(staged, file)) {
            self.set(file, to_32(size) + given.saturating_sub(to_32(was.len())));
        }
        Ok(())
    }

    /// Gives the new `file` room for `size` bytes, with the amount more that `like` has, which has `like_size` bytes.
    pub fn give_new(&mut self, file: &str, size: usize, like: &str, like_size: usize) {
        if let Some(given) = self.now.get(like) {
            self.set(file, to_32(size) + given.saturating_sub(to_32(like_size)));
        }
    }

    /// Gives `file` the size that `from` has.
    pub fn copy(&mut self, file: &str, from: &str) {
        if let Some(size) = self.now.get(from) {
            self.set(file, size);
        }
    }

    fn set(&mut self, file: &str, size: u32) {
        if self.now.get(file) != Some(size) {
            self.now.set(file, size);
            self.changed = true;
        }
    }

    /// Puts the table into `staged`, if a size in it has changed.
    pub fn stage(self, staged: &mut ModBuilder) -> R<()> {
        if !self.changed {
            return Ok(());
        }
        let table = self.now.write();
        // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
        staged.set(format!("romfs/{}.zs", game_path(&self.path)), zs_dic::compress(&table, zs_dic::LEVEL)?);
        staged.set_source(&self.path, table);
        Ok(())
    }
}

fn to_32(size: usize) -> u32 {
    size.next_multiple_of(32) as u32
}

/// How large the game's own `file` is as the table counts it: as it is on disk where it is named so there, else unpacked.
fn shipped_size(romfs: &std::path::Path, file: &str) -> R<usize> {
    if let Ok(m) = std::fs::metadata(romfs.join(file)) {
        return Ok(m.len() as usize);
    }
    let z = std::fs::read(romfs.join(format!("{file}.zs"))).map_err(|e| format!("{file}.zs: {e}"))?;
    let size = zstd::zstd_safe::get_frame_content_size(&z).ok().flatten();
    size.map(|s| s as usize).ok_or_else(|| format!("{file}.zs: its size is not known"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_handmade_restbl() {
        let mut t = ResourceSizeTable { version: 1, string_block_size: 0xA0, crc: Vec::new(), names: Vec::new() };
        t.set("Banc/MainField/A-1_Static.bcett.byml", 0x1234);
        t.set("Pack/Actor/Foo.pack", 0x40);
        let path2 = "A/Very/Long/Name/Kept/By/Name.bin";
        t.names.push((path2.to_string(), 0x99));
        let bytes = t.write();
        let back = ResourceSizeTable::parse(&bytes).expect("parse");
        assert_eq!(back.get("Banc/MainField/A-1_Static.bcett.byml"), Some(0x1234));
        assert_eq!(back.get("Pack/Actor/Foo.pack"), Some(0x40));
        assert_eq!(back.get(path2), Some(0x99));
        assert_eq!(back.get("not/present"), None);
    }

    #[test]
    fn a_changed_file_gets_what_more_the_games_own_has() {
        let dir = std::env::temp_dir().join(format!("nxport_sizes_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("A")).unwrap();
        std::fs::write(dir.join("A/plain.bin"), [0; 100]).unwrap();
        std::fs::write(dir.join("A/packed.bin.zs"), zstd::bulk::compress(&[0; 1000], 1).unwrap()).unwrap();
        let mut table = ResourceSizeTable { version: 1, string_block_size: 0xA0, crc: Vec::new(), names: Vec::new() };
        table.set("A/plain.bin", 128 + 0x100);
        table.set("A/packed.bin", 1024 + 0x180);
        let project = Project { romfs: dir.clone(), dir: None };
        let now = ResourceSizeTable::parse(&table.write()).unwrap();
        let mut sizes = ModSizes { project: &project, path: String::new(), shipped: table, now, changed: false };
        let mut staged = ModBuilder::default();
        sizes.give(&staged, "A/plain.bin", 129).unwrap();
        sizes.give(&staged, "A/packed.bin", 10).unwrap();
        sizes.give_new("A/new.bin", 10, "A/packed.bin", 1000);
        assert_eq!(sizes.now.get("A/new.bin"), Some(32 + 0x180));
        staged.set_source("A/new.bin", vec![0; 10]);
        sizes.give(&staged, "A/new.bin", 70).unwrap();
        sizes.give(&staged, "A/unnamed.bin", 10).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(sizes.now.get("A/plain.bin"), Some(160 + 0x100));
        // Never less than the game gives it.
        assert_eq!(sizes.now.get("A/packed.bin"), Some(1024 + 0x180));
        assert_eq!(sizes.now.get("A/new.bin"), Some(96 + 0x180));
        assert_eq!(sizes.now.get("A/unnamed.bin"), None);
    }
}
