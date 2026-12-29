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
/// vertices; the size of a step of its tree's boxes, and what is taken off them.
pub const SECTION: usize = 0x40;
const TREE: usize = 0;
const PRIMITIVES: usize = 0x8;
const VERTICES: usize = 0x10;
const OFFSET: usize = 0x20;
const BOX_STEP: usize = 0x2c;
const BOX_OFFSET: usize = 0x38;

/// A node of a section's tree: four boxes in bytes (the four lowest x, the highest x, then y and z), then the four children:
/// nodes, or primitives in a leaf, whose third child is above its fourth.
const NODE: usize = 28;
/// A node of the sections' tree: four boxes in floats, the four children (nodes, or sections in a leaf), and whether it is a
/// leaf. The root is the second.
const TOP_NODE: usize = 0x80;
const TOP_CHILDREN: usize = 0x60;
const TOP_LEAF: usize = 0x70;
const TOP_ROOT: usize = 1;

/// The lowest and the highest corner of a box.
pub type Bounds = [[f32; 3]; 2];

/// What a change of heights made of a shape: its bounds, and how many sections have heights too far apart to hold.
#[derive(Debug, PartialEq)]
pub struct Fitted {
    pub bounds: Bounds,
    pub limited: usize,
}

const NOTHING: Bounds = [[f32::MAX; 3], [f32::MIN; 3]];

fn around(a: Bounds, b: Bounds) -> Bounds {
    [std::array::from_fn(|k| a[0][k].min(b[0][k])), std::array::from_fn(|k| a[1][k].max(b[1][k]))]
}

/// The shape at `at` in `bytes`.
pub struct HknpMeshShape<'a> {
    bytes: &'a mut [u8],
    at: usize,
}

const SHORT: &str = "the collision mesh is not all there";

impl<'a> HknpMeshShape<'a> {
    pub fn new(bytes: &'a mut [u8], at: usize) -> Self {
        Self { bytes, at }
    }

    fn get<const N: usize>(&self, at: usize) -> Result<[u8; N], String> {
        self.bytes.get(at..at + N).and_then(|b| b.try_into().ok()).ok_or_else(|| SHORT.to_string())
    }

    fn put(&mut self, at: usize, value: &[u8]) -> Result<(), String> {
        self.bytes.get_mut(at..at + value.len()).ok_or(SHORT)?.copy_from_slice(value);
        Ok(())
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
        (0..size / 6)
            .map(|i| {
                let v: [u8; 6] = self.get(first + i * 6)?;
                Ok(std::array::from_fn(|k| (offset[k] + i32::from(u16::from_le_bytes([v[2 * k], v[2 * k + 1]]))) as f32 / steps[k]))
            })
            .collect()
    }

