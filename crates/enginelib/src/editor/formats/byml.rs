// BYML (binary YAML) reader — Nintendo's config/serialization format. TotK's placement (bcett) and parameter files are
// BYML v7. The game parses BYML into its own runtime structs; for the File plane the editor needs to read/write the
// files themselves, which the game can't do, so this is our own license-clean implementation. Reader first; the writer
// (Save path) follows. Grounded in work/docs/MODULESYSTEM.md and verified against the game's own bcett files.
//
// Layout (little- or big-endian by the "YB"/"BY" magic): a 16-byte header (magic u16, version u16, and three u32
// offsets — the hash-key-name table, the string-value table, the root node — all absolute from file start). Containers
// start with a 4-byte header (u8 type, u24 count). Arrays (0xc0): count type-bytes, then 4-byte value slots after
// 4-byte alignment. Dictionaries (0xc1, or 0xc4 with a trailing remap table): 8-byte entries {u24 key-index, u8 type,
// u32 value}. String tables (0xc2): (count+1) u32 offsets relative to the node, then the strings. Inline value types
// (bool 0xd0, s32 0xd1, f32 0xd2, u32 0xd3, string-index 0xa0, null 0xff) sit in the 4-byte slot; 64-bit values (s64
// 0xd4, u64 0xd5, f64 0xd6) and binary (0xa1) are at a u32 absolute offset.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, PartialEq)]
pub enum Byml {
    Null,
    Bool(bool),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F32(f32),
    F64(f64),
    String(String),
    Binary(Vec<u8>),
    Array(Vec<Byml>),
    Dict(BTreeMap<String, Byml>),
    /// A v7 hash-array node (0x20..0x2f): integer-keyed entries.
    HashArray(Vec<(u64, Byml)>),
}

impl Byml {
    pub fn as_dict(&self) -> Option<&BTreeMap<String, Byml>> {
        match self { Byml::Dict(m) => Some(m), _ => None }
    }
    pub fn as_array(&self) -> Option<&[Byml]> {
        match self { Byml::Array(a) => Some(a), _ => None }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self { Byml::String(s) => Some(s), _ => None }
    }
    pub fn as_f32(&self) -> Option<f32> {
        match self { Byml::F32(v) => Some(*v), _ => None }
    }
    pub fn get(&self, key: &str) -> Option<&Byml> {
        self.as_dict().and_then(|m| m.get(key))
    }
}

struct Reader<'a> {
    d: &'a [u8],
    le: bool,
    keys: Vec<String>,    // hash-key-name table (dict keys)
    strings: Vec<String>, // string-value table (0xa0 values)
}

type R<T> = Result<T, String>;

pub fn parse(data: &[u8]) -> R<Byml> {
    if data.len() < 16 {
        return Err("BYML too short".into());
    }
    let le = match &data[0..2] {
        b"YB" => true,
        b"BY" => false,
        _ => return Err("not a BYML (bad magic)".into()),
    };
    let mut r = Reader { d: data, le, keys: Vec::new(), strings: Vec::new() };
    let key_off = r.u32(4)? as usize;
    let str_off = r.u32(8)? as usize;
    let root_off = r.u32(12)? as usize;
    r.keys = r.string_table(key_off)?;
    r.strings = r.string_table(str_off)?;
    if root_off == 0 {
        return Ok(Byml::Null);
    }
    r.container(root_off)
}

