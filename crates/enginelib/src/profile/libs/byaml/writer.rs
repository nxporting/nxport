// A BYML writer: a document as a little-endian version 7 file, which the game reads with its iterator (iter.rs). TotK and
// Splatoon 3 only read BYML; the string table follows Splatoon 2's Lp::Utl::ByamlWriterStringTable.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use super::byml::Byml;

impl Byml {
    fn type_code(&self) -> u8 {
        match self {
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

    /// Whether the value sits in its 4-byte slot (else the slot holds where it is).
    fn is_inline(&self) -> bool {
        matches!(self.type_code(), 0xa0 | 0xd0 | 0xd1 | 0xd2 | 0xd3 | 0xff)
    }

    /// The 64-bit values, aligned to 8.
    fn is_big_data(&self) -> bool {
        matches!(self.type_code(), 0xd4 | 0xd5 | 0xd6)
    }
}

/// The document as bytes: header, key table, string table, then the root and what it holds. Equal containers and
/// 64-bit values are written once and shared, as the game's files have them.
pub fn write(root: &Byml) -> Vec<u8> {
    // A document's root is a container; a lone value is held by an array of one.
    let lone;
    let root = if root.is_inline() || root.is_big_data() {
        lone = Byml::Array(vec![root.clone()]);
        &lone
    } else {
        root
    };
    let (mut keys, mut strings) = (ByamlWriterStringTable::default(), ByamlWriterStringTable::default());
    gather(root, &mut keys, &mut strings);
    let mut w = Stream { buf: vec![0u8; 16], keys: keys.index(), strings: strings.index(), written: HashMap::new() };
    w.buf[0..2].copy_from_slice(b"YB");
    w.buf[2..4].copy_from_slice(&7u16.to_le_bytes());
    let key_at = keys.write(&mut w.buf);
    let string_at = strings.write(&mut w.buf);
    w.align(4);
    let root_at = w.buf.len();
    w.container(root);
    w.buf[4..8].copy_from_slice(&(key_at as u32).to_le_bytes());
    w.buf[8..12].copy_from_slice(&(string_at as u32).to_le_bytes());
    w.buf[12..16].copy_from_slice(&(root_at as u32).to_le_bytes());
    w.buf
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

fn gather(data: &Byml, keys: &mut ByamlWriterStringTable, strings: &mut ByamlWriterStringTable) {
    match data {
        Byml::String(s) => strings.add(s),
        Byml::Array(a) => a.iter().for_each(|v| gather(v, keys, strings)),
        Byml::Dict(h) => {
            for (k, v) in h {
                keys.add(k);
                gather(v, keys, strings);
            }
        }
        _ => {}
    }
}

/// Feeds a value to a hasher, for finding equal values already written.
fn hash_data(data: &Byml, h: &mut impl Hasher) {
    data.type_code().hash(h);
    match data {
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
            v.iter().for_each(|x| hash_data(x, h));
        }
        Byml::Dict(v) => {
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
    written: HashMap<u64, Vec<(&'a Byml, u32)>>,
}

impl<'a> Stream<'a> {
    fn align(&mut self, to: usize) {
        while self.buf.len() % to != 0 {
            self.buf.push(0);
        }
    }

    /// The 32 bits of a value that sits in its slot.
    fn inline_bits(&self, data: &Byml) -> u32 {
        match data {
            Byml::Bool(v) => *v as u32,
            Byml::I32(v) => *v as u32,
            Byml::F32(v) => v.to_bits(),
            Byml::U32(v) => *v,
            Byml::String(s) => self.strings[s],
            _ => 0,
        }
    }

    /// Fills the slot at `slot` for `data`: the value itself, or where it is written (once for equal values).
    fn slot(&mut self, data: &'a Byml, slot: usize) {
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
    fn container(&mut self, data: &'a Byml) {
        match data {
            Byml::Array(items) => {
                self.buf.push(0xc0);
                self.buf.extend_from_slice(&(items.len() as u32).to_le_bytes()[..3]);
                self.buf.extend(items.iter().map(Byml::type_code));
                self.align(4);
                let base = self.buf.len();
                self.buf.resize(base + items.len() * 4, 0);
                for (i, item) in items.iter().enumerate() {
                    self.slot(item, base + i * 4);
                }
            }
            Byml::Dict(pairs) => {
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
            Byml::I64(v) => self.buf.extend_from_slice(&v.to_le_bytes()),
            Byml::U64(v) => self.buf.extend_from_slice(&v.to_le_bytes()),
            Byml::F64(v) => self.buf.extend_from_slice(&v.to_bits().to_le_bytes()),
            Byml::Binary(bytes) => {
                self.buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                self.buf.extend_from_slice(bytes);
            }
            _ => {}
        }
    }
}
