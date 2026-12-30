// A hknpMeshShape as the files have it: a tagfile whose DATA is the shape and its arrays, one kind after the other, each at a
// multiple of 16 bytes; and the file of Phive's around that, whose other parts are the materials the shape's tags name.

use crate::profile::libs::hk::tagfile::{Item, Tagfile};
use crate::profile::libs::hknp::mesh_shape::{HknpMeshShape, SECTION, SECTIONS, TAGS, TOP_TREE};

const ALIGN: usize = 16;
/// The section's array of a byte for each of some primitives, beside its tree, primitives and vertices.
const SECTION_ARRAYS: [(usize, usize); 4] = [(0x0, 28), (0x8, 4), (0x10, 1), (0x18, 1)];

/// The members of a shape that mean something in memory only (its class, the size of its block and its references; its user data).
const IN_MEMORY: [std::ops::Range<usize>; 2] = [0x0..0x18, 0x28..0x30];

/// The tagfile `was`, of a mesh shape, with `shape` in place of its own.
pub fn with_shape(was: &Tagfile, shape: &HknpMeshShape) -> Result<Tagfile, String> {
    let old = was.items()?;
    // The first is nothing; then the shape, its tags, its tree, its sections, and by section each of their arrays.
    if old.len() < 5 {
        return Err("the collision mesh's file lacks its sections".to_string());
    }
    let kind = |i: usize| old.get(i).map(|item| item.kind).ok_or("the collision mesh's file lacks an array");
    let mut section_kinds: Vec<u32> = old[5..].iter().map(|item| item.kind).collect();
    section_kinds.dedup();
    let [tree, primitives, bytes] = section_kinds[..] else { return Err("the collision mesh's file has other arrays".to_string()) };
    let mut data = shape.header()?.to_vec();
    for member in IN_MEMORY {
        let as_filed = was.data()?.get(member.clone()).ok_or("the collision mesh's file lacks its shape")?;
        data[member].copy_from_slice(as_filed);
    }
    let mut items = vec![old[0], Item { kind: kind(1)?, offset: 0, count: 1 }];
    let mut put = |data: &mut Vec<u8>, kind: u32, bytes: &[u8], count: usize| -> usize {
        data.resize(data.len().next_multiple_of(ALIGN), 0);
        let at = data.len();
        data.extend_from_slice(bytes);
        items.push(Item { kind, offset: at as u32, count: count as u32 });
        at
    };
    let link = |data: &mut Vec<u8>, member: usize, to: usize| data[member..member + 4].copy_from_slice(&(to.wrapping_sub(member) as u32).to_le_bytes());

    let (tags, count) = shape.array_bytes(TAGS, 8)?;
    let at = put(&mut data, kind(2)?, tags, count);
    link(&mut data, TAGS, at);
    let (nodes, count) = shape.top_tree_bytes()?;
    let at = put(&mut data, kind(3)?, nodes, count);
    data[TOP_TREE..TOP_TREE + 8].copy_from_slice(&((at - TOP_TREE) as u64).to_le_bytes());
    let (table, count) = shape.array_bytes(SECTIONS, SECTION)?;
    let first = put(&mut data, kind(4)?, table, count);
    link(&mut data, SECTIONS, first);
    for ((member, size), kind) in SECTION_ARRAYS.into_iter().zip([tree, primitives, bytes, bytes]) {
        for s in 0..count {
            let (bytes, n) = shape.section_bytes(s, member, size)?;
            // An empty array has no item.
            if n > 0 {
                let at = put(&mut data, kind, bytes, n);
                link(&mut data, first + s * SECTION + member, at);
            }
        }
    }
    data.resize(data.len().next_multiple_of(ALIGN), 0);
    let mut out = was.clone();
    *out.data_mut()? = data;
    out.set_items(&items)?;
    Ok(out)
}

/// A Phive shape file: where its head has the offsets of its parts (the tagfile first) and its size, then the parts' sizes.
const MAGIC: &[u8] = b"Phive\0";
const OFFSETS: usize = 0xc;
const PARTS: usize = 3;
const HEAD: usize = 0x30;

/// A material of the shape file: its material, its submaterial and the mask of the tags the user data has (4, 4 and 8 bytes).
pub type Entry = [u8; 16];
/// The part of a shape file that has the entries, and the part after it: a word for each entry, all ones, to a multiple of 16
/// bytes.
const ENTRIES: usize = 1;
const WORD: usize = 8;

