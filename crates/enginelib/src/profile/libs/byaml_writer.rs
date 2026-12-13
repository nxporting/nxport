// A BYML writer in the shape of Nintendo's byaml library's writing half (as Splatoon 2 has it; TotK does not): ByamlWriter and its
// containers and data, named as the library names them (Lp::Utl::ByamlWriter, ByamlWriterHash, ByamlWriterArray,
// ByamlWriterStringTable, ...). A writer is filled by pushing containers and adding values, then written out as a
// little-endian version 7 document, which the game reads with its iterator (byaml.rs).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

/// ByamlWriterData: one value of a document.
#[derive(Debug, Clone, PartialEq)]
pub enum ByamlWriterData {
    Null,
    Bool(bool),
    Int(i32),
    UInt(u32),
    Float(f32),
    String(String),
    Int64(i64),
    UInt64(u64),
    Double(f64),
    Binary(Vec<u8>),
    Array(ByamlWriterArray),
    Hash(ByamlWriterHash),
}

/// ByamlWriterArray: values in order.
pub type ByamlWriterArray = Vec<ByamlWriterData>;

/// ByamlWriterHash: values by key, kept in the key order the document stores them in (bytewise).
pub type ByamlWriterHash = BTreeMap<String, ByamlWriterData>;

impl ByamlWriterData {
    fn type_code(&self) -> u8 {
        match self {
            ByamlWriterData::Null => 0xff,
            ByamlWriterData::Bool(_) => 0xd0,
            ByamlWriterData::Int(_) => 0xd1,
            ByamlWriterData::Float(_) => 0xd2,
            ByamlWriterData::UInt(_) => 0xd3,
            ByamlWriterData::Int64(_) => 0xd4,
            ByamlWriterData::UInt64(_) => 0xd5,
            ByamlWriterData::Double(_) => 0xd6,
            ByamlWriterData::String(_) => 0xa0,
            ByamlWriterData::Binary(_) => 0xa1,
            ByamlWriterData::Array(_) => 0xc0,
            ByamlWriterData::Hash(_) => 0xc1,
        }
    }

    /// Whether the value sits in its 4-byte slot (else the slot holds where it is).
    fn is_inline(&self) -> bool {
        matches!(self.type_code(), 0xa0 | 0xd0 | 0xd1 | 0xd2 | 0xd3 | 0xff)
    }

    /// ByamlWriterBigData: the 64-bit values, aligned to 8.
    fn is_big_data(&self) -> bool {
        matches!(self.type_code(), 0xd4 | 0xd5 | 0xd6)
    }
}

/// ByamlWriter: the document being built, and the containers pushed and not yet popped.
#[derive(Default)]
pub struct ByamlWriter {
    root: Option<ByamlWriterData>,
    /// The open containers, each with the key it goes under in its parent (none in an array or at the root).
    stack: Vec<(Option<String>, ByamlWriterData)>,
}

impl ByamlWriter {
    pub fn new() -> ByamlWriter {
        ByamlWriter::default()
    }

    /// A document whose root is `data`, written as is.
    pub fn of(data: ByamlWriterData) -> ByamlWriter {
        ByamlWriter { root: Some(data), stack: Vec::new() }
    }

    /// Opens a hash, under `key` in the hash open now (none in an array or at the root).
    pub fn push_hash(&mut self, key: Option<&str>) {
        self.stack.push((key.map(str::to_string), ByamlWriterData::Hash(ByamlWriterHash::new())));
    }

    /// Opens an array, under `key` in the hash open now (none in an array or at the root).
    pub fn push_array(&mut self, key: Option<&str>) {
        self.stack.push((key.map(str::to_string), ByamlWriterData::Array(ByamlWriterArray::new())));
    }

    /// Closes the container opened last: it is added to the one open before it, or becomes the root.
    pub fn pop(&mut self) {
        if let Some((key, data)) = self.stack.pop() {
            match self.stack.last_mut() {
                Some(_) => self.add(key.as_deref(), data),
                None => self.root = Some(data),
            }
        }
    }

    pub fn add_null(&mut self, key: Option<&str>) {
        self.add(key, ByamlWriterData::Null);
    }

    pub fn add_bool(&mut self, key: Option<&str>, value: bool) {
        self.add(key, ByamlWriterData::Bool(value));
    }

    pub fn add_int(&mut self, key: Option<&str>, value: i32) {
        self.add(key, ByamlWriterData::Int(value));
    }

    pub fn add_uint(&mut self, key: Option<&str>, value: u32) {
        self.add(key, ByamlWriterData::UInt(value));
    }

    pub fn add_float(&mut self, key: Option<&str>, value: f32) {
        self.add(key, ByamlWriterData::Float(value));
    }

    pub fn add_int64(&mut self, key: Option<&str>, value: i64) {
        self.add(key, ByamlWriterData::Int64(value));
    }

    pub fn add_uint64(&mut self, key: Option<&str>, value: u64) {
        self.add(key, ByamlWriterData::UInt64(value));
    }

