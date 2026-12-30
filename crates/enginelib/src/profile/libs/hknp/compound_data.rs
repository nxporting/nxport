// An hknpCompoundShape as a Havok tagfile holds it (a static compound file's bodies): the shape, its array of instances, its
// tree of boxes (hkcdSimdTree) and, after those, the shapes the instances point at. Instances come and go by making these
// again: the objects after the tree move as they are (what points inside them keeps its distance), the array and the tree
// are written new, and what points from the first part to the second (each instance's shape, the tree) is set again.

use crate::profile::libs::hk::tagfile::Tagfile;

/// What the shape's object is made of, by offset (the shape starts the data).
const COUNT: usize = 0x50;
const CAPACITY: usize = 0x54;
const FREE: usize = 0x58;
const IN_USE: usize = 0x5c;
const ARRAY: usize = 0x48;
const KEY_BITS: usize = 0x1c;
const BOX_MIN: usize = 0x70;
const BOX_MAX: usize = 0x80;
const RADIUS: usize = 0x90;
const KEYS: usize = 0x98;
const TREE: usize = 0xe8;
const NODES: usize = 0xf0;
const ROOT: usize = 0xf8;
const TREE_TYPE: usize = 0x100;
const SHAPE_TYPE: usize = 0x18;
/// The shape type of a compound, and the tree type the files use (a simd tree).
const COMPOUND: u8 = 11;
const SIMD_TREE: u8 = 2;
/// The shape's object, which the array follows.
const OBJECT: usize = 0x110;
/// An instance and a node of the tree.
pub const INSTANCE: usize = 0x40;
const NODE: usize = 0x80;
/// The root's index in the tree's nodes (the first is empty).
const ROOT_NODE: u32 = 1;
const NO_CHILD: u32 = u32::MAX;

/// Where an instance has its members.
const ROTATION: usize = 0;
const TRANSLATION: usize = 0x10;
const SCALE: usize = 0x20;
const TAG: usize = 0x2c;
const SHAPE: usize = 0x30;

/// What a box that holds nothing has: the lanes of a tree node that are not used.
const EMPTY_LOW: f32 = f32::from_bits(0x7f7f_ffee);
const EMPTY_HIGH: f32 = f32::from_bits(0xff7f_ffee);

/// The lowest and the highest corner of a box.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aabb {
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

impl Aabb {
    pub fn around(&self, o: &Aabb) -> Aabb {
        Aabb { lo: std::array::from_fn(|k| self.lo[k].min(o.lo[k])), hi: std::array::from_fn(|k| self.hi[k].max(o.hi[k])) }
    }

    pub fn contains(&self, o: &Aabb) -> bool {
        (0..3).all(|k| self.lo[k] <= o.lo[k] && o.hi[k] <= self.hi[k])
    }

    pub fn overlaps(&self, o: &Aabb) -> bool {
        (0..3).all(|k| self.lo[k] <= o.hi[k] && o.lo[k] <= self.hi[k])
    }

    /// The box around this one scaled, turned by the quaternion `q` (x, y, z, w) and moved.
    pub fn placed(&self, q: [f32; 4], t: [f32; 3], s: [f32; 3]) -> Aabb {
        let mut out = Aabb { lo: [f32::MAX; 3], hi: [f32::MIN; 3] };
        for c in 0..8 {
            let p: [f32; 3] = std::array::from_fn(|k| if c >> k & 1 == 0 { self.lo[k] } else { self.hi[k] } * s[k]);
            let w = turn(q, p);
            for k in 0..3 {
                out.lo[k] = out.lo[k].min(w[k] + t[k]);
                out.hi[k] = out.hi[k].max(w[k] + t[k]);
            }
        }
        out
    }
}

fn turn(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [x, y, z, w] = q;
    let t = [2.0 * (y * v[2] - z * v[1]), 2.0 * (z * v[0] - x * v[2]), 2.0 * (x * v[1] - y * v[0])];
    [v[0] + w * t[0] + (y * t[2] - z * t[1]), v[1] + w * t[1] + (z * t[0] - x * t[2]), v[2] + w * t[2] + (x * t[1] - y * t[0])]
}

/// An instance of a shape in a compound: its 0x40 bytes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Instance(pub [u8; INSTANCE]);

impl Instance {
    fn floats<const N: usize>(&self, at: usize) -> [f32; N] {
        std::array::from_fn(|k| f32::from_le_bytes(self.0[at + 4 * k..at + 4 * k + 4].try_into().unwrap()))
    }

