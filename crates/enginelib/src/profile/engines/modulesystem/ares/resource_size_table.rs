// ResourceSizeTable (System/Resource/ResourceSizeTable.Product.<version>.rsizetable): the resource system makes each
// file's buffer as large as this table says, so a file made larger (or added) needs its entry raised, or the game fails
// loading it. The game only reads the table; it is written here as the development tools wrote it.
//
// Format (decompressed; the shipped file is zstd-compressed with the generic dictionary): header "RESTBL" (6) +
// version u32 (1) + string_block_size u32 (0xA0)
// + crc_count u32 + name_count u32; then crc_count entries {u32 CRC32(path), u32 size} sorted by CRC32 (binary
// searched); then name_count entries {char name[string_block_size], u32 size} for paths kept by name (collisions).

use crate::profile::libs::sead_hash_crc32::calc_hash;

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
}