impl Reader<'_> {
    fn u8(&self, o: usize) -> R<u8> {
        self.d.get(o).copied().ok_or_else(|| "BYML truncated".into())
    }
    fn u24(&self, o: usize) -> R<u32> {
        let b = self.d.get(o..o + 3).ok_or("BYML truncated")?;
        Ok(if self.le {
            u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16
        } else {
            u32::from(b[2]) | u32::from(b[1]) << 8 | u32::from(b[0]) << 16
        })
    }
    fn u32(&self, o: usize) -> R<u32> {
        let b: [u8; 4] = self.d.get(o..o + 4).ok_or("BYML truncated")?.try_into().unwrap();
        Ok(if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }
    fn u64(&self, o: usize) -> R<u64> {
        let b: [u8; 8] = self.d.get(o..o + 8).ok_or("BYML truncated")?.try_into().unwrap();
        Ok(if self.le { u64::from_le_bytes(b) } else { u64::from_be_bytes(b) })
    }

    /// Parse a 0xc2 string table at `off` (offsets relative to `off`). off 0 = an empty table.
    fn string_table(&self, off: usize) -> R<Vec<String>> {
        if off == 0 {
            return Ok(Vec::new());
        }
        if self.u8(off)? != 0xc2 {
            return Err(format!("BYML: expected string table (0xc2) at {off:#x}"));
        }
        let count = self.u24(off + 1)? as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let a = off + self.u32(off + 4 + i * 4)? as usize;
            let b = off + self.u32(off + 4 + (i + 1) * 4)? as usize;
            let bytes = self.d.get(a..b).ok_or("BYML: string out of range")?;
            let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
            out.push(String::from_utf8_lossy(&bytes[..end]).into_owned());
        }
        Ok(out)
    }

    /// Parse a container node (array/dict/hash-array) at absolute offset `off`.
    fn container(&self, off: usize) -> R<Byml> {
        let typ = self.u8(off)?;
        let count = self.u24(off + 1)? as usize;
        match typ {
            0xc0 => {
                // Array: count type bytes, then 4-byte value slots after 4-byte alignment.
                let vals = off + 4 + align4(count);
                let mut out = Vec::with_capacity(count);
                for i in 0..count {
                    let t = self.u8(off + 4 + i)?;
                    out.push(self.value(t, vals + i * 4)?);
                }
                Ok(Byml::Array(out))
            }
            0xc1 | 0xc4 => {
                // Dictionary: 8-byte entries {u24 key index, u8 type, u32 value}. 0xc4 has a trailing remap table we
                // don't need for reading.
                let mut m = BTreeMap::new();
                for i in 0..count {
                    let e = off + 4 + i * 8;
                    let key_idx = self.u24(e)? as usize;
                    let t = self.u8(e + 3)?;
                    let key = self.keys.get(key_idx).cloned()
                        .ok_or_else(|| format!("BYML: dict key index {key_idx} out of range"))?;
                    m.insert(key, self.value(t, e + 4)?);
                }
                Ok(Byml::Dict(m))
            }
            0x20..=0x2f => {
                // Hash array: `count` pairs of {(type&0xf) hash u32 words, u32 value}, then `count` type bytes.
                let words = (typ & 0xf) as usize;
                let pair = (words + 1) * 4;
                let types_at = off + 4 + count * pair;
                let mut out = Vec::with_capacity(count);
                for i in 0..count {
                    let p = off + 4 + i * pair;
                    let mut hash = 0u64;
                    for w in 0..words {
                        hash |= u64::from(self.u32(p + w * 4)?) << (32 * w as u64);
                    }
                    let t = self.u8(types_at + i)?;
                    out.push((hash, self.value(t, p + words * 4)?));
                }
                Ok(Byml::HashArray(out))
            }
            other => Err(format!("BYML: unsupported container type {other:#x} at {off:#x}")),
        }
    }

    /// Parse a value whose 4-byte slot is at `slot` and whose type byte is `t`.
    fn value(&self, t: u8, slot: usize) -> R<Byml> {
        Ok(match t {
            0xa0 => {
                let idx = self.u32(slot)? as usize;
                Byml::String(self.strings.get(idx).cloned()
                    .ok_or_else(|| format!("BYML: string index {idx} out of range"))?)
            }
            0xd0 => Byml::Bool(self.u32(slot)? != 0),
            0xd1 => Byml::I32(self.u32(slot)? as i32),
            0xd2 => Byml::F32(f32::from_bits(self.u32(slot)?)),
            0xd3 => Byml::U32(self.u32(slot)?),
            0xff => Byml::Null,
            0xd4 => Byml::I64(self.u64(self.u32(slot)? as usize)? as i64),
            0xd5 => Byml::U64(self.u64(self.u32(slot)? as usize)?),
            0xd6 => Byml::F64(f64::from_bits(self.u64(self.u32(slot)? as usize)?)),
            0xa1 | 0xa2 => {
                let at = self.u32(slot)? as usize;
                let size = self.u32(at)? as usize;
                // 0xa2 stores a u32 alignment after the size, before the data.
                let data_at = if t == 0xa2 { at + 8 } else { at + 4 };
                Byml::Binary(self.d.get(data_at..data_at + size).ok_or("BYML: binary out of range")?.to_vec())
            }
            0xc0 | 0xc1 | 0xc4 | 0x20..=0x2f => self.container(self.u32(slot)? as usize)?,
            other => return Err(format!("BYML: unsupported value type {other:#x} at slot {slot:#x}")),
        })
    }
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

