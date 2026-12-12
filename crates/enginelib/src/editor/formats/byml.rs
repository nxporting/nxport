// BYML, Nintendo's binary documents: TotK's map files (bcett) and parameter files are BYML v7. The editor reads them with
// the game's iterator classes into a document it can edit, and writes them, which the game never does.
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

type R<T> = Result<T, String>;

// The game's BYML iterator: the classes the game compiles into each of its readers (ByamlIter and the iterators of its
// containers), as their family names them.

/// A node's type tag.
mod node {
    pub const STRING: u8 = 0xa0;
    pub const BINARY: u8 = 0xa1;
    pub const BINARY_ALIGNED: u8 = 0xa2;
    pub const ARRAY: u8 = 0xc0;
    pub const HASH: u8 = 0xc1;
    pub const STRING_TABLE: u8 = 0xc2;
    pub const HASH_REMAPPED: u8 = 0xc4;
    pub const BOOL: u8 = 0xd0;
    pub const INT: u8 = 0xd1;
    pub const FLOAT: u8 = 0xd2;
    pub const UINT: u8 = 0xd3;
    pub const INT64: u8 = 0xd4;
    pub const UINT64: u8 = 0xd5;
    pub const DOUBLE: u8 = 0xd6;
    pub const NULL: u8 = 0xff;
}

/// Reads the document's words in its own byte order ("YB" little-endian, "BY" big-endian: inverted).
#[derive(Clone, Copy)]
struct Bytes<'a> {
    data: &'a [u8],
    invert: bool,
}

impl<'a> Bytes<'a> {
    fn u8(&self, at: usize) -> R<u8> {
        self.data.get(at).copied().ok_or_else(|| "BYML truncated".into())
    }
    fn u24(&self, at: usize) -> R<u32> {
        let b = self.data.get(at..at + 3).ok_or("BYML truncated")?;
        Ok(if self.invert {
            u32::from(b[2]) | u32::from(b[1]) << 8 | u32::from(b[0]) << 16
        } else {
            u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16
        })
    }
    fn u32(&self, at: usize) -> R<u32> {
        let b: [u8; 4] = self.data.get(at..at + 4).ok_or("BYML truncated")?.try_into().unwrap();
        Ok(if self.invert { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }
    fn u64(&self, at: usize) -> R<u64> {
        let b: [u8; 8] = self.data.get(at..at + 8).ok_or("BYML truncated")?.try_into().unwrap();
        Ok(if self.invert { u64::from_be_bytes(b) } else { u64::from_le_bytes(b) })
    }
    /// The NUL-terminated string at `at`.
    fn cstr(self, at: usize) -> R<&'a str> {
        let rest = self.data.get(at..).ok_or("BYML: string out of range")?;
        let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
        std::str::from_utf8(&rest[..end]).map_err(|_| "BYML: string is not UTF-8".into())
    }
}

/// The document's header: its tag, version, and where its key table, string table and root are.
struct ByamlHeader<'a>(Bytes<'a>);

impl<'a> ByamlHeader<'a> {
    fn new(data: &'a [u8]) -> R<Self> {
        let invert = match data.get(0..2) {
            Some(b"YB") => false,
            Some(b"BY") => true,
            _ => return Err("not a BYML (bad magic)".into()),
        };
        if data.len() < 16 {
            return Err("BYML too short".into());
        }
        Ok(ByamlHeader(Bytes { data, invert }))
    }
    fn is_invert_order(&self) -> bool {
        self.0.invert
    }
    fn get_hash_key_table_offset(&self) -> R<u32> {
        self.0.u32(4)
    }
    fn get_string_table_offset(&self) -> R<u32> {
        self.0.u32(8)
    }
    fn get_data_offset(&self) -> R<u32> {
        self.0.u32(12)
    }
}

/// A container's header: its type and count.
struct ByamlContainerHeader<'a> {
    bytes: Bytes<'a>,
    at: usize,
}

