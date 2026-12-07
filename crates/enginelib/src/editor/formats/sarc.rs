// SARC archive reader (Nintendo's "SARC" format). Game packs (.pack/.pack.zs) and the zstd dictionary pack
// (Pack/ZsDic.pack.zs) are SARCs. Reader only for now. Layout: a SARC header, an SFAT node table (sorted file-name
// hashes + data ranges), and an SFNT name table of NUL-terminated names.

use std::collections::BTreeMap;

/// A parsed SARC archive (owns its bytes).
pub struct Sarc {
    data: Vec<u8>,
    files: BTreeMap<String, (usize, usize)>, // name -> [start, end) into `data`
}

impl Sarc {
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        let d = &data[..];
        if d.len() < 0x20 || &d[0..4] != b"SARC" {
            return Err("not a SARC archive".to_string());
        }
        let le = &d[6..8] == b"\xff\xfe";
        let rd16 = |o: usize| -> Result<u16, String> {
            let b: [u8; 2] = d.get(o..o + 2).ok_or("SARC truncated")?.try_into().unwrap();
            Ok(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
        };
        let rd32 = |o: usize| -> Result<u32, String> {
            let b: [u8; 4] = d.get(o..o + 4).ok_or("SARC truncated")?.try_into().unwrap();
            Ok(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
        };

        let hdr_len = rd16(4)? as usize;
        let data_off = rd32(12)? as usize;

        let sfat = hdr_len;
        if d.get(sfat..sfat + 4) != Some(b"SFAT") {
            return Err("SARC: missing SFAT".to_string());
        }
        let node_count = rd16(sfat + 6)? as usize;
        let nodes = sfat + 12;
        let sfnt = nodes + node_count * 16;
        if d.get(sfnt..sfnt + 4) != Some(b"SFNT") {
            return Err("SARC: missing SFNT".to_string());
        }
        let names_base = sfnt + 8;

        let mut files = BTreeMap::new();
        for i in 0..node_count {
            let e = nodes + i * 16;
            let attr = rd32(e + 4)?;
            let start = rd32(e + 8)? as usize;
            let end = rd32(e + 12)? as usize;
            let (s, en) = (data_off + start, data_off + end);
            if en > d.len() || s > en {
                return Err("SARC: file range out of bounds".to_string());
            }
            let name = if (attr >> 24) & 0xff != 0 {
                let off = names_base + (attr & 0x00ff_ffff) as usize * 4;
                let rel = d.get(off..).ok_or("SARC: name offset out of bounds")?;
                let n = rel.iter().position(|&b| b == 0).ok_or("SARC: unterminated name")?;
                String::from_utf8_lossy(&rel[..n]).into_owned()
            } else {
                // Nameless entry (hash only): key it by its name hash.
                format!("0x{:08x}", rd32(e)?)
            };
            files.insert(name, (s, en));
        }
        Ok(Sarc { data, files })
    }

    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.files.get(name).map(|&(s, e)| &self.data[s..e])
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal little-endian SARC with two named files, built by hand, round-trips through the reader.
    #[test]
    fn reads_a_handmade_sarc() {
        // Names (NUL-terminated, 4-byte aligned): "a.txt\0\0\0" (8), "bb.bin\0\0" (8).
        let names = b"a.txt\0\0\0bb.bin\0\0";
        let payload_a = b"hello";
        let payload_b = b"\x01\x02\x03\x04";
        let sfnt_len = 8 + names.len();
        let data_off = 0x14 + (12 + 2 * 16) + sfnt_len; // header + SFAT + SFNT
        let data_off = (data_off + 0xff) & !0xff; // some alignment, arbitrary

        let mut d = Vec::new();
        // SARC header (0x14)
        d.extend_from_slice(b"SARC");
        d.extend_from_slice(&0x14u16.to_le_bytes()); // header len
        d.extend_from_slice(&0xfeffu16.to_le_bytes()); // BOM (LE)
        d.extend_from_slice(&0u32.to_le_bytes()); // file size (unused by reader)
        d.extend_from_slice(&(data_off as u32).to_le_bytes());
        d.extend_from_slice(&0x0100u16.to_le_bytes()); // version
        d.extend_from_slice(&0u16.to_le_bytes()); // reserved
        // SFAT
        d.extend_from_slice(b"SFAT");
        d.extend_from_slice(&0x0cu16.to_le_bytes());
        d.extend_from_slice(&2u16.to_le_bytes()); // node count
        d.extend_from_slice(&0x65u32.to_le_bytes()); // hash key
        let name_off_words_a = 0u32;
        let name_off_words_b = 2u32; // "a.txt\0\0\0" is 8 bytes = 2 words
        // node a
        d.extend_from_slice(&0u32.to_le_bytes()); // name hash (unused here)
        d.extend_from_slice(&(0x0100_0000 | name_off_words_a).to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes()); // start
        d.extend_from_slice(&(payload_a.len() as u32).to_le_bytes()); // end
        // node b
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&(0x0100_0000 | name_off_words_b).to_le_bytes());
        d.extend_from_slice(&(payload_a.len() as u32).to_le_bytes());
        d.extend_from_slice(&((payload_a.len() + payload_b.len()) as u32).to_le_bytes());
        // SFNT
        d.extend_from_slice(b"SFNT");
        d.extend_from_slice(&0x08u16.to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(names);
        // data
        d.resize(data_off, 0);
        d.extend_from_slice(payload_a);
        d.extend_from_slice(payload_b);

        let sarc = Sarc::parse(d).expect("parse");
        assert_eq!(sarc.len(), 2);
        assert_eq!(sarc.get("a.txt"), Some(&payload_a[..]));
        assert_eq!(sarc.get("bb.bin"), Some(&payload_b[..]));
        assert_eq!(sarc.get("missing"), None);
    }
}