// ---------------------------------------------------------------------------
// Writer (the Save half): serialize a Byml value back to v7 bytes.
// ---------------------------------------------------------------------------

/// Serialize `root` to BYML (little-endian v7). Re-parses to an equal value; not necessarily byte-identical to the
/// game's own output (the game re-parses, so semantic equality is the correctness bar).
pub fn write(root: &Byml) -> Vec<u8> {
    // 1. Gather all dict keys and all string values, each byte-sorted + deduped into its table; index by position.
    let mut keyset = std::collections::BTreeSet::new();
    let mut strset = std::collections::BTreeSet::new();
    gather(root, &mut keyset, &mut strset);
    let keys: Vec<String> = keyset.into_iter().collect();
    let strs: Vec<String> = strset.into_iter().collect();
    let key_idx: BTreeMap<&str, u32> =
        keys.iter().enumerate().map(|(i, s)| (s.as_str(), i as u32)).collect();
    let str_idx: BTreeMap<&str, u32> =
        strs.iter().enumerate().map(|(i, s)| (s.as_str(), i as u32)).collect();

    let mut w = Writer { buf: vec![0u8; 16], keys: &key_idx, strs: &str_idx, written: HashMap::new() };
    w.buf[0..2].copy_from_slice(b"YB");
    w.buf[2..4].copy_from_slice(&7u16.to_le_bytes());
    let key_off = if keys.is_empty() { 0 } else { w.string_table(&keys) };
    let str_off = if strs.is_empty() { 0 } else { w.string_table(&strs) };
    w.align(4);
    let root_off = w.buf.len();
    w.node(root);
    w.buf[4..8].copy_from_slice(&(key_off as u32).to_le_bytes());
    w.buf[8..12].copy_from_slice(&(str_off as u32).to_le_bytes());
    w.buf[12..16].copy_from_slice(&(root_off as u32).to_le_bytes());
    w.buf
}

fn gather<'a>(
    b: &'a Byml,
    keys: &mut std::collections::BTreeSet<String>,
    strs: &mut std::collections::BTreeSet<String>,
) {
    match b {
        Byml::String(s) => {
            strs.insert(s.clone());
        }
        Byml::Array(a) => a.iter().for_each(|v| gather(v, keys, strs)),
        Byml::HashArray(a) => a.iter().for_each(|(_, v)| gather(v, keys, strs)),
        Byml::Dict(m) => {
            for (k, v) in m {
                keys.insert(k.clone());
                gather(v, keys, strs);
            }
        }
        _ => {}
    }
}

fn type_of(b: &Byml) -> u8 {
    match b {
        Byml::Null => 0xff,
        Byml::Bool(_) => 0xd0,
        Byml::I32(_) => 0xd1,
        Byml::F32(_) => 0xd2,
        Byml::U32(_) => 0xd3,
        Byml::I64(_) => 0xd4,
        Byml::U64(_) => 0xd5,
        Byml::F64(_) => 0xd6,
        Byml::String(_) => 0xa0,
        Byml::Binary(_) => 0xa1,
        Byml::Array(_) => 0xc0,
        Byml::Dict(_) => 0xc1,
        Byml::HashArray(_) => 0x21,
    }
}