    fn put(&mut self, at: usize, v: &[f32]) {
        v.iter().enumerate().for_each(|(k, x)| self.0[at + 4 * k..at + 4 * k + 4].copy_from_slice(&x.to_le_bytes()));
    }

    pub fn rotation(&self) -> [f32; 4] {
        self.floats(ROTATION)
    }

    pub fn translation(&self) -> [f32; 3] {
        self.floats(TRANSLATION)
    }

    pub fn scale(&self) -> [f32; 3] {
        self.floats(SCALE)
    }

    pub fn set_place(&mut self, rotation: [f32; 4], translation: [f32; 3], scale: [f32; 3]) {
        self.put(ROTATION, &rotation);
        self.put(TRANSLATION, &translation);
        self.put(SCALE, &scale);
    }

    pub fn tag(&self) -> u16 {
        u16::from_le_bytes([self.0[TAG], self.0[TAG + 1]])
    }

    pub fn set_tag(&mut self, tag: u16) {
        self.0[TAG..TAG + 2].copy_from_slice(&tag.to_le_bytes());
    }
}

/// A node of the tree: the boxes of its four lanes (low x, high x, low y, high y, low z, high z, each of four), what each lane
/// holds (a node, or in a leaf an instance) and whether the node is a leaf.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Node {
    pub boxes: [[f32; 4]; 6],
    pub lanes: [u32; 4],
    pub leaf: bool,
}

impl Node {
    fn empty() -> Node {
        let boxes = std::array::from_fn(|r| [if r % 2 == 0 { EMPTY_LOW } else { EMPTY_HIGH }; 4]);
        Node { boxes, lanes: [0; 4], leaf: false }
    }

    fn read(b: &[u8]) -> Node {
        let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        Node {
            boxes: std::array::from_fn(|r| std::array::from_fn(|l| f(16 * r + 4 * l))),
            lanes: std::array::from_fn(|l| u(0x60 + 4 * l)),
            leaf: u(0x70) & 1 != 0,
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        self.boxes.iter().flatten().for_each(|f| out.extend_from_slice(&f.to_le_bytes()));
        self.lanes.iter().for_each(|l| out.extend_from_slice(&l.to_le_bytes()));
        out.extend_from_slice(&u32::from(self.leaf).to_le_bytes());
        out.extend_from_slice(&[0; 12]);
    }

    /// The box of lane `l`, if it holds something.
    fn lane(&self, l: usize) -> Option<Aabb> {
        let used = if self.leaf { self.lanes[l] != NO_CHILD } else { self.lanes[l] != 0 };
        used.then(|| Aabb {
            lo: [self.boxes[0][l], self.boxes[2][l], self.boxes[4][l]],
            hi: [self.boxes[1][l], self.boxes[3][l], self.boxes[5][l]],
        })
    }
}

/// The tree of a set of boxes (the index is the instance): four lanes to a node, a node with no more than four boxes a leaf, else the
/// boxes split in half along the longest side of their centres, twice. The first node is empty.
pub fn build_tree(boxes: &[Aabb]) -> Result<Vec<Node>, String> {
    if boxes.is_empty() {
        return Err("a compound shape with no instances".to_string());
    }
    let mut nodes = vec![Node::empty()];
    let mut all: Vec<usize> = (0..boxes.len()).collect();
    place(&mut all, boxes, &mut nodes);
    Ok(nodes)
}

fn around(ids: &[usize], boxes: &[Aabb]) -> Aabb {
    ids.iter().map(|&i| boxes[i]).reduce(|a, b| a.around(&b)).unwrap()
}

/// Splits `ids` in half along the longest side of the centres' box.
fn halve<'a>(ids: &'a mut [usize], boxes: &[Aabb]) -> (&'a mut [usize], &'a mut [usize]) {
    let centre = |i: usize, k: usize| boxes[i].lo[k] + boxes[i].hi[k];
    let side = |k: usize| {
        let (lo, hi) = ids.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &i| (lo.min(centre(i, k)), hi.max(centre(i, k))));
        hi - lo
    };
    let axis = (0..3).max_by(|&a, &b| side(a).total_cmp(&side(b))).unwrap();
    ids.sort_by(|&a, &b| centre(a, axis).total_cmp(&centre(b, axis)).then(a.cmp(&b)));
    ids.split_at_mut(ids.len() / 2)
}

