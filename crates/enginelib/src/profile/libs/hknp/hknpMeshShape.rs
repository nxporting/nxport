// hknpMeshShape: Havok's shape of many triangles, in sections of up to 256 vertices, each with a tree of the boxes around its
// primitives, and a tree of the sections above them. What it points at follows it, by offsets from the pointing member, so a
// shape in a file and one the game has loaded in place read alike: this works on the bytes that hold it.

use std::collections::HashMap;

/// The shape's members: how many steps of a vertex are a metre (x, y, z), its triangles' tags (an offset and a count), the tree
/// of the sections (an offset of 64 bits, then a count) and the sections (as the tags); its own size.
const STEPS: usize = 0x50;
pub const TAGS: usize = 0x70;
pub const TOP_TREE: usize = 0x78;
const TOP_TREE_COUNT: usize = 0x80;
pub const SECTIONS: usize = 0x90;
const SIZE: usize = 0xa0;

/// A section: its tree, its primitives, its vertices (the count is of bytes), each an offset and a count; what is added to its
/// vertices, in steps, or `FLOATS` for each axis where its vertices are not in steps but three floats each.
pub const SECTION: usize = 0x40;
const PRIMITIVES: usize = 0x8;
const VERTICES: usize = 0x10;
const OFFSET: usize = 0x20;
const FLOATS: i32 = i32::MAX;

/// The size of a node of the sections' tree.
const TOP_NODE: usize = 0x80;

/// The shape at `at` in `bytes`.
pub struct HknpMeshShape<'a> {
    bytes: &'a [u8],
    at: usize,
}

const SHORT: &str = "the collision mesh is not all there";

impl<'a> HknpMeshShape<'a> {
    pub fn new(bytes: &'a [u8], at: usize) -> Self {
        Self { bytes, at }
    }

    fn get<const N: usize>(&self, at: usize) -> Result<[u8; N], String> {
        self.bytes.get(at..at + N).and_then(|b| b.try_into().ok()).ok_or_else(|| SHORT.to_string())
    }

    fn float(&self, at: usize) -> Result<f32, String> {
        self.get(at).map(f32::from_le_bytes)
    }

    fn int(&self, at: usize) -> Result<i32, String> {
        self.get(at).map(i32::from_le_bytes)
    }

    /// The array the member at `at` names: where it starts and its count.
    fn array(&self, at: usize) -> Result<(usize, usize), String> {
        let (offset, count) = (self.int(at)?, self.int(at + 4)?);
        let start = at.checked_add_signed(offset as isize).ok_or(SHORT)?;
        Ok((start, usize::try_from(count).map_err(|_| SHORT)?))
    }

    /// The sections' tree: where it starts and how many nodes it has.
    fn top_tree(&self) -> Result<(usize, usize), String> {
        let offset = self.get(self.at + TOP_TREE).map(i64::from_le_bytes)?;
        let start = (self.at + TOP_TREE).checked_add_signed(offset as isize).ok_or(SHORT)?;
        Ok((start, usize::try_from(self.int(self.at + TOP_TREE_COUNT)?).map_err(|_| SHORT)?))
    }

    fn section(&self, index: usize) -> Result<usize, String> {
        Ok(self.array(self.at + SECTIONS)?.0 + index * SECTION)
    }

    fn slice(&self, at: usize, size: usize) -> Result<&[u8], String> {
        self.bytes.get(at..at + size).ok_or_else(|| SHORT.to_string())
    }

    /// The bytes of the shape without its arrays.
    pub fn header(&self) -> Result<&[u8], String> {
        self.slice(self.at, SIZE)
    }

    /// The bytes of the array the shape's member `member` names, of elements of `size` bytes, and its count.
    pub fn array_bytes(&self, member: usize, size: usize) -> Result<(&[u8], usize), String> {
        let (start, count) = self.array(self.at + member)?;
        Ok((self.slice(start, count * size)?, count))
    }

    /// The bytes of the sections' tree and its count of nodes.
    pub fn top_tree_bytes(&self) -> Result<(&[u8], usize), String> {
        let (start, count) = self.top_tree()?;
        Ok((self.slice(start, count * TOP_NODE)?, count))
    }

    /// `array_bytes` of section `index`.
    pub fn section_bytes(&self, index: usize, member: usize, size: usize) -> Result<(&[u8], usize), String> {
        let (start, count) = self.array(self.section(index)? + member)?;
        Ok((self.slice(start, count * size)?, count))
    }

    /// A section's vertices, in the shape's space.
    fn vertices(&self, section: usize) -> Result<Vec<[f32; 3]>, String> {
        let steps = [self.float(self.at + STEPS)?, self.float(self.at + STEPS + 4)?, self.float(self.at + STEPS + 8)?];
        let offset = [self.int(section + OFFSET)?, self.int(section + OFFSET + 4)?, self.int(section + OFFSET + 8)?];
        let (first, size) = self.array(section + VERTICES)?;
        if offset == [FLOATS; 3] {
            return (0..size / 12).map(|i| Ok([self.float(first + i * 12)?, self.float(first + i * 12 + 4)?, self.float(first + i * 12 + 8)?])).collect();
        }
        (0..size / 6)
            .map(|i| {
                let v: [u8; 6] = self.get(first + i * 6)?;
                Ok(std::array::from_fn(|k| (offset[k] + i32::from(u16::from_le_bytes([v[2 * k], v[2 * k + 1]]))) as f32 / steps[k]))
            })
            .collect()
    }

