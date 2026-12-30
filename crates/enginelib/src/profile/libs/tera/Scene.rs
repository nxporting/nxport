// tera::Scene: the terrain of a loaded area, a quadtree of tiles, as the game's ground-height query walks them. The world is cut
// into square cells, each in four, to the depth tiles exist at. A node holds the resources of its cell, one for each
// resource type the terrain has (heights are one), and a tile is such a resource with the cell it covers. TotK 1.1.2
// names its heap (main+0xddc2a8) and compares its name at +0x40 to choose the active one (main+0xdd876c).

use crate::guest::memory::{read_f32, read_u32, read_u64, read_u8};
use crate::profile::given::{in_main, Given};
use crate::profile::libs::tera::height_map_resource::HeightMapResource;
use crate::profile::libs::tera::image_resource::ImageResource;

/// A tera::Scene.
#[derive(Clone, Copy)]
pub struct Scene(pub u64);

/// A tile of the tree: its resource, and the cell it covers (centre and side, in world units; x and z).
#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub resource: ImageResource,
    /// The tile's record in its node (it keeps the tile's range of heights), and the node.
    pub entry: u64,
    pub node: u64,
    /// The node's depth, and its place among the cells of that depth (two bits for each depth, the last quarter lowest).
    pub level: u32,
    pub index: u32,
    pub center: [f32; 2],
    pub size: f32,
}

impl Scene {
    /// The tree, while the game has terrain loaded.
    pub fn current() -> Option<Self> {
        let at = AT.get()?;
        let owner = Self::owner()?;
        (read_u8(owner + at.active)? != 0).then_some(())?;
        read_u64(owner + at.tree).filter(|&t| t != 0).map(Self)
    }

    /// The object that keeps the scenes by their names, and the one in use. The binaries searched do not name its class; it
    /// is neither the ImageResourceMgr nor the object the scenes are made through.
    pub fn owner() -> Option<u64> {
        read_u64(in_main(AT.get()?.owner as usize)).and_then(read_u64)
    }

    /// The type byte and the slot in a node's mask of the resource type whose object has the virtual method table at
    /// main+`vtable`.
    pub fn resource_type(&self, vtable: u64) -> Option<(u8, u32)> {
        let at = AT.get()?;
        let count = read_u32(self.0 + at.types_count)? as u64;
        let types = read_u64(self.0 + at.types)?;
        (0..count).find_map(|i| {
            let t = read_u64(types + i * 8)?;
            let object = read_u64(t + at.type_object)?;
            (read_u64(object)? == in_main(vtable as usize)).then(|| Some((read_u8(t)?, u32::from(read_u8(t + 1)?))))?
        })
    }

    /// The object of the resource type whose object has the virtual method table at main+`vtable`.
    pub fn type_object(&self, vtable: u64) -> Option<u64> {
        let at = AT.get()?;
        let count = read_u32(self.0 + at.types_count)? as u64;
        let types = read_u64(self.0 + at.types)?;
        (0..count).find_map(|i| {
            let object = read_u64(read_u64(types + i * 8)? + at.type_object)?;
            (read_u64(object)? == in_main(vtable as usize)).then_some(object)
        })
    }

    /// The physics material of each terrain material index: the game's own table the CPU readers of the ground index.
    pub fn physics_materials(&self) -> Option<Vec<u32>> {
        let at = AT.get()?;
        let owner = read_u64(read_u64(self.0 + at.materials)?)?;
        let count = read_u32(owner + at.materials_count)? as u64;
        let table = read_u64(owner + at.materials_table)?;
        (0..count).map(|i| read_u32(table + i * 8)).collect()
    }

    /// The record `node` has for the resource type in `slot`: the resource, its state and so on.
    pub fn entry_of(&self, node: u64, slot: u32) -> Option<u64> {
        let at = AT.get()?;
        let mask = read_u32(node + at.node_mask)?;
        (mask >> slot & 1 != 0).then_some(())?;
        let index = (mask & !(u32::MAX << slot)).count_ones();
        read_u64(read_u64(node + at.node_entries)? + u64::from(index) * 8).filter(|&e| e != 0)
    }

    /// The height range the texels map onto: the lowest and the highest height.
    pub fn range(&self) -> Option<(f32, f32)> {
        let at = AT.get()?;
        Some((read_f32(self.0 + at.low)?, read_f32(self.0 + at.high)?))
    }

