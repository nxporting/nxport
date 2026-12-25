// The BYML iterator Nintendo's libraries read documents with (a header-only family compiled into each reader: ByamlIter,
// and the iterators of its arrays and hashes), named as the family names them.
//
// Layout (little- or big-endian by the "YB"/"BY" magic): a 16-byte header (magic u16, version u16, and three u32
// offsets — the hash-key-name table, the string-value table, the root node — all absolute from file start). Containers
// start with a 4-byte header (u8 type, u24 count). Arrays (0xc0): count type-bytes, then 4-byte value slots after
// 4-byte alignment. Dictionaries (0xc1, or 0xc4 with a trailing remap table): 8-byte entries {u24 key-index, u8 type,
// u32 value}. String tables (0xc2): (count+1) u32 offsets relative to the node, then the strings. Inline value types
// (bool 0xd0, s32 0xd1, f32 0xd2, u32 0xd3, string-index 0xa0, null 0xff) sit in the 4-byte slot; 64-bit values (s64
// 0xd4, u64 0xd5, f64 0xd6) and binary (0xa1) are at a u32 absolute offset.

pub type R<T> = Result<T, String>;

/// A node's type tag.
pub mod node {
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
pub struct ByamlData {
    ty: u8,
    value: u32,
}

impl ByamlData {
    pub fn get_type(&self) -> u8 {
        self.ty
    }
    pub fn get_value(&self) -> u32 {
        self.value
    }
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
    fn get_size(&self) -> R<u32> {
        ByamlContainerHeader { bytes: self.bytes, at: self.at }.get_count()
    }
    /// The pair whose key is `key`: by bisection, as the pairs are sorted by key.
    fn find_pair(&self, key: u32) -> R<Option<ByamlHashPair>> {
        let (mut lo, mut hi) = (0, self.get_size()?);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let pair = self.get_pair_by_index(mid)?;
            match pair.key.cmp(&key) {
                std::cmp::Ordering::Equal => return Ok(Some(pair)),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        Ok(None)
    }
    fn get_data_by_key(&self, key: u32) -> R<Option<ByamlData>> {
        Ok(self.find_pair(key)?.map(|p| ByamlData { ty: p.ty, value: p.value }))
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

    /// The node at offset `node` of the document (the game keeps its iterators as a document and a node).
    pub fn at(data: &'a [u8], node: usize) -> R<Self> {
        if node >= data.len() {
            return Err(format!("node {node:#x} outside the document"));
        }
        Ok(ByamlIter { node, ..Self::new(data)? })
    }

    pub fn is_valid(&self) -> bool {
        self.node != 0
    }

    /// Where its node is in the document.
    pub fn node(&self) -> usize {
        self.node
    }

    pub fn get_type(&self) -> R<u8> {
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

    pub fn get_byaml_data_by_index(&self, index: u32) -> R<ByamlData> {
        if self.is_type_array()? {
            self.array().get_data_by_index(index)
        } else {
            self.hash().get_data_by_index(index)
        }
    }

    pub fn get_byaml_data_and_key_name(&self, index: u32) -> R<(ByamlData, &'a str)> {
        let pair = self.hash().get_pair_by_index(index)?;
        Ok((ByamlData { ty: pair.ty, value: pair.value }, self.get_key_name(pair.key)?))
    }

    /// The key table's index of `name`: by bisection, as the table is sorted.
    pub fn get_key_index(&self, name: &str) -> R<Option<u32>> {
        if self.keys == 0 {
            return Ok(None);
        }
        let (mut lo, mut hi) = (0, ByamlContainerHeader { bytes: self.bytes, at: self.keys }.get_count()?);
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.get_key_name(mid)?.as_bytes().cmp(name.as_bytes()) {
                std::cmp::Ordering::Equal => return Ok(Some(mid)),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        Ok(None)
    }

    pub fn get_byaml_data_by_key(&self, name: &str) -> R<Option<ByamlData>> {
        match self.get_key_index(name)? {
            Some(key) if self.is_type_hash()? => self.hash().get_data_by_key(key),
            _ => Ok(None),
        }
    }

    pub fn try_get_iter_by_key(&self, name: &str) -> R<Option<ByamlIter<'a>>> {
        Ok(self.get_byaml_data_by_key(name)?.and_then(|d| self.iter_of(d)))
    }

    pub fn try_get_string_by_key(&self, name: &str) -> R<Option<&'a str>> {
        match self.get_byaml_data_by_key(name)? {
            Some(d) if d.ty == node::STRING => self.table_string(self.strings, d.value).map(Some),
            _ => Ok(None),
        }
    }

    /// The container a value is, as an iterator over it.
    fn iter_of(&self, data: ByamlData) -> Option<ByamlIter<'a>> {
        matches!(data.ty, node::ARRAY | node::HASH | node::HASH_REMAPPED)
            .then_some(ByamlIter { node: data.value as usize, ..*self })
    }

    pub fn try_get_iter_by_index(&self, index: u32) -> R<Option<ByamlIter<'a>>> {
        Ok(self.iter_of(self.get_byaml_data_by_index(index)?))
    }

    pub fn try_get_string_by_index(&self, index: u32) -> R<Option<&'a str>> {
        let data = self.get_byaml_data_by_index(index)?;
        if data.ty != node::STRING {
            return Ok(None);
        }
        self.table_string(self.strings, data.value).map(Some)
    }

    /// A 64-bit value of type `ty`, at the place its slot gives.
    fn get_64(&self, index: u32, ty: u8) -> R<Option<u64>> {
        let data = self.get_byaml_data_by_index(index)?;
        if data.ty != ty {
            return Ok(None);
        }
        self.bytes.u64(data.value as usize).map(Some)
    }

    pub fn try_get_int64_by_index(&self, index: u32) -> R<Option<i64>> {
        Ok(self.get_64(index, node::INT64)?.map(|v| v as i64))
    }

    pub fn try_get_uint64_by_index(&self, index: u32) -> R<Option<u64>> {
        self.get_64(index, node::UINT64)
    }

    pub fn try_get_double_by_index(&self, index: u32) -> R<Option<f64>> {
        Ok(self.get_64(index, node::DOUBLE)?.map(f64::from_bits))
    }

    pub fn try_get_binary_by_index(&self, index: u32) -> R<Option<&'a [u8]>> {
        let data = self.get_byaml_data_by_index(index)?;
        if !matches!(data.ty, node::BINARY | node::BINARY_ALIGNED) {
            return Ok(None);
        }
        let at = data.value as usize;
        let size = self.bytes.u32(at)? as usize;
        // The aligned kind has its alignment after the size, before the data.
        let from = if data.ty == node::BINARY_ALIGNED { at + 8 } else { at + 4 };
        self.bytes.data.get(from..from + size).map(Some).ok_or_else(|| "BYML: binary out of range".into())
    }
}