    /// The shape's triangles, each vertex once: three vertices and the tag of the triangle.
    pub fn triangles(&self) -> Result<(Vec<[f32; 3]>, Vec<([u32; 3], u32)>), String> {
        // An entry of the tag table: a key (the section, the primitive, which half of it) from which its tag holds.
        let (tags, tag_count) = self.array(self.at + TAGS)?;
        let mut table = Vec::with_capacity(tag_count);
        for i in 0..tag_count {
            table.push((u32::from_le_bytes(self.get(tags + i * 8)?), u32::from_le_bytes(self.get(tags + i * 8 + 4)?)));
        }
        let (mut vertices, mut triangles) = (Vec::new(), Vec::new());
        let mut places: HashMap<[u32; 3], u32> = HashMap::new();
        for index in 0..self.array(self.at + SECTIONS)?.1 {
            let section = self.section(index)?;
            let of: Vec<u32> = self
                .vertices(section)?
                .into_iter()
                .map(|v| {
                    *places.entry(v.map(f32::to_bits)).or_insert_with(|| {
                        vertices.push(v);
                        vertices.len() as u32 - 1
                    })
                })
                .collect();
            let (first, count) = self.array(section + PRIMITIVES)?;
            for p in 0..count {
                let v: [u8; 4] = self.get(first + p * 4)?;
                let v = v.map(|i| of.get(usize::from(i)).copied());
                let [Some(a), Some(b), Some(c), Some(d)] = v else { return Err(SHORT.into()) };
                for (half, t) in [[a, b, c], [a, c, d]].into_iter().enumerate() {
                    if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
                        continue;
                    }
                    let key = ((index << 9) | (p << 1) | half) as u32;
                    let entry = table.partition_point(|e| e.0 <= key).checked_sub(1).ok_or("a triangle of the collision mesh has no tag")?;
                    triangles.push((t, table[entry].1));
                }
            }
        }
        Ok((vertices, triangles))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangles_and_their_tags() {
        let mut b = vec![0u8; 0x300];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let array = |from: usize, to: usize, n: i32| [((to - from) as i32).to_le_bytes(), n.to_le_bytes()].concat();
        for k in 0..3 {
            put(STEPS + 4 * k, &512f32.to_le_bytes());
        }
        let (tags, section, primitives, vertices) = (0x100, 0x200, 0x260, 0x270);
        put(TAGS, &array(TAGS, tags, 2));
        // The second tag from the second primitive on.
        put(tags, &[0u32, 7, 2, 9].map(u32::to_le_bytes).concat());
        put(SECTIONS, &array(SECTIONS, section, 1));
        put(section + PRIMITIVES, &array(section + PRIMITIVES, primitives, 2));
        put(section + VERTICES, &array(section + VERTICES, vertices, 30));
        put(section + OFFSET + 4, &(-512i32).to_le_bytes());
        // Two triangles in one, one in the other; the last vertex is in the place of the first.
        put(primitives, &[0, 1, 2, 3, 4, 2, 1, 1]);
        for (i, [x, z]) in [[0u16, 0], [512, 0], [512, 512], [0, 512], [0, 0]].into_iter().enumerate() {
            put(vertices + 6 * i, &[x.to_le_bytes(), 1024u16.to_le_bytes(), z.to_le_bytes()].concat());
        }
        let (at, triangles) = HknpMeshShape::new(&b, 0).triangles().unwrap();
        assert_eq!(at, [[0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]]);
        assert_eq!(triangles, [([0, 1, 2], 7), ([0, 2, 3], 7), ([0, 2, 1], 9)]);
    }

    #[test]
    fn a_section_with_float_vertices() {
        let mut b = vec![0u8; 0x300];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let array = |from: usize, to: usize, n: i32| [((to - from) as i32).to_le_bytes(), n.to_le_bytes()].concat();
        for k in 0..3 {
            put(STEPS + 4 * k, &512f32.to_le_bytes());
        }
        let (tags, section, primitives, vertices) = (0x100, 0x200, 0x260, 0x270);
        put(TAGS, &array(TAGS, tags, 1));
        put(tags, &[0u32, 7].map(u32::to_le_bytes).concat());
        put(SECTIONS, &array(SECTIONS, section, 1));
        put(section + PRIMITIVES, &array(section + PRIMITIVES, primitives, 1));
        put(section + VERTICES, &array(section + VERTICES, vertices, 36));
        put(section + OFFSET, &[i32::MAX; 3].map(i32::to_le_bytes).concat());
        put(primitives, &[0, 1, 2, 2]);
        let places = [[200.25f32, 162.1, 0.0], [0.0, 161.5, 250.0], [250.0, 160.0, 250.0]];
        put(vertices, &places.concat().iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let (at, triangles) = HknpMeshShape::new(&b, 0).triangles().unwrap();
        assert_eq!(at, places);
        assert_eq!(triangles, [([0, 1, 2], 7)]);
    }
}