fn inline(t: u8) -> bool {
    matches!(t, 0xa0 | 0xd0 | 0xd1 | 0xd2 | 0xd3 | 0xff)
}

struct Writer<'a> {
    buf: Vec<u8>,
    keys: &'a BTreeMap<&'a str, u32>,
    strs: &'a BTreeMap<&'a str, u32>,
    /// The nodes written so far, by hash, with their offsets: equal ones are written once, as the game's files have them.
    written: HashMap<u64, Vec<(&'a Byml, u32)>>,
}

/// Feeds a value to a hasher. Equal hashes of values the writer would write apart (0.0 and -0.0) are as good as ruled out.
fn hash_value(b: &Byml, h: &mut impl Hasher) {
    type_of(b).hash(h);
    match b {
        Byml::Null => {}
        Byml::Bool(v) => v.hash(h),
        Byml::I32(v) => v.hash(h),
        Byml::F32(v) => v.to_bits().hash(h),
        Byml::U32(v) => v.hash(h),
        Byml::I64(v) => v.hash(h),
        Byml::U64(v) => v.hash(h),
        Byml::F64(v) => v.to_bits().hash(h),
        Byml::String(v) => v.hash(h),
        Byml::Binary(v) => v.hash(h),
        Byml::Array(v) => {
            v.len().hash(h);
            v.iter().for_each(|x| hash_value(x, h));
        }
        Byml::Dict(v) => {
            v.len().hash(h);
            for (k, x) in v {
                k.hash(h);
                hash_value(x, h);
            }
        }
        Byml::HashArray(v) => {
            v.len().hash(h);
            for (k, x) in v {
                k.hash(h);
                hash_value(x, h);
            }
        }
    }
}

impl<'a> Writer<'a> {
    fn align(&mut self, a: usize) {
        while self.buf.len() % a != 0 {
            self.buf.push(0);
        }
    }

    fn string_table(&mut self, strs: &[String]) -> usize {
        let node = self.buf.len();
        self.buf.push(0xc2);
        self.buf.extend_from_slice(&(strs.len() as u32).to_le_bytes()[..3]);
        let start = 4 + (strs.len() + 1) * 4;
        let mut off = start;
        for s in strs {
            self.buf.extend_from_slice(&(off as u32).to_le_bytes());
            off += s.len() + 1;
        }
        self.buf.extend_from_slice(&(off as u32).to_le_bytes());
        for s in strs {
            self.buf.extend_from_slice(s.as_bytes());
            self.buf.push(0);
        }
        node
    }

    /// The inline 32-bit payload for an inline-typed value.
    fn inline_bits(&self, b: &Byml) -> u32 {
        match b {
            Byml::Null => 0,
            Byml::Bool(v) => *v as u32,
            Byml::I32(v) => *v as u32,
            Byml::F32(v) => v.to_bits(),
            Byml::U32(v) => *v,
            Byml::String(s) => self.strs[s.as_str()],
            _ => 0,
        }
    }

    /// Write the value for a slot at `slot`: inline values go in the slot; offset-typed values are appended and the
    /// slot gets their absolute offset.
    fn slot(&mut self, b: &'a Byml, slot: usize) {
        let t = type_of(b);
        if inline(t) {
            let bits = self.inline_bits(b);
            self.buf[slot..slot + 4].copy_from_slice(&bits.to_le_bytes());
        } else {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_value(b, &mut h);
            let hash = h.finish();
            let same = self.written.get(&hash).and_then(|v| v.iter().find(|(o, _)| *o == b)).map(|&(_, off)| off);
            let off = same.unwrap_or_else(|| {
                self.align(if matches!(t, 0xd4 | 0xd5 | 0xd6) { 8 } else { 4 });
                let off = self.buf.len() as u32;
                self.node(b);
                self.written.entry(hash).or_default().push((b, off));
                off
            });
            self.buf[slot..slot + 4].copy_from_slice(&off.to_le_bytes());
        }
    }