impl ByamlContainerHeader<'_> {
    fn get_type(&self) -> R<u8> {
        self.bytes.u8(self.at)
    }
    fn get_count(&self) -> R<u32> {
        self.bytes.u24(self.at + 1)
    }
}

/// A value: its type and its 32-bit slot (the value itself, or where it is).
#[derive(Clone, Copy, Default)]
struct ByamlData {
    ty: u8,
    value: u32,
}

/// A hash's entry: its key (an index into the key table), type and slot.
struct ByamlHashPair {
    key: u32,
    ty: u8,
    value: u32,
}

/// The entries of an array: their types, then their slots after 4-byte alignment.
struct ByamlArrayIter<'a> {
    bytes: Bytes<'a>,
    at: usize,
}

impl ByamlArrayIter<'_> {
    fn get_size(&self) -> R<u32> {
        ByamlContainerHeader { bytes: self.bytes, at: self.at }.get_count()
    }
    fn get_type_table(&self) -> usize {
        self.at + 4
    }
    fn get_data_table(&self) -> R<usize> {
        Ok(self.get_type_table() + (self.get_size()? as usize + 3) / 4 * 4)
    }
    fn get_data_by_index(&self, index: u32) -> R<ByamlData> {
        let ty = self.bytes.u8(self.get_type_table() + index as usize)?;
        Ok(ByamlData { ty, value: self.bytes.u32(self.get_data_table()? + index as usize * 4)? })
    }
}

/// The entries of a hash: pairs sorted by key, each {u24 key index, u8 type, u32 slot}.
struct ByamlHashIter<'a> {
    bytes: Bytes<'a>,
    at: usize,
}

impl ByamlHashIter<'_> {
    fn get_pair_table(&self) -> usize {
        self.at + 4
    }
    fn get_pair_by_index(&self, index: u32) -> R<ByamlHashPair> {
        let at = self.get_pair_table() + index as usize * 8;
        Ok(ByamlHashPair { key: self.bytes.u24(at)?, ty: self.bytes.u8(at + 3)?, value: self.bytes.u32(at + 4)? })
    }
    fn get_data_by_index(&self, index: u32) -> R<ByamlData> {
        let pair = self.get_pair_by_index(index)?;
        Ok(ByamlData { ty: pair.ty, value: pair.value })
    }
}

/// A node of a document, and the document's tables.
#[derive(Clone, Copy)]
pub struct ByamlIter<'a> {
    bytes: Bytes<'a>,
    keys: usize,
    strings: usize,
    node: usize,
}

impl<'a> ByamlIter<'a> {
    /// The document's root.
    pub fn new(data: &'a [u8]) -> R<Self> {
        let header = ByamlHeader::new(data)?;
        let bytes = Bytes { data, invert: header.is_invert_order() };
        Ok(ByamlIter {
            bytes,
            keys: header.get_hash_key_table_offset()? as usize,
            strings: header.get_string_table_offset()? as usize,
            node: header.get_data_offset()? as usize,
        })
    }

    pub fn is_valid(&self) -> bool {
        self.node != 0
    }

    fn get_type(&self) -> R<u8> {
        ByamlContainerHeader { bytes: self.bytes, at: self.node }.get_type()
    }

    pub fn is_type_hash(&self) -> R<bool> {
        Ok(self.is_valid() && matches!(self.get_type()?, node::HASH | node::HASH_REMAPPED))
    }

    pub fn is_type_array(&self) -> R<bool> {
        Ok(self.is_valid() && self.get_type()? == node::ARRAY)
    }

    pub fn get_size(&self) -> R<u32> {
        if !self.is_valid() {
            return Ok(0);
        }
        ByamlContainerHeader { bytes: self.bytes, at: self.node }.get_count()
    }

