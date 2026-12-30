// Havok tagfiles (the binary form of 2022.1): a tree of chunks, each a big-endian word (its size with its header, the top two
// bits flags) and a four-letter name. The objects are in DATA, laid out as in memory with offsets between them; ITEM, in INDX,
// lists them (type and flags, offset, count); TYPE describes the classes. This reads and writes the container and gives its
// parts; what is in DATA is for the classes' own modules.

/// One chunk: leaves hold bytes, the others hold chunks.
#[derive(Clone, PartialEq, Debug)]
pub struct Chunk {
    pub tag: [u8; 4],
    pub flags: u8,
    pub body: Vec<u8>,
    pub children: Vec<Chunk>,
}

/// Flag of a chunk that holds bytes.
const LEAF: u8 = 1;

impl Chunk {
    /// The chunk at the start of `bytes` and its size.
    fn parse(bytes: &[u8]) -> Result<(Chunk, usize), String> {
        let tag: [u8; 4] = bytes.get(4..8).and_then(|b| b.try_into().ok()).ok_or("a tagfile chunk is cut off")?;
        let (size, flags) = head(bytes).ok_or("a tagfile chunk is cut off")?;
        if size < 8 || size > bytes.len() {
            return Err(format!("a tagfile chunk {} has the size {size:#x}", String::from_utf8_lossy(&tag)));
        }
        let inner = &bytes[8..size];
        if flags & LEAF != 0 {
            return Ok((Chunk { tag, flags, body: inner.to_vec(), children: Vec::new() }, size));
        }
        let mut children = Vec::new();
        let mut at = 0;
        while at < inner.len() {
            let (child, used) = Chunk::parse(&inner[at..])?;
            children.push(child);
            at += used;
        }
        Ok((Chunk { tag, flags, body: Vec::new(), children }, size))
    }

    pub fn size(&self) -> usize {
        8 + if self.flags & LEAF != 0 { self.body.len() } else { self.children.iter().map(Chunk::size).sum() }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&((self.size() as u32) | u32::from(self.flags) << 30).to_be_bytes());
        out.extend_from_slice(&self.tag);
        if self.flags & LEAF != 0 {
            out.extend_from_slice(&self.body);
        } else {
            self.children.iter().for_each(|c| c.write(out));
        }
    }

    fn child(&self, tag: &[u8; 4]) -> Option<&Chunk> {
        self.children.iter().find(|c| &c.tag == tag)
    }

    fn child_mut(&mut self, tag: &[u8; 4]) -> Option<&mut Chunk> {
        self.children.iter_mut().find(|c| &c.tag == tag)
    }
}

/// A chunk's size and flags, from its first word.
fn head(bytes: &[u8]) -> Option<(usize, u8)> {
    let word = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
    Some(((word & 0x3fff_ffff) as usize, (word >> 30) as u8))
}

/// Where in the tagfile at the start of `bytes` its DATA is, without reading the rest.
pub fn data_at(bytes: &[u8]) -> Option<usize> {
    let end = head(bytes)?.0.min(bytes.len());
    let mut at = 8;
    while at + 8 <= end {
        if &bytes[at + 4..at + 8] == b"DATA" {
            return Some(at + 8);
        }
        at += head(&bytes[at..])?.0.max(8);
    }
    None
}

/// An entry of ITEM: what is at `offset` in DATA, `count` of it. The type is in the low 24 bits of `kind` (from 1, the order of
/// the file's TYPE), the flags above.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Item {
    pub kind: u32,
    pub offset: u32,
    pub count: u32,
}

impl Item {
    pub fn type_index(&self) -> usize {
        (self.kind & 0xff_ffff) as usize
    }
}

/// A tagfile: its outer chunk, and the bytes after it that fill its place in a larger file.
#[derive(Clone, PartialEq, Debug)]
pub struct Tagfile {
    pub root: Chunk,
    pub tail: Vec<u8>,
}