    /// Append an offset-typed node (container / 64-bit / binary) at the current end.
    fn node(&mut self, b: &'a Byml) {
        match b {
            Byml::Array(items) => {
                self.buf.push(0xc0);
                self.buf.extend_from_slice(&(items.len() as u32).to_le_bytes()[..3]);
                for it in items {
                    self.buf.push(type_of(it));
                }
                self.align(4);
                let base = self.buf.len();
                self.buf.resize(base + items.len() * 4, 0);
                for (i, it) in items.iter().enumerate() {
                    self.slot(it, base + i * 4);
                }
            }
            Byml::Dict(m) => {
                self.buf.push(0xc1);
                self.buf.extend_from_slice(&(m.len() as u32).to_le_bytes()[..3]);
                let base = self.buf.len();
                self.buf.resize(base + m.len() * 8, 0);
                // BTreeMap iterates keys in byte order == key-table index order, which the game binary-searches.
                for (i, (k, v)) in m.iter().enumerate() {
                    let e = base + i * 8;
                    let ki = self.keys[k.as_str()];
                    self.buf[e..e + 3].copy_from_slice(&ki.to_le_bytes()[..3]);
                    self.buf[e + 3] = type_of(v);
                    self.slot(v, e + 4);
                }
            }
            Byml::HashArray(items) => {
                // 1 hash word (0x21) if all keys fit u32, else 2 (0x22). Pair = (words+1) u32s: the hash then the value.
                let words = if items.iter().all(|(h, _)| *h <= u32::MAX as u64) { 1usize } else { 2 };
                self.buf.push(0x20 | words as u8);
                self.buf.extend_from_slice(&(items.len() as u32).to_le_bytes()[..3]);
                let pair = (words + 1) * 4;
                let base = self.buf.len();
                self.buf.resize(base + items.len() * pair, 0);
                for it in items {
                    self.buf.push(type_of(&it.1)); // type bytes follow the pairs
                }
                self.align(4);
                for (i, (hash, v)) in items.iter().enumerate() {
                    let p = base + i * pair;
                    for w in 0..words {
                        let word = (*hash >> (32 * w as u64)) as u32;
                        self.buf[p + w * 4..p + w * 4 + 4].copy_from_slice(&word.to_le_bytes());
                    }
                    self.slot(v, p + words * 4);
                }
            }
            Byml::I64(v) => self.buf.extend_from_slice(&v.to_le_bytes()),
            Byml::U64(v) => self.buf.extend_from_slice(&v.to_le_bytes()),
            Byml::F64(v) => self.buf.extend_from_slice(&v.to_bits().to_le_bytes()),
            Byml::Binary(bytes) => {
                self.buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                self.buf.extend_from_slice(bytes);
            }
            _ => {} // inline types never reach node()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 0xc2 string table node (offsets relative to the node start), appended to `d`; returns its file offset.
    fn write_string_table(d: &mut Vec<u8>, strs: &[&str]) -> usize {
        let node = d.len();
        d.push(0xc2);
        d.extend_from_slice(&(strs.len() as u32).to_le_bytes()[..3]); // u24 count
        let start = 4 + (strs.len() + 1) * 4; // strings begin after the (count+1) offsets
        let mut off = start;
        let mut offs = Vec::new();
        for s in strs {
            offs.push(off);
            off += s.len() + 1;
        }
        offs.push(off);
        for o in &offs {
            d.extend_from_slice(&(*o as u32).to_le_bytes());
        }
        for s in strs {
            d.extend_from_slice(s.as_bytes());
            d.push(0);
        }
        node
    }

    #[test]
    fn parses_a_handmade_byml() {
        // {"n": 7i32, "name": "hi"} as little-endian BYML v7, offsets computed from actual positions. Keys are
        // byte-sorted ("n" < "name"), as the format requires.
        let mut d = vec![0u8; 16];
        d[0..2].copy_from_slice(b"YB");
        d[2..4].copy_from_slice(&7u16.to_le_bytes());
        let key_off = write_string_table(&mut d, &["n", "name"]);
        let str_off = write_string_table(&mut d, &["hi"]);
        let root_off = d.len();
        d.extend_from_slice(&[0xc1, 2, 0, 0]); // dict, 2 entries
        d.extend_from_slice(&[0, 0, 0, 0xd1]); // key idx 0 ("n"), I32
        d.extend_from_slice(&7i32.to_le_bytes());
        d.extend_from_slice(&[1, 0, 0, 0xa0]); // key idx 1 ("name"), string
        d.extend_from_slice(&0u32.to_le_bytes()); // string idx 0 ("hi")
        d[4..8].copy_from_slice(&(key_off as u32).to_le_bytes());
        d[8..12].copy_from_slice(&(str_off as u32).to_le_bytes());
        d[12..16].copy_from_slice(&(root_off as u32).to_le_bytes());

        let b = parse(&d).expect("parse");
        assert_eq!(b.get("n"), Some(&Byml::I32(7)));
        assert_eq!(b.get("name").and_then(Byml::as_str), Some("hi"));
    }

    /// Against a real game file when NXPORT_BYML_TEST points to a decompressed bcett: root is a dict with an "Actors"
    /// array whose entries carry Gyaml + Translate. Skipped unless the env var is set (no game data in the repo).
    #[test]
    fn parses_a_real_bcett_when_present() {
        let Ok(path) = std::env::var("NXPORT_BYML_TEST") else { return };
        let data = std::fs::read(&path).expect("read test file");
        let root = parse(&data).expect("parse bcett");
        let actors = root.get("Actors").and_then(Byml::as_array).expect("Actors array");
        assert!(!actors.is_empty(), "no actors");
        let first = &actors[0];
        assert!(first.get("Gyaml").and_then(Byml::as_str).is_some(), "actor has Gyaml");
        let t = first.get("Translate").and_then(Byml::as_array).expect("Translate");
        assert_eq!(t.len(), 3, "Translate is xyz");
        assert!(t[0].as_f32().is_some(), "Translate is floats");
        eprintln!("[byml test] {} actors; first Gyaml={:?}", actors.len(),
            first.get("Gyaml").and_then(Byml::as_str));
    }

    #[test]
    fn write_round_trips_synthetic() {
        let mut inner = BTreeMap::new();
        inner.insert("Gyaml".to_string(), Byml::String("FldObj_Test".to_string()));
        inner.insert("Hash".to_string(), Byml::U64(0x0100_2000_3000_4000));
        inner.insert("SRTHash".to_string(), Byml::U32(0xdeadbeef));
        inner.insert(
            "Translate".to_string(),
            Byml::Array(vec![Byml::F32(1.5), Byml::F32(-2.0), Byml::F32(3.25)]),
        );
        inner.insert("Bakeable".to_string(), Byml::Bool(true));
        let mut root = BTreeMap::new();
        root.insert("Actors".to_string(), Byml::Array(vec![Byml::Dict(inner)]));
        let v = Byml::Dict(root);
        let bytes = write(&v);
        let back = parse(&bytes).expect("re-parse");
        assert_eq!(back, v, "write/parse round trip");
    }

    /// The real file survives a parse -> write -> parse round trip with equal values (the correctness bar for the
    /// writer; byte-identical output is not required since the game re-parses).
    #[test]
    fn write_round_trips_real_bcett_when_present() {
        let Ok(path) = std::env::var("NXPORT_BYML_TEST") else { return };
        let data = std::fs::read(&path).expect("read");
        let a = parse(&data).expect("parse 1");
        let bytes = write(&a);
        let b = parse(&bytes).expect("parse 2");
        assert_eq!(a, b, "real bcett round trip");
        eprintln!("[byml rt] original {} bytes -> rewritten {} bytes, values equal", data.len(), bytes.len());
    }
}