    fn hash(&self) -> ByamlHashIter<'a> {
        ByamlHashIter { bytes: self.bytes, at: self.node }
    }

    fn array(&self) -> ByamlArrayIter<'a> {
        ByamlArrayIter { bytes: self.bytes, at: self.node }
    }

    /// String `index` of the string table at `table` (offsets from the table's start).
    fn table_string(&self, table: usize, index: u32) -> R<&'a str> {
        if table == 0 {
            return Err(format!("BYML: string {index} of an empty table"));
        }
        let header = ByamlContainerHeader { bytes: self.bytes, at: table };
        if header.get_type()? != node::STRING_TABLE || index >= header.get_count()? {
            return Err(format!("BYML: string {index} out of range"));
        }
        let at = table + self.bytes.u32(table + 4 + index as usize * 4)? as usize;
        self.bytes.cstr(at)
    }

    pub fn get_key_name(&self, key: u32) -> R<&'a str> {
        self.table_string(self.keys, key)
    }

    fn get_byaml_data_by_index(&self, index: u32) -> R<ByamlData> {
        if self.is_type_array()? {
            self.array().get_data_by_index(index)
        } else {
            self.hash().get_data_by_index(index)
        }
    }

    fn get_byaml_data_and_key_name(&self, index: u32) -> R<(ByamlData, &'a str)> {
        let pair = self.hash().get_pair_by_index(index)?;
        Ok((ByamlData { ty: pair.ty, value: pair.value }, self.get_key_name(pair.key)?))
    }

    /// The container a value is, as an iterator over it.
    fn iter_of(&self, data: ByamlData) -> Option<ByamlIter<'a>> {
        matches!(data.ty, node::ARRAY | node::HASH | node::HASH_REMAPPED)
            .then_some(ByamlIter { node: data.value as usize, ..*self })
    }

    /// A value as the editor's document holds it.
    fn value(&self, data: ByamlData) -> R<Byml> {
        let b = self.bytes;
        let at = data.value as usize;
        Ok(match data.ty {
            node::STRING => Byml::String(self.table_string(self.strings, data.value)?.to_string()),
            node::BOOL => Byml::Bool(data.value != 0),
            node::INT => Byml::I32(data.value as i32),
            node::FLOAT => Byml::F32(f32::from_bits(data.value)),
            node::UINT => Byml::U32(data.value),
            node::NULL => Byml::Null,
            node::INT64 => Byml::I64(b.u64(at)? as i64),
            node::UINT64 => Byml::U64(b.u64(at)?),
            node::DOUBLE => Byml::F64(f64::from_bits(b.u64(at)?)),
            node::BINARY | node::BINARY_ALIGNED => {
                let size = b.u32(at)? as usize;
                // The aligned kind has its alignment after the size, before the data.
                let from = if data.ty == node::BINARY_ALIGNED { at + 8 } else { at + 4 };
                Byml::Binary(b.data.get(from..from + size).ok_or("BYML: binary out of range")?.to_vec())
            }
            _ => match self.iter_of(data) {
                Some(iter) => iter.document()?,
                None => return Err(format!("BYML: unsupported value type {:#x}", data.ty)),
            },
        })
    }

    /// The node as the editor's document holds it, everything under it read.
    pub fn document(&self) -> R<Byml> {
        if !self.is_valid() {
            return Ok(Byml::Null);
        }
        if self.is_type_array()? {
            (0..self.get_size()?).map(|i| self.value(self.get_byaml_data_by_index(i)?)).collect::<R<_>>().map(Byml::Array)
        } else if self.is_type_hash()? {
            let mut entries = BTreeMap::new();
            for i in 0..self.get_size()? {
                let (data, key) = self.get_byaml_data_and_key_name(i)?;
                entries.insert(key.to_string(), self.value(data)?);
            }
            Ok(Byml::Dict(entries))
        } else {
            Err(format!("BYML: unsupported container type {:#x}", self.get_type()?))
        }
    }
}

/// Reads a whole document.
pub fn parse(data: &[u8]) -> R<Byml> {
    ByamlIter::new(data)?.document()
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