    pub fn add_double(&mut self, key: Option<&str>, value: f64) {
        self.add(key, ByamlWriterData::Double(value));
    }

    pub fn add_string(&mut self, key: Option<&str>, value: &str) {
        self.add(key, ByamlWriterData::String(value.to_string()));
    }

    pub fn add_binary(&mut self, key: Option<&str>, value: &[u8]) {
        self.add(key, ByamlWriterData::Binary(value.to_vec()));
    }

    /// Adds `data` to the container open now: by `key` to a hash, in order to an array.
    pub fn add(&mut self, key: Option<&str>, data: ByamlWriterData) {
        match self.stack.last_mut() {
            Some((_, ByamlWriterData::Hash(h))) => {
                h.insert(key.unwrap_or_default().to_string(), data);
            }
            Some((_, ByamlWriterData::Array(a))) => a.push(data),
            _ => self.root = Some(data),
        }
    }

    /// The document as bytes: header, key table, string table, then the root and what it holds. Equal containers and
    /// 64-bit values are written once and shared, as the game's files have them.
    pub fn write(&self) -> Vec<u8> {
        let root = self.root.clone().unwrap_or(ByamlWriterData::Null);
        // A document's root is a container; a lone value is held by an array of one.
        let root = if root.is_inline() || root.is_big_data() { ByamlWriterData::Array(vec![root]) } else { root };
        let (mut keys, mut strings) = (ByamlWriterStringTable::default(), ByamlWriterStringTable::default());
        gather(&root, &mut keys, &mut strings);
        let mut w = Stream { buf: vec![0u8; 16], keys: keys.index(), strings: strings.index(), written: HashMap::new() };
        w.buf[0..2].copy_from_slice(b"YB");
        w.buf[2..4].copy_from_slice(&7u16.to_le_bytes());
        let key_at = keys.write(&mut w.buf);
        let string_at = strings.write(&mut w.buf);
        w.align(4);
        let root_at = w.buf.len();
        w.container(&root);
        w.buf[4..8].copy_from_slice(&(key_at as u32).to_le_bytes());
        w.buf[8..12].copy_from_slice(&(string_at as u32).to_le_bytes());
        w.buf[12..16].copy_from_slice(&(root_at as u32).to_le_bytes());
        w.buf
    }
}

/// ByamlWriterStringTable: the keys or the strings of a document, sorted bytewise, each written once.
#[derive(Default)]
struct ByamlWriterStringTable(BTreeSet<String>);

impl ByamlWriterStringTable {
    fn add(&mut self, s: &str) {
        if !self.0.contains(s) {
            self.0.insert(s.to_string());
        }
    }

    fn index(&self) -> HashMap<String, u32> {
        self.0.iter().enumerate().map(|(i, s)| (s.clone(), i as u32)).collect()
    }

    /// Appends the table (a 0xc2 node: count, offsets from the node, the strings); returns where it is, 0 if empty.
    fn write(&self, buf: &mut Vec<u8>) -> usize {
        if self.0.is_empty() {
            return 0;
        }
        let node = buf.len();
        buf.push(0xc2);
        buf.extend_from_slice(&(self.0.len() as u32).to_le_bytes()[..3]);
        let mut at = 4 + (self.0.len() + 1) * 4;
        for s in &self.0 {
            buf.extend_from_slice(&(at as u32).to_le_bytes());
            at += s.len() + 1;
        }
        buf.extend_from_slice(&(at as u32).to_le_bytes());
        for s in &self.0 {
            buf.extend_from_slice(s.as_bytes());
            buf.push(0);
        }
        node
    }
}

fn gather(data: &ByamlWriterData, keys: &mut ByamlWriterStringTable, strings: &mut ByamlWriterStringTable) {
    match data {
        ByamlWriterData::String(s) => strings.add(s),
        ByamlWriterData::Array(a) => a.iter().for_each(|v| gather(v, keys, strings)),
        ByamlWriterData::Hash(h) => {
            for (k, v) in h {
                keys.add(k);
                gather(v, keys, strings);
            }
        }
        _ => {}
    }
}

/// Feeds a value to a hasher, for finding equal values already written.
fn hash_data(data: &ByamlWriterData, h: &mut impl Hasher) {
    data.type_code().hash(h);
    match data {
        ByamlWriterData::Null => {}
        ByamlWriterData::Bool(v) => v.hash(h),
        ByamlWriterData::Int(v) => v.hash(h),
        ByamlWriterData::Float(v) => v.to_bits().hash(h),
        ByamlWriterData::UInt(v) => v.hash(h),
        ByamlWriterData::Int64(v) => v.hash(h),
        ByamlWriterData::UInt64(v) => v.hash(h),
        ByamlWriterData::Double(v) => v.to_bits().hash(h),
        ByamlWriterData::String(v) => v.hash(h),
        ByamlWriterData::Binary(v) => v.hash(h),
        ByamlWriterData::Array(v) => {
            v.len().hash(h);
            v.iter().for_each(|x| hash_data(x, h));
        }
        ByamlWriterData::Hash(v) => {
            v.len().hash(h);
            for (k, x) in v {
                k.hash(h);
                hash_data(x, h);
            }
        }
    }
}