impl Tagfile {
    /// The tagfile at the start of `bytes`; what follows it is kept as its tail.
    pub fn parse(bytes: &[u8]) -> Result<Tagfile, String> {
        let (root, size) = Chunk::parse(bytes)?;
        if &root.tag != b"TAG0" {
            return Err("not a tagfile".to_string());
        }
        Ok(Tagfile { root, tail: bytes[size..].to_vec() })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.root.size() + self.tail.len());
        self.root.write(&mut out);
        out.extend_from_slice(&self.tail);
        out
    }

    pub fn data(&self) -> Result<&[u8], String> {
        self.root.child(b"DATA").map(|c| &c.body[..]).ok_or_else(|| "a tagfile has no DATA".to_string())
    }

    pub fn data_mut(&mut self) -> Result<&mut Vec<u8>, String> {
        self.root.child_mut(b"DATA").map(|c| &mut c.body).ok_or_else(|| "a tagfile has no DATA".to_string())
    }

    pub fn items(&self) -> Result<Vec<Item>, String> {
        let list = self.root.child(b"INDX").and_then(|i| i.child(b"ITEM")).ok_or("a tagfile has no ITEM")?;
        if list.body.len() % 12 != 0 {
            return Err("a tagfile's ITEM is not whole".to_string());
        }
        let word = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
        Ok(list.body.chunks(12).map(|c| Item { kind: word(&c[..4]), offset: word(&c[4..8]), count: word(&c[8..]) }).collect())
    }

    pub fn set_items(&mut self, items: &[Item]) -> Result<(), String> {
        let list = self.root.child_mut(b"INDX").and_then(|i| i.child_mut(b"ITEM")).ok_or("a tagfile has no ITEM")?;
        list.body = items.iter().flat_map(|i| [i.kind, i.offset, i.count]).flat_map(u32::to_le_bytes).collect();
        Ok(())
    }

    /// The class names, by type index (index 0 is no type).
    pub fn type_names(&self) -> Result<Vec<String>, String> {
        let types = self.root.child(b"TYPE").ok_or("a tagfile has no TYPE")?;
        let names = types.child(b"TST1").ok_or("a tagfile has no TST1")?;
        let table = types.child(b"TNA1").ok_or("a tagfile has no TNA1")?;
        let strings: Vec<&[u8]> = names.body.split(|&b| b == 0).collect();
        let mut at = 0;
        let next = |at: &mut usize| -> Result<usize, String> {
            let (v, used) = packed(table.body.get(*at..).ok_or("TNA1 is cut off")?)?;
            *at += used;
            Ok(v)
        };
        // Its first number is not the number of types.
        next(&mut at)?;
        let mut out = vec![String::new()];
        while at + 1 < table.body.len() {
            let name = next(&mut at)?;
            let args = next(&mut at)?;
            for _ in 0..2 * args {
                next(&mut at)?;
            }
            out.push(String::from_utf8_lossy(strings.get(name).ok_or("TNA1 names a missing string")?).into_owned());
        }
        Ok(out)
    }

    /// The class name of the item `item`.
    pub fn type_name(&self, names: &[String], item: &Item) -> String {
        names.get(item.type_index()).cloned().unwrap_or_default()
    }
}

/// Havok's packed integer: the leading ones of the first byte say how many bytes follow, the rest is the value.
fn packed(b: &[u8]) -> Result<(usize, usize), String> {
    let first = *b.first().ok_or("a packed integer is cut off")?;
    let follow = first.leading_ones() as usize;
    if follow > 4 || b.len() <= follow {
        return Err("a packed integer is cut off".to_string());
    }
    let mut v = if follow == 0 { u64::from(first) } else { u64::from(first & (0xff >> (follow + 1))) };
    for k in 0..follow {
        v = v << 8 | u64::from(b[1 + k]);
    }
    Ok((v as usize, 1 + follow))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(tag: &[u8; 4], body: &[u8]) -> Chunk {
        Chunk { tag: *tag, flags: LEAF, body: body.to_vec(), children: Vec::new() }
    }

    pub fn sample() -> Tagfile {
        let items = [[1u32, 0, 1], [2, 0x10, 3]].concat().into_iter().flat_map(u32::to_le_bytes).collect::<Vec<u8>>();
        let root = Chunk {
            tag: *b"TAG0",
            flags: 0,
            body: Vec::new(),
            children: vec![
                leaf(b"SDKV", b"20220100"),
                leaf(b"DATA", &[7; 0x40]),
                Chunk {
                    tag: *b"TYPE",
                    flags: 0,
                    body: Vec::new(),
                    children: vec![leaf(b"TST1", b"hknpCompoundShape\0hkcdSimdTree\0"), leaf(b"TNA1", &[2, 0, 0, 1, 0])],
                },
                Chunk { tag: *b"INDX", flags: 0, body: Vec::new(), children: vec![leaf(b"ITEM", &items)] },
            ],
        };
        Tagfile { root, tail: vec![0; 8] }
    }

    #[test]
    fn written_as_read() {
        let t = sample();
        let bytes = t.write();
        assert_eq!(Tagfile::parse(&bytes).unwrap(), t);
        assert_eq!(Tagfile::parse(&bytes).unwrap().write(), bytes);
        assert_eq!(u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize, bytes.len() - 8);
    }

    #[test]
    fn items_and_names() {
        let mut t = sample();
        let items = t.items().unwrap();
        assert_eq!(items[1], Item { kind: 2, offset: 0x10, count: 3 });
        let names = t.type_names().unwrap();
        assert_eq!(names, ["", "hknpCompoundShape", "hkcdSimdTree"]);
        assert_eq!(t.type_name(&names, &items[1]), "hkcdSimdTree");
        t.set_items(&[items[0]]).unwrap();
        assert_eq!(t.items().unwrap().len(), 1);
    }

    #[test]
    fn packed_integers() {
        assert_eq!(packed(&[0x7f]).unwrap(), (0x7f, 1));
        assert_eq!(packed(&[0x81, 0x10]).unwrap(), (0x110, 2));
        assert_eq!(packed(&[0xc1, 0x02, 0x03]).unwrap(), (0x10203, 3));
        assert!(packed(&[0x81]).is_err());
    }
}