    /// Every vertex, section by section.
    pub fn all_vertices(&self) -> Result<Vec<Vec<[f32; 3]>>, String> {
        (0..self.array(self.at + SECTIONS)?.1).map(|i| self.vertices(self.section(i)?)).collect()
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

    /// Gives every vertex the height `height` returns for its section, its place there and where it is, and makes the boxes
    /// around them fit again. A section's vertices are at most 65535 steps apart: where the heights are further, its highest
    /// one is right and the lowest are as low as they can be. Returns what changed, if anything did.
    pub fn set_heights(&mut self, height: impl Fn(usize, usize, [f32; 3]) -> f32) -> Result<Option<Fitted>, String> {
        let steps = self.float(self.at + STEPS + 4)?;
        let count = self.array(self.at + SECTIONS)?.1;
        let mut changes = Vec::new();
        let mut limited = 0;
        for index in 0..count {
            let section = self.section(index)?;
            let offset = self.int(section + OFFSET + 4)?;
            let vertices = self.vertices(section)?;
            let mut new: Vec<i32> = vertices.iter().enumerate().map(|(i, v)| (height(index, i, *v) * steps).round() as i32).collect();
            let high = new.iter().copied().max().unwrap_or(0);
            let lowest = high - i32::from(u16::MAX);
            limited += usize::from(new.iter().any(|&n| n < lowest));
            new.iter_mut().for_each(|n| *n = (*n).max(lowest));
            if vertices.iter().zip(&new).all(|(v, &n)| (v[1] * steps).round() as i32 == n) {
                continue;
            }
            let low = new.iter().copied().min().unwrap_or(0);
            let holds = |from: i32| from <= low && high - from <= i32::from(u16::MAX);
            let from = if holds(offset) { offset } else { low };
            changes.push((section, from, new));
        }
        if changes.is_empty() {
            return Ok(None);
        }
        for (section, from, new) in changes {
            self.put(section + OFFSET + 4, &from.to_le_bytes())?;
            let first = self.array(section + VERTICES)?.0;
            for (i, n) in new.into_iter().enumerate() {
                self.put(first + i * 6 + 2, &((n - from) as u16).to_le_bytes())?;
            }
            self.fit_section(section)?;
        }
        Ok(Some(Fitted { bounds: self.fit_top(TOP_ROOT)?, limited }))
    }

    /// The bounds of a section's vertices.
    fn bounds(&self, section: usize) -> Result<Bounds, String> {
        Ok(self.vertices(section)?.into_iter().fold(NOTHING, |b, v| around(b, [v, v])))
    }

    /// Makes the boxes of a section's tree again, in the steps they have if those reach, else in ones made for its height.
    fn fit_section(&mut self, section: usize) -> Result<(), String> {
        let [low, high] = self.bounds(section)?;
        let (step_at, offset_at) = (section + BOX_STEP + 4, section + BOX_OFFSET + 2);
        let (step, offset) = (self.float(step_at)?, i16::from_le_bytes(self.get(offset_at)?));
        if (low[1] / step).floor() < f32::from(offset) || (high[1] / step).ceil() - f32::from(offset) > 255.0 {
            // A box may reach one step past the vertices at both ends; the lowest box starts at the offset, an i16.
            let step = ((high[1] - low[1]) / 253.0).max(low[1].abs() / f32::from(i16::MAX)).max(f32::MIN_POSITIVE);
            self.put(step_at, &step.to_le_bytes())?;
            self.put(offset_at, &((low[1] / step).floor() as i16).to_le_bytes())?;
        }
        let vertices = self.vertices(section)?;
        self.fit_node(section, 0, &vertices, 0).map(|_| ())
    }

    fn fit_node(&mut self, section: usize, index: usize, vertices: &[[f32; 3]], depth: usize) -> Result<Bounds, String> {
        let ((tree, nodes), (primitives, _)) = (self.array(section + TREE)?, self.array(section + PRIMITIVES)?);
        if index >= nodes || depth > nodes {
            return Err(SHORT.into());
        }
        let at = tree + index * NODE;
        let mut node: [u8; NODE] = self.get(at)?;
        let children = [node[24], node[25], node[26], node[27]].map(usize::from);
        let leaf = children[2] > children[3];
        let step = self.float(section + BOX_STEP + 4)?;
        let offset = f32::from(i16::from_le_bytes(self.get(section + BOX_OFFSET + 2)?));
        let mut all = NOTHING;
        for (k, child) in children.into_iter().enumerate() {
            // A place without a child has its lowest x above its highest.
            if node[k] > node[4 + k] {
                continue;
            }
            let bounds = if leaf {
                let of: [u8; 4] = self.get(primitives + child * 4)?;
                let mut b = NOTHING;
                for v in of {
                    let v = *vertices.get(usize::from(v)).ok_or(SHORT)?;
                    b = around(b, [v, v]);
                }
                b
            } else {
                self.fit_node(section, child, vertices, depth + 1)?
            };
            node[8 + k] = ((bounds[0][1] / step).floor() - offset) as u8;
            node[12 + k] = ((bounds[1][1] / step).ceil() - offset) as u8;
            all = around(all, bounds);
        }
        self.put(at, &node)?;
        Ok(all)
    }

    /// Makes the boxes of the sections' tree again from node `index` down, and returns what they are around.
    fn fit_top(&mut self, index: usize) -> Result<Bounds, String> {
        let (tree, nodes) = self.top_tree()?;
        if index >= nodes {
            return Err(SHORT.into());
        }
        let at = tree + index * TOP_NODE;
        let leaf = self.int(at + TOP_LEAF)? & 1 != 0;
        let mut all = NOTHING;
        for k in 0..4 {
            if self.float(at + k * 4)? > self.float(at + 0x10 + k * 4)? {
                continue;
            }
            let child = self.int(at + TOP_CHILDREN + k * 4)? as usize;
            // The nodes below come after.
            let bounds = if leaf {
                self.bounds(self.section(child)?)?
            } else if child > index {
                self.fit_top(child)?
            } else {
                return Err(SHORT.into());
            };
            self.put(at + 0x20 + k * 4, &bounds[0][1].to_le_bytes())?;
            self.put(at + 0x30 + k * 4, &bounds[1][1].to_le_bytes())?;
            all = around(all, bounds);
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shape of one section with two triangles, 4 m apart in x.
    fn shape() -> Vec<u8> {
        let mut b = vec![0u8; 0x300];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let array = |from: usize, to: usize, n: i32| [((to - from) as i32).to_le_bytes(), n.to_le_bytes()].concat();
        for k in 0..3 {
            put(STEPS + 4 * k, &512f32.to_le_bytes());
        }
        let (top, section, tree, primitives, vertices) = (0x100, 0x200, 0x240, 0x260, 0x270);
        put(TOP_TREE, &((top - TOP_TREE) as i64).to_le_bytes());
        put(TOP_TREE_COUNT, &2i32.to_le_bytes());
        put(SECTIONS, &array(SECTIONS, section, 1));
        let root = top + TOP_NODE;
        for k in 0..4usize {
            for axis in 0..3 {
                let (low, high) = if k == 0 { (0f32, 5f32) } else { (f32::MAX, f32::MIN) };
                put(root + axis * 0x20 + k * 4, &low.to_le_bytes());
                put(root + axis * 0x20 + 0x10 + k * 4, &high.to_le_bytes());
            }
        }
        put(root + TOP_LEAF, &1i32.to_le_bytes());
        put(section + TREE, &array(section + TREE, tree, 1));
        put(section + PRIMITIVES, &array(section + PRIMITIVES, primitives, 2));
        put(section + VERTICES, &array(section + VERTICES, vertices, 36));
        for k in 0..3 {
            put(section + BOX_STEP + 4 * k, &0.1f32.to_le_bytes());
        }
        // Children 0 and 1 (then 1 above 0, as in a leaf), two places empty.
        put(tree, &[0, 40, 255, 255, 10, 50, 0, 0, 0, 0, 255, 255, 1, 1, 0, 0, 0, 0, 255, 255, 10, 10, 0, 0, 0, 1, 1, 0]);
        put(primitives, &[0, 1, 2, 2, 3, 4, 5, 5]);
        for (i, [x, z]) in [[0u16, 0], [512, 0], [0, 512], [2048, 0], [2560, 0], [2048, 512]].into_iter().enumerate() {
            put(vertices + 6 * i, &[x.to_le_bytes(), 0u16.to_le_bytes(), z.to_le_bytes()].concat());
        }
        b
    }

    #[test]
    fn heights_and_their_boxes() {
        let mut b = shape();
        let mut mesh = HknpMeshShape::new(&mut b, 0);
        assert_eq!(mesh.set_heights(|_, _, v| v[1]), Ok(None));
        // The second triangle goes up by 200 m, further from the first than a section reaches: the top is right.
        let far = mesh.set_heights(|_, i, _| if i > 2 { 200.0 } else { 0.0 }).unwrap().unwrap();
        assert_eq!((far.bounds[1][1], far.limited), (200.0, 1));
        assert_eq!(far.bounds[0][1], 200.0 - 65535.0 / 512.0);
        // Then to 100 m, more than the boxes' first steps reach.
        let fitted = mesh.set_heights(|_, i, _| if i > 2 { 100.0 } else { 0.0 }).unwrap().unwrap();
        assert_eq!(fitted, Fitted { bounds: [[0.0, 0.0, 0.0], [5.0, 100.0, 1.0]], limited: 0 });
        assert_eq!(mesh.all_vertices().unwrap()[0].iter().map(|v| v[1]).collect::<Vec<_>>(), [0.0, 0.0, 0.0, 100.0, 100.0, 100.0]);
        let step = mesh.float(0x200 + BOX_STEP + 4).unwrap();
        let (low, high) = (f32::from(b[0x240 + 9]) * step, f32::from(b[0x240 + 13]) * step);
        assert!(low <= 100.0 && low > 99.0 && high >= 100.0 && high < 101.0, "{low} {high}");
        assert_eq!((b[0x240 + 8], b[0x240 + 12]), (0, 0));
        // The places without a child stay as they were.
        assert_eq!(b[0x240 + 10..0x240 + 12], [255, 255]);
    }
}