/// The bytes being written, the tables' indices, and the nodes written so far (by hash, with where they are).
struct Stream<'a> {
    buf: Vec<u8>,
    keys: HashMap<String, u32>,
    strings: HashMap<String, u32>,
    written: HashMap<u64, Vec<(&'a ByamlWriterData, u32)>>,
}

impl<'a> Stream<'a> {
    fn align(&mut self, to: usize) {
        while self.buf.len() % to != 0 {
            self.buf.push(0);
        }
    }

    /// The 32 bits of a value that sits in its slot.
    fn inline_bits(&self, data: &ByamlWriterData) -> u32 {
        match data {
            ByamlWriterData::Bool(v) => *v as u32,
            ByamlWriterData::Int(v) => *v as u32,
            ByamlWriterData::Float(v) => v.to_bits(),
            ByamlWriterData::UInt(v) => *v,
            ByamlWriterData::String(s) => self.strings[s],
            _ => 0,
        }
    }

    /// Fills the slot at `slot` for `data`: the value itself, or where it is written (once for equal values).
    fn slot(&mut self, data: &'a ByamlWriterData, slot: usize) {
        let bits = if data.is_inline() {
            self.inline_bits(data)
        } else {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_data(data, &mut h);
            let hash = h.finish();
            let same = self.written.get(&hash).and_then(|v| v.iter().find(|(d, _)| *d == data)).map(|&(_, at)| at);
            same.unwrap_or_else(|| {
                self.align(if data.is_big_data() { 8 } else { 4 });
                let at = self.buf.len() as u32;
                self.container(data);
                self.written.entry(hash).or_default().push((data, at));
                at
            })
        };
        self.buf[slot..slot + 4].copy_from_slice(&bits.to_le_bytes());
    }

    /// Appends a container, a 64-bit value or binary data at the end.
    fn container(&mut self, data: &'a ByamlWriterData) {
        match data {
            ByamlWriterData::Array(items) => {
                self.buf.push(0xc0);
                self.buf.extend_from_slice(&(items.len() as u32).to_le_bytes()[..3]);
                self.buf.extend(items.iter().map(ByamlWriterData::type_code));
                self.align(4);
                let base = self.buf.len();
                self.buf.resize(base + items.len() * 4, 0);
                for (i, item) in items.iter().enumerate() {
                    self.slot(item, base + i * 4);
                }
            }
            ByamlWriterData::Hash(pairs) => {
                self.buf.push(0xc1);
                self.buf.extend_from_slice(&(pairs.len() as u32).to_le_bytes()[..3]);
                let base = self.buf.len();
                self.buf.resize(base + pairs.len() * 8, 0);
                // In key order, which is the key table's: the game finds a key by bisection.
                for (i, (key, value)) in pairs.iter().enumerate() {
                    let pair = base + i * 8;
                    let index = self.keys[key];
                    self.buf[pair..pair + 3].copy_from_slice(&index.to_le_bytes()[..3]);
                    self.buf[pair + 3] = value.type_code();
                    self.slot(value, pair + 4);
                }
            }
            ByamlWriterData::Int64(v) => self.buf.extend_from_slice(&v.to_le_bytes()),
            ByamlWriterData::UInt64(v) => self.buf.extend_from_slice(&v.to_le_bytes()),
            ByamlWriterData::Double(v) => self.buf.extend_from_slice(&v.to_bits().to_le_bytes()),
            ByamlWriterData::Binary(bytes) => {
                self.buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                self.buf.extend_from_slice(bytes);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushed_and_added_values_are_written_as_a_document() {
        let mut w = ByamlWriter::new();
        w.push_hash(None);
        w.add_string(Some("Gyaml"), "FldObj_Test");
        w.add_uint64(Some("Hash"), 0x0100_2000_3000_4000);
        w.push_array(Some("Translate"));
        w.add_float(None, 1.5);
        w.add_float(None, -2.0);
        w.pop();
        w.add_bool(Some("Bakeable"), true);
        w.pop();
        let bytes = w.write();
        assert_eq!(&bytes[0..4], b"YB\x07\x00");
        let mut expected = ByamlWriterHash::new();
        expected.insert("Gyaml".into(), ByamlWriterData::String("FldObj_Test".into()));
        expected.insert("Hash".into(), ByamlWriterData::UInt64(0x0100_2000_3000_4000));
        expected.insert("Translate".into(), ByamlWriterData::Array(vec![ByamlWriterData::Float(1.5), ByamlWriterData::Float(-2.0)]));
        expected.insert("Bakeable".into(), ByamlWriterData::Bool(true));
        assert_eq!(ByamlWriter::of(ByamlWriterData::Hash(expected)).write(), bytes);
    }
}