/// Makes the node of `ids` and what is below it; returns its index.
fn place(ids: &mut [usize], boxes: &[Aabb], nodes: &mut Vec<Node>) -> u32 {
    let index = nodes.len() as u32;
    nodes.push(Node::empty());
    let mut node = Node::empty();
    let set = |l: usize, b: Aabb, what: u32, node: &mut Node| {
        for k in 0..3 {
            node.boxes[2 * k][l] = b.lo[k];
            node.boxes[2 * k + 1][l] = b.hi[k];
        }
        node.lanes[l] = what;
    };
    if ids.len() <= 4 {
        ids.sort_unstable();
        node.leaf = true;
        node.lanes = [NO_CHILD; 4];
        for (l, &i) in ids.iter().enumerate() {
            set(l, boxes[i], i as u32, &mut node);
        }
    } else {
        let (a, b) = halve(ids, boxes);
        let (c, d) = halve(a, boxes);
        let (e, f) = halve(b, boxes);
        for (l, group) in [c, d, e, f].into_iter().enumerate() {
            let b = around(group, boxes);
            let child = place(group, boxes, nodes);
            set(l, b, child, &mut node);
        }
    }
    nodes[index as usize] = node;
    index
}

/// What a tree finds: the instances whose boxes overlap `query`.
pub fn find(nodes: &[Node], query: &Aabb) -> Vec<u32> {
    let mut out = Vec::new();
    let mut stack = vec![ROOT_NODE];
    while let Some(i) = stack.pop() {
        let Some(node) = nodes.get(i as usize) else { continue };
        for l in 0..4 {
            let Some(b) = node.lane(l) else { continue };
            if !b.overlaps(query) {
                continue;
            }
            if node.leaf {
                out.push(node.lanes[l]);
            } else {
                stack.push(node.lanes[l]);
            }
        }
    }
    out.sort_unstable();
    out
}

/// A compound shape in its tagfile.
#[derive(Clone, PartialEq, Debug)]
pub struct CompoundData {
    file: Tagfile,
    names: Vec<String>,
}

