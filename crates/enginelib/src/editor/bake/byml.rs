// BYML documents as the editor edits them: read with the game's iterator (profile/libs/byaml) into values it can change,
// and baked back into the game's files, which the game itself never writes. TotK's map files (bcett) and parameter files
// are BYML v7.


use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

use crate::profile::libs::byaml::{node, ByamlIter, R};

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

/// The node `iter` is, everything under it read, as the editor's document holds it.
fn document(iter: &ByamlIter) -> R<Byml> {
    if !iter.is_valid() {
        return Ok(Byml::Null);
    }
    let size = iter.get_size()?;
    if iter.is_type_array()? {
        (0..size).map(|i| value(iter, i)).collect::<R<_>>().map(Byml::Array)
    } else if iter.is_type_hash()? {
        let mut entries = BTreeMap::new();
        for i in 0..size {
            let (_, key) = iter.get_byaml_data_and_key_name(i)?;
            entries.insert(key.to_string(), value(iter, i)?);
        }
        Ok(Byml::Dict(entries))
    } else {
        Err(format!("BYML: unsupported container type {:#x}", iter.get_type()?))
    }
}

/// Entry `i` of a container.
fn value(iter: &ByamlIter, i: u32) -> R<Byml> {
    let data = iter.get_byaml_data_by_index(i)?;
    let v = data.get_value();
    let missing = || format!("BYML: entry {i} is not of its type");
    Ok(match data.get_type() {
        node::BOOL => Byml::Bool(v != 0),
        node::INT => Byml::I32(v as i32),
        node::FLOAT => Byml::F32(f32::from_bits(v)),
        node::UINT => Byml::U32(v),
        node::NULL => Byml::Null,
        node::STRING => Byml::String(iter.try_get_string_by_index(i)?.ok_or_else(missing)?.to_string()),
        node::INT64 => Byml::I64(iter.try_get_int64_by_index(i)?.ok_or_else(missing)?),
        node::UINT64 => Byml::U64(iter.try_get_uint64_by_index(i)?.ok_or_else(missing)?),
        node::DOUBLE => Byml::F64(iter.try_get_double_by_index(i)?.ok_or_else(missing)?),
        node::BINARY | node::BINARY_ALIGNED => Byml::Binary(iter.try_get_binary_by_index(i)?.ok_or_else(missing)?.to_vec()),
        ty => match iter.try_get_iter_by_index(i)? {
            Some(child) => document(&child)?,
            None => return Err(format!("BYML: unsupported value type {ty:#x}")),
        },
    })
}

/// Reads a whole document.
pub fn parse(data: &[u8]) -> R<Byml> {
    document(&ByamlIter::new(data)?)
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
}