    /// The tile the game takes the ground height at the world point (x, z) from: the deepest node of the cell holding the
    /// point whose tile is loaded, else the nearest above. None where no tile is loaded.
    pub fn tile_at(&self, x: f32, z: f32) -> Option<Tile> {
        self.tile_and_cell_at(x, z).map(|(tile, _)| tile)
    }

    /// As `tile_at`, with the square around the point the answer is the same in: [x0, z0, x1, z1], the last two outside it.
    pub fn tile_and_cell_at(&self, x: f32, z: f32) -> Option<(Tile, [f32; 4])> {
        let at = AT.get()?;
        let dirs = read_u64(in_main(at.child_offsets as usize))?;
        let dir = |q: u32| Some([read_f32(dirs + u64::from(q) * 8)?, read_f32(dirs + u64::from(q) * 8 + 4)?]);
        let (slot, _) = self.height_type()?;
        // The root's cell.
        let scale = read_f32(self.0 + at.scale)?;
        let mut center = [scale * read_f32(self.0 + at.origin_x)? + read_f32(self.0 + at.shift_x)?, scale * read_f32(self.0 + at.origin_z)? + read_f32(self.0 + at.shift_z)?];
        let mut size = scale * read_f32(self.0 + at.extent)?;
        let mut node = read_u64(self.0 + at.root).filter(|&n| n != 0)?;
        let half = size * 0.5;
        if !(center[0] - half <= x && x < center[0] + half && center[1] - half <= z && z < center[1] + half) {
            return None;
        }
        // Down, to the deepest node holding the point.
        while let Some(child) = read_u64(node + at.node_children + u64::from(quadrant(center, x, z)) * 8).filter(|&c| c != 0) {
            let q = quadrant(center, x, z);
            size *= 0.5;
            let d = dir(q)?;
            center = [center[0] + size * d[0], center[1] + size * d[1]];
            node = child;
        }
        // The quarter of that node the point is in, which has no node of its own.
        let q = quadrant(center, x, z);
        let from = |k: usize, high: bool| if high { center[k] } else { center[k] - size * 0.5 };
        let (x0, z0) = (from(0, q & 1 != 0), from(1, q & 2 != 0));
        let cell = [x0, z0, x0 + size * 0.5, z0 + size * 0.5];
        // Up, to the first node with a loaded tile.
        loop {
            if let Some((entry, resource)) = self.loaded_tile(node, slot) {
                let level = u32::from(read_u8(node + at.node_level)? & at.node_level_mask);
                return Some((Tile { resource, entry, node, level, index: read_u32(node + at.node_path)?, center, size }, cell));
            }
            let parent = read_u64(node + at.node_parent).filter(|&p| p != 0)?;
            let q = u32::from(read_u8(node)? >> 4 & 7);
            let d = dir(q)?;
            center = [center[0] - size * d[0], center[1] - size * d[1]];
            size *= 2.0;
            node = parent;
        }
    }

    /// The tiles above `tile` (those of the larger cells that hold it, which cover the same ground coarser), nearest first.
    pub fn tiles_above(&self, tile: &Tile) -> Vec<Tile> {
        let (Some(at), Some((slot, _))) = (AT.get(), self.height_type()) else { return Vec::new() };
        let dirs = read_u64(in_main(at.child_offsets as usize));
        let mut above = Vec::new();
        let (mut node, mut center, mut size) = (tile.node, tile.center, tile.size);
        while let Some(parent) = read_u64(node + at.node_parent).filter(|&p| p != 0) {
            let Some(q) = read_u8(node).map(|b| u64::from(b >> 4 & 7)) else { break };
            let Some(d) = dirs.and_then(|d| Some([read_f32(d + q * 8)?, read_f32(d + q * 8 + 4)?])) else { break };
            center = [center[0] - size * d[0], center[1] - size * d[1]];
            size *= 2.0;
            node = parent;
            if let Some((entry, resource)) = self.loaded_tile(node, slot) {
                let level = u32::from(read_u8(node + at.node_level).unwrap_or(0) & at.node_level_mask);
                above.push(Tile { resource, entry, node, level, index: read_u32(node + at.node_path).unwrap_or(0), center, size });
            }
        }
        above
    }

    /// Marks the tile's memory as changed by the CPU, which the game's own code takes up before it next reads the heights.
    pub fn mark_changed(&self, tile: &Tile) -> Option<()> {
        self.mark_entry_changed(tile.entry)
    }