/// The offsets of the parts of a ground's Phive file, and its size at the end.
fn ends(file: &[u8]) -> Result<Vec<usize>, String> {
    let word = |i: usize| file.get(OFFSETS + i * 4..OFFSETS + i * 4 + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let ends: Vec<usize> = (0..=PARTS).filter_map(word).collect();
    if !file.starts_with(MAGIC) || ends.len() != PARTS + 1 || ends[0] != HEAD || ends[PARTS] != file.len() || ends.windows(2).any(|w| w[0] > w[1]) {
        return Err("the ground's part of a static compound file is not as expected".to_string());
    }
    Ok(ends)
}

/// The words after the entries as a file of `count` entries has them.
fn words(count: usize) -> Vec<u8> {
    let mut out = vec![0xff; count * WORD];
    out.resize(out.len().next_multiple_of(ALIGN), 0);
    out
}

/// The entries of a ground's Phive file. An error where the part after them is not what the entries need.
pub fn materials(file: &[u8]) -> Result<Vec<Entry>, String> {
    let ends = ends(file)?;
    let (entries, after) = (&file[ends[ENTRIES]..ends[ENTRIES + 1]], &file[ends[ENTRIES + 1]..ends[ENTRIES + 2]]);
    if entries.len() % ALIGN != 0 || after != words(entries.len() / ALIGN) {
        return Err("the ground's materials are not as expected".to_string());
    }
    Ok(entries.chunks_exact(ALIGN).map(|c| c.try_into().unwrap()).collect())
}

/// The shape file `was` with `shape` in place of its mesh, and with `entries` for its materials where they are given.
pub fn shape_file_with(was: &[u8], shape: &HknpMeshShape, entries: Option<&[Entry]>) -> Result<Vec<u8>, String> {
    let ends = ends(was)?;
    let mut tagfile = Tagfile::parse(&was[ends[0]..ends[1]])?;
    tagfile.tail.clear();
    let mut first = with_shape(&tagfile, shape)?.write();
    first.resize(first.len().next_multiple_of(ALIGN), 0);
    let mut parts = vec![first];
    parts.extend(ends[1..].windows(2).map(|w| was[w[0]..w[1]].to_vec()));
    if let Some(entries) = entries {
        materials(was)?;
        parts[ENTRIES] = entries.concat();
        parts[ENTRIES + 1] = words(entries.len());
    }
    let mut out = was[..HEAD].to_vec();
    for (i, part) in parts.iter().enumerate() {
        let at = out.len() as u32;
        out[OFFSETS + i * 4..OFFSETS + i * 4 + 4].copy_from_slice(&at.to_le_bytes());
        let size = OFFSETS + (PARTS + 1 + i) * 4;
        out[size..size + 4].copy_from_slice(&(part.len() as u32).to_le_bytes());
        out.extend_from_slice(part);
    }
    let size = out.len() as u32;
    out[OFFSETS + PARTS * 4..OFFSETS + PARTS * 4 + 4].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ground file of a tagfile of `n` bytes and `count` entries.
    fn file(count: usize) -> Vec<u8> {
        let mut out = vec![0u8; HEAD];
        out[..MAGIC.len()].copy_from_slice(MAGIC);
        let parts = [vec![7u8; 32], (0..count * ALIGN).map(|i| i as u8).collect(), words(count)];
        let mut at = HEAD;
        for (i, p) in parts.iter().enumerate() {
            out[OFFSETS + i * 4..OFFSETS + i * 4 + 4].copy_from_slice(&(at as u32).to_le_bytes());
            at += p.len();
        }
        out[OFFSETS + PARTS * 4..OFFSETS + PARTS * 4 + 4].copy_from_slice(&(at as u32).to_le_bytes());
        parts.iter().for_each(|p| out.extend_from_slice(p));
        out
    }

    #[test]
    fn entries_are_read_with_their_words_checked() {
        let f = file(5);
        let m = materials(&f).unwrap();
        assert_eq!((m.len(), m[1][0]), (5, 16));
        // 5 words of 8 bytes, to 48.
        assert_eq!(words(5).len(), 48);
        let mut bad = f.clone();
        let n = bad.len();
        bad[n - 1] = 1;
        assert!(materials(&bad).is_err());
    }
}
