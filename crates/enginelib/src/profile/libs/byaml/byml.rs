// BYML documents as the editor edits them: read with the game's iterator (profile/libs/byaml) into values it can change,
// and written back with the library's writer (profile/libs/byaml/writer.rs). TotK's map files (bcett) and parameter files
// are BYML v7.


use std::collections::BTreeMap;

use crate::profile::libs::byaml::iter::{node, ByamlIter, R};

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
    /// An unsigned number, as hashes are kept.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Byml::U64(v) => Some(*v),
            Byml::U32(v) => Some(*v as u64),
            Byml::I32(v) => Some(*v as u32 as u64),
            _ => None,
        }
    }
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

/// The document `root` as the game's files are: written by the library's ByamlWriter.
pub fn write(root: &Byml) -> Vec<u8> {
    crate::profile::libs::byaml::writer::ByamlWriter::of(writer_data(root)).write()
}

fn writer_data(b: &Byml) -> crate::profile::libs::byaml::writer::ByamlWriterData {
    use crate::profile::libs::byaml::writer::ByamlWriterData as D;
    match b {
        Byml::Null => D::Null,
        Byml::Bool(v) => D::Bool(*v),
        Byml::I32(v) => D::Int(*v),
        Byml::U32(v) => D::UInt(*v),
        Byml::I64(v) => D::Int64(*v),
        Byml::U64(v) => D::UInt64(*v),
        Byml::F32(v) => D::Float(*v),
        Byml::F64(v) => D::Double(*v),
        Byml::String(v) => D::String(v.clone()),
        Byml::Binary(v) => D::Binary(v.clone()),
        Byml::Array(v) => D::Array(v.iter().map(writer_data).collect()),
        Byml::Dict(v) => D::Hash(v.iter().map(|(k, x)| (k.clone(), writer_data(x))).collect()),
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
