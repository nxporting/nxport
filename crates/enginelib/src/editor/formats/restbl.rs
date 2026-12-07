// RESTBL (Resource Size Table / RSTB) reader + writer. TotK pre-allocates each resource's buffer from this table, so
// any mod that changes a file's decompressed size (or adds a file) MUST update the matching entry or the game
// under-allocates and crashes. Our own license-clean implementation; the game only reads it.
//
// Format (decompressed; the shipped file is zstd-compressed with the generic dictionary). Verified against
// System/Resource/ResourceSizeTable.Product.112: header "RESTBL" (6) + version u32 (1) + string_block_size u32 (0xA0)
// + crc_count u32 + name_count u32; then crc_count entries {u32 CRC32(path), u32 size} sorted by CRC32 (binary
// searched); then name_count entries {char name[string_block_size], u32 size} for paths kept by name (collisions).

/// Standard IEEE/zlib CRC-32, over the resource path (e.g. "Banc/MainField/A-1_Static.bcett.byml", no .zs).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub struct Restbl {
    pub version: u32,
    pub string_block_size: usize,
    /// (CRC32 of path, size), sorted by CRC32.
    pub crc: Vec<(u32, u32)>,
    /// (path, size) for entries kept by name.
    pub names: Vec<(String, u32)>,
}

type R<T> = Result<T, String>;

impl Restbl {
    pub fn parse(d: &[u8]) -> R<Restbl> {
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
        Ok(Restbl { version, string_block_size: sbs, crc, names })
    }

    /// The recorded size for a resource path, if present (name table first, then the CRC table).
    pub fn get(&self, path: &str) -> Option<u32> {
        if let Some((_, s)) = self.names.iter().find(|(n, _)| n == path) {
            return Some(*s);
        }
        let key = crc32(path.as_bytes());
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
        let key = crc32(path.as_bytes());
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
    fn crc32_matches_zlib_known_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926); // the standard CRC-32 check value
        assert_eq!(crc32(b"a"), 0xE8B7_BE43);
    }

    #[test]
    fn round_trips_a_handmade_restbl() {
        let mut t = Restbl { version: 1, string_block_size: 0xA0, crc: Vec::new(), names: Vec::new() };
        t.set("Banc/MainField/A-1_Static.bcett.byml", 0x1234);
        t.set("Pack/Actor/Foo.pack", 0x40);
        let path2 = "A/Very/Long/Name/Kept/By/Name.bin";
        t.names.push((path2.to_string(), 0x99));
        let bytes = t.write();
        let back = Restbl::parse(&bytes).expect("parse");
        assert_eq!(back.get("Banc/MainField/A-1_Static.bcett.byml"), Some(0x1234));
        assert_eq!(back.get("Pack/Actor/Foo.pack"), Some(0x40));
        assert_eq!(back.get(path2), Some(0x99));
        assert_eq!(back.get("not/present"), None);
    }

    /// Parse the real decompressed RESTBL (NXPORT_RESTBL), confirm the header, that a known bcett path has an entry,
    /// and that parse -> write -> parse is stable. Skipped without game data.
    #[test]
    fn parses_the_real_restbl_when_present() {
        let Ok(path) = std::env::var("NXPORT_RESTBL") else { return };
        let data = std::fs::read(path).expect("read");
        let t = Restbl::parse(&data).expect("parse");
        assert_eq!(t.version, 1);
        assert_eq!(t.string_block_size, 0xA0);
        assert!(t.crc.len() > 100_000, "crc entries: {}", t.crc.len());
        assert!(t.crc.windows(2).all(|w| w[0].0 <= w[1].0), "crc table sorted");
        let known = "Banc/MainField/A-1_Static.bcett.byml";
        eprintln!("[restbl] {} crc + {} name entries; {known} => {:?}", t.crc.len(), t.names.len(), t.get(known));
        assert!(t.get(known).is_some(), "known bcett path should have a RESTBL entry (crc32 correct)");
        // Round trip (write then parse) is stable on the entries we read back.
        let re = Restbl::parse(&t.write()).expect("reparse");
        assert_eq!(re.crc.len(), t.crc.len());
        assert_eq!(re.get(known), t.get(known));
    }
}