fn int(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn float(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn long(b: &[u8], at: usize) -> i64 {
    i64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

impl CompoundData {
    /// The compound shape `file` holds, if it is laid out as the baked files have it: the shape first, its instances right
    /// after, its tree right after them, and nothing else pointing into those.
    pub fn new(file: Tagfile) -> Result<Self, String> {
        let names = file.type_names()?;
        let items = file.items()?;
        let data = file.data()?;
        let name = |i: usize| items.get(i).map(|it| file.type_name(&names, it)).unwrap_or_default();
        let bad = |what: &str| Err(format!("a compound shape's {what} are not as the baked files have them"));
        if name(1) != "hknpCompoundShape" || name(2) != "hkFreeListArrayElement" || name(3) != "hkcdSimdTree::Node" {
            return bad("items");
        }
        if data.len() < OBJECT || data[SHAPE_TYPE] != COMPOUND || data[TREE_TYPE] != SIMD_TREE {
            return bad("kind");
        }
        let n = int(data, COUNT);
        if n < 1 || items[1].offset != 0 || items[2].offset as usize != OBJECT || items[2].count as i32 != n {
            return bad("instances");
        }
        let tree = OBJECT + INSTANCE * n as usize;
        let nodes = int(data, NODES);
        if items[3].offset as usize != tree
            || items[3].count as i32 != nodes
            || data.len() < tree + NODE * nodes as usize
            || int(data, CAPACITY) != 0
            || int(data, FREE) != -1
            || int(data, IN_USE) != n
            || long(data, ARRAY) != (OBJECT - ARRAY) as i64
            || long(data, TREE) != (tree - TREE) as i64
            || int(data, ROOT) != ROOT_NODE as i32
        {
            return bad("arrays");
        }
        Ok(CompoundData { file, names })
    }

    pub fn into_file(self) -> Tagfile {
        self.file
    }

    pub fn file(&self) -> &Tagfile {
        &self.file
    }

    fn data(&self) -> &[u8] {
        self.file.data().expect("checked in new")
    }

    pub fn len(&self) -> usize {
        int(self.data(), COUNT) as usize
    }

    fn tree_at(&self) -> usize {
        OBJECT + INSTANCE * self.len()
    }

    fn node_count(&self) -> usize {
        int(self.data(), NODES) as usize
    }

    pub fn instance(&self, i: usize) -> Instance {
        let at = OBJECT + INSTANCE * i;
        Instance(self.data()[at..at + INSTANCE].try_into().unwrap())
    }

    /// Where in the data the shape of instance `i` is.
    pub fn child(&self, i: usize) -> usize {
        let at = OBJECT + INSTANCE * i + SHAPE;
        (at as i64 + long(self.data(), at)) as usize
    }

    pub fn set_tag(&mut self, i: usize, tag: u16) {
        let at = OBJECT + INSTANCE * i + TAG;
        self.file.data_mut().expect("checked in new")[at..at + 2].copy_from_slice(&tag.to_le_bytes());
    }

    pub fn tree(&self) -> Vec<Node> {
        let data = self.data();
        (0..self.node_count()).map(|i| Node::read(&data[self.tree_at() + NODE * i..])).collect()
    }

    /// The box the tree has for each instance.
    pub fn boxes(&self) -> Result<Vec<Aabb>, String> {
        let nodes = self.tree();
        let mut out: Vec<Option<Aabb>> = vec![None; self.len()];
        let mut stack = vec![ROOT_NODE];
        let mut seen = vec![false; nodes.len()];
        while let Some(i) = stack.pop() {
            let node = nodes.get(i as usize).filter(|_| !std::mem::replace(&mut seen[i as usize], true)).ok_or("a compound shape's tree is not a tree")?;
            for l in 0..4 {
                let Some(b) = node.lane(l) else { continue };
                if node.leaf {
                    *out.get_mut(node.lanes[l] as usize).ok_or("a compound shape's tree names an instance it has not")? = Some(b);
                } else {
                    stack.push(node.lanes[l]);
                }
            }
        }
        out.into_iter().map(|b| b.ok_or_else(|| "a compound shape's tree lacks an instance".to_string())).collect()
    }

    /// The box the shape has around it, as stored.
    pub fn bounds(&self) -> Aabb {
        let d = self.data();
        Aabb { lo: [float(d, BOX_MIN), float(d, BOX_MIN + 4), float(d, BOX_MIN + 8)], hi: [float(d, BOX_MAX), float(d, BOX_MAX + 4), float(d, BOX_MAX + 8)] }
    }

    /// The class of the object at `at` in the data.
    fn class_at(&self, at: usize) -> Result<String, String> {
        let items = self.file.items()?;
        let item = items.iter().skip(1).find(|it| it.offset as usize == at && it.count == 1).ok_or("a shape is not one of the file's items")?;
        Ok(self.file.type_name(&self.names, item))
    }

    /// The number the shape at `at` adds to its compound's count of shape keys.
    pub fn keys_of(&self, at: usize) -> Result<i32, String> {
        let d = self.data();
        Ok(match self.class_at(at)?.as_str() {
            // A section of the mesh has keys for 512 primitives; the sections' count is rounded up to a power of two.
            "hknpMeshShape" => 512 * (int(d, at + 0x94).max(1) as u32).next_power_of_two() as i32,
            "hknpCompoundShape" => int(d, at + KEYS),
            _ => 1,
        })
    }

    /// The box around the shape at `at`, in its own space.
    pub fn local_bounds(&self, at: usize) -> Result<Aabb, String> {
        let d = self.data();
        let cut = || "a shape is cut off".to_string();
        let class = self.class_at(at)?;
        match class.as_str() {
            "hknpCompoundShape" => Ok(Aabb {
                lo: [float(d, at + BOX_MIN), float(d, at + BOX_MIN + 4), float(d, at + BOX_MIN + 8)],
                hi: [float(d, at + BOX_MAX), float(d, at + BOX_MAX + 4), float(d, at + BOX_MAX + 8)],
            }),
            "hknpMeshShape" => {
                // The root, the second node of the tree of sections: four boxes of floats.
                let tree = (at + 0x78) as i64 + long(d, at + 0x78);
                let node = usize::try_from(tree).map_err(|_| cut())? + NODE;
                let lane = |l: usize| {
                    let f = |r: usize| float(d, node + 16 * r + 4 * l);
                    (f(0) <= f(1) && f(2) <= f(3) && f(4) <= f(5)).then_some(Aabb { lo: [f(0), f(2), f(4)], hi: [f(1), f(3), f(5)] })
                };
                (0..4).filter_map(lane).reduce(|a, b| a.around(&b)).ok_or_else(|| "a mesh shape has no box".to_string())
            }
            "hknpBoxShape" | "hknpConvexShape" | "hknpSphereShape" | "hknpCapsuleShape" | "hknpCylinderShape" => {
                // The vertices, and the radius all round them.
                let radius = float(d, at + 0x20);
                let list = (at + 0x40) as i64 + i64::from(int(d, at + 0x40));
                let (list, count) = (usize::try_from(list).map_err(|_| cut())?, int(d, at + 0x44) as usize);
                let points = (0..count).map(|i| std::array::from_fn::<f32, 3, _>(|k| float(d, list + 12 * i + 4 * k)));
                let lo = points.clone().fold([f32::MAX; 3], |a, p| std::array::from_fn(|k| a[k].min(p[k])));
                let hi = points.fold([f32::MIN; 3], |a, p| std::array::from_fn(|k| a[k].max(p[k])));
                Ok(Aabb { lo: lo.map(|v| v - radius), hi: hi.map(|v| v + radius) })
            }
            other => Err(format!("the box of a {other} is not known")),
        }
    }

    /// The box an instance has in the compound: the shape's box carried by the instance's place.
    pub fn instance_box(&self, instance: &Instance, child: usize) -> Result<Aabb, String> {
        Ok(self.local_bounds(child)?.placed(instance.rotation(), instance.translation(), instance.scale()))
    }

    /// Takes the instances `remove` out, gives those of `replace` their new instances (the same shape, its box made again) and
    /// puts `add` after the others (each with where its shape is in the data, which an instance of this shape names, and its
    /// box). Returns the new index of every instance there was (None if taken out)
    /// and of each one added. The tree, the box, the counts and the offsets of what follows are made again.
    pub fn edit(
        &mut self,
        remove: &[usize],
        replace: &[(usize, Instance)],
        add: &[(Instance, usize, Aabb)],
    ) -> Result<(Vec<Option<usize>>, Vec<usize>), String> {
        let n = self.len();
        if remove.iter().any(|&i| i >= n) {
            return Err("an instance to remove is not in the compound shape".to_string());
        }
        let boxes = self.boxes()?;
        let old_tree_end = self.tree_at() + NODE * self.node_count();
        let mut kept: Vec<(Instance, usize, Aabb)> = Vec::new();
        let mut map = vec![None; n];
        for i in (0..n).filter(|i| !remove.contains(i)) {
            map[i] = Some(kept.len());
            match replace.iter().find(|r| r.0 == i) {
                Some((_, now)) => kept.push((*now, self.child(i), self.instance_box(now, self.child(i))?)),
                None => kept.push((self.instance(i), self.child(i), boxes[i])),
            }
        }
        let added: Vec<usize> = (kept.len()..kept.len() + add.len()).collect();
        kept.extend(add.iter().copied());
        if kept.is_empty() {
            return Err("a compound shape cannot lose its last instance".to_string());
        }
        if kept.iter().any(|(_, child, _)| *child < old_tree_end) {
            return Err("a shape of a compound shape is inside what is made again".to_string());
        }
        let m = kept.len();
        let tree = build_tree(&kept.iter().map(|k| k.2).collect::<Vec<_>>())?;
        let new_tree_at = OBJECT + INSTANCE * m;
        let new_end = new_tree_at + NODE * tree.len();
        let delta = new_end as i64 - old_tree_end as i64;
        let moved = |at: usize| (at as i64 + delta) as usize;
        let keys = kept.iter().try_fold(0i32, |sum, (_, child, _)| self.keys_of(*child).map(|k| sum + k))?;
        let all = kept.iter().map(|k| k.2).reduce(|a, b| a.around(&b)).unwrap();
        let half = [0, 1, 2].map(|k| (all.hi[k] - all.lo[k]) * 0.5);
        let radius = (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]).sqrt();

        let old = self.data();
        let mut data = old[..OBJECT].to_vec();
        let put_int = |data: &mut Vec<u8>, at: usize, v: i32| data[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put_int(&mut data, COUNT, m as i32);
        put_int(&mut data, IN_USE, m as i32);
        data[KEY_BITS] = (usize::BITS - m.leading_zeros()) as u8;
        for k in 0..3 {
            data[BOX_MIN + 4 * k..BOX_MIN + 4 * k + 4].copy_from_slice(&all.lo[k].to_le_bytes());
            data[BOX_MAX + 4 * k..BOX_MAX + 4 * k + 4].copy_from_slice(&all.hi[k].to_le_bytes());
        }
        data[RADIUS..RADIUS + 4].copy_from_slice(&radius.to_le_bytes());
        put_int(&mut data, KEYS, keys);
        data[TREE..TREE + 8].copy_from_slice(&((new_tree_at - TREE) as i64).to_le_bytes());
        put_int(&mut data, NODES, tree.len() as i32);
        for (i, (instance, child, _)) in kept.iter().enumerate() {
            let at = OBJECT + INSTANCE * i;
            let mut bytes = instance.0;
            let rel = moved(*child) as i64 - (at + SHAPE) as i64;
            bytes[SHAPE..SHAPE + 8].copy_from_slice(&rel.to_le_bytes());
            data.extend_from_slice(&bytes);
        }
        for node in &tree {
            node.write(&mut data);
        }
        data.extend_from_slice(&old[old_tree_end..]);

        let mut items = self.file.items()?;
        items[2].count = m as u32;
        items[3].offset = new_tree_at as u32;
        items[3].count = tree.len() as u32;
        for item in items.iter_mut().skip(4) {
            if (item.offset as usize) < old_tree_end {
                return Err("an object of a compound shape's data is inside what is made again".to_string());
            }
            item.offset = moved(item.offset as usize) as u32;
        }
        *self.file.data_mut()? = data;
        self.file.set_items(&items)?;
        // The section it is in is whole 16-byte steps.
        let size = self.file.root.size();
        self.file.tail = vec![0; (16 - size % 16) % 16];
        Ok((map, added))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(n: usize) -> Vec<Aabb> {
        (0..n)
            .map(|i| {
                let (x, z) = ((i % 7) as f32 * 5.0, (i / 7) as f32 * 5.0);
                Aabb { lo: [x, 0.0, z], hi: [x + 3.0, 2.0 + (i % 3) as f32, z + 3.0] }
            })
            .collect()
    }

    #[test]
    fn the_tree_finds_every_box() {
        for n in [1, 2, 4, 5, 8, 13, 57, 132] {
            let boxes = boxes(n);
            let nodes = build_tree(&boxes).unwrap();
            for (i, b) in boxes.iter().enumerate() {
                assert!(find(&nodes, b).contains(&(i as u32)), "{n} boxes, {i}");
            }
            // Against the boxes themselves, for every query of a grid.
            for qx in 0..9 {
                for qz in 0..20 {
                    let q = Aabb { lo: [qx as f32 * 4.0, 0.5, qz as f32 * 2.0], hi: [qx as f32 * 4.0 + 1.0, 1.0, qz as f32 * 2.0 + 1.0] };
                    let want: Vec<u32> = (0..n as u32).filter(|&i| boxes[i as usize].overlaps(&q)).collect();
                    assert_eq!(find(&nodes, &q), want);
                }
            }
            // Every node is used once and holds the boxes of what is below it.
            let reached = nodes[1..].iter().map(|nd| (0..4).filter(|&l| nd.lane(l).is_some()).count()).sum::<usize>();
            assert!(reached >= n);
        }
    }

    #[test]
    fn empty_lanes_hold_nothing() {
        let nodes = build_tree(&boxes(2)).unwrap();
        assert_eq!(nodes.len(), 2);
        assert!(nodes[1].leaf && nodes[1].lanes == [0, 1, NO_CHILD, NO_CHILD]);
        assert_eq!(nodes[0], Node::empty());
        let mut bytes = Vec::new();
        nodes[1].write(&mut bytes);
        assert_eq!(bytes.len(), NODE);
        assert_eq!(Node::read(&bytes), nodes[1]);
    }

    #[test]
    fn a_placed_box() {
        let b = Aabb { lo: [-1.0, 0.0, -2.0], hi: [1.0, 2.0, 2.0] };
        let identity = b.placed([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        assert_eq!(identity, Aabb { lo: [9.0, 0.0, -2.0], hi: [11.0, 2.0, 2.0] });
        // A quarter turn about y: x and z trade places.
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let turned = b.placed([0.0, h, 0.0, h], [0.0; 3], [1.0, 2.0, 1.0]);
        assert!((turned.lo[0] + 2.0).abs() < 1e-5 && (turned.hi[2] - 1.0).abs() < 1e-5 && (turned.hi[1] - 4.0).abs() < 1e-5);
    }
}