    /// The same for a tile record of any resource type.
    pub fn mark_entry_changed(&self, entry: u64) -> Option<()> {
        let at = AT.get()?;
        let state = read_u8(entry + at.entry_state + at.entry_changed_byte)?;
        crate::guest::memory::write_u8(entry + at.entry_state + at.entry_changed_byte, state | at.entry_changed).then_some(())
    }

    /// `tile`'s node as a tile of the resource type in `slot`, where the node has that resource loaded.
    pub fn of_type(&self, tile: &Tile, slot: u32) -> Option<Tile> {
        let (entry, resource) = self.loaded_tile(tile.node, slot)?;
        Some(Tile { entry, resource, ..*tile })
    }

    /// The object of the height map resource type, which the tree's list of types holds.
    pub fn height_map_resource(&self) -> Option<HeightMapResource> {
        let at = AT.get()?;
        let (_, node) = self.height_type()?;
        read_u64(node + at.type_object).filter(|&o| o != 0).map(HeightMapResource)
    }

    /// The slot the height tiles have in a node, and the type's record: the game keeps the resource types in a list, and
    /// the node's mask has a bit for each.
    fn height_type(&self) -> Option<(u32, u64)> {
        let at = AT.get()?;
        let count = read_u32(self.0 + at.types_count)? as u64;
        let types = read_u64(self.0 + at.types)?;
        (0..count).find_map(|i| {
            let t = read_u64(types + i * 8)?;
            (read_u8(t)? == 0).then(|| read_u8(t + 1).map(|slot| (u32::from(slot), t)))?
        })
    }

    /// The loaded height tile of `node`, if it has one.
    fn loaded_tile(&self, node: u64, slot: u32) -> Option<(u64, ImageResource)> {
        let at = AT.get()?;
        let mask = read_u32(node + at.node_mask)?;
        (mask >> slot & 1 != 0).then_some(())?;
        let index = (mask & !(u32::MAX << slot)).count_ones();
        let entry = read_u64(read_u64(node + at.node_entries)? + u64::from(index) * 8).filter(|&e| e != 0)?;
        let state = u16::from_le_bytes([read_u8(entry + at.entry_state)?, read_u8(entry + at.entry_state + 1)?]);
        (state & at.entry_ready == at.entry_ready).then_some(())?;
        read_u64(entry + at.entry_resource).filter(|&r| r != 0).map(|r| (entry, ImageResource(r)))
    }
}

/// Which quarter of the cell with `center` the point is in: bit 0 the side of larger x, bit 1 of larger z.
fn quadrant(center: [f32; 2], x: f32, z: f32) -> u32 {
    u32::from(center[0] <= x) | u32::from(center[1] <= z) << 1
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The global that holds the object that owns the tree (a pointer to it), where the owner keeps the tree and whether
    /// terrain is loaded (a byte).
    pub owner: u64,
    pub tree: u64,
    pub active: u64,
    /// The pointer to the table of a child cell's offset from its parent's centre, in units of its side (x, z for each
    /// quarter).
    pub child_offsets: u64,
    /// The tree's members: its root node, the root cell's origin, extent, scale and shift (x and z), the height range, and
    /// the list of resource types (count, array).
    pub root: u64,
    pub origin_x: u64,
    pub origin_z: u64,
    pub extent: u64,
    pub scale: u64,
    pub shift_x: u64,
    pub shift_z: u64,
    pub low: u64,
    pub high: u64,
    pub types_count: u64,
    pub types: u64,
    /// A node's members: its parent, its four children, the mask of the types it has a resource of and the resources (one
    /// for each bit, in the order of the bits).
    pub node_parent: u64,
    pub node_children: u64,
    pub node_mask: u64,
    pub node_entries: u64,
    /// A node's depth (the low bits of its first byte, with this mask) and its place among the cells of that depth.
    pub node_level: u64,
    pub node_level_mask: u8,
    pub node_path: u64,
    /// A resource type's record in the list: where its object is.
    pub type_object: u64,
    /// A resource entry's members: its resource, its state (u16) and the bits of it that say the resource is loaded.
    pub entry_resource: u64,
    pub entry_state: u64,
    pub entry_ready: u16,
    /// The bit of the state (in which byte of it) the game sets when the tile's memory was written by the CPU.
    pub entry_changed_byte: u64,
    pub entry_changed: u8,
    /// The tree's pointer to the holder of the materials' table (the holder's first word points to the table's owner), and in
    /// that owner: the count of the table's entries and the table, an entry for each terrain material index of two words: the
    /// physics material, then another.
    pub materials: u64,
    pub materials_count: u64,
    pub materials_table: u64,
}

pub static AT: Given<At> = Given::new();
