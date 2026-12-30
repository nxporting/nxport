// The physics material of ground a material map paints: each triangle of a section's ground has a tag that names an entry of
// the shape file's materials (a material, a submaterial and a mask). The game takes the physics material of a terrain material
// index from its own table, which this follows: ground whose painted material has another physics material than the one that
// was there gets the entry the game itself uses for that material; ground that has the same one as before, or none painted, has
// the tag the game shipped it with.

use crate::profile::engines::modulesystem::ares::zs_dic::ZsDic;
use crate::profile::engines::modulesystem::terrain::mesh_refine::Triangles;
pub use crate::profile::libs::hknp::mesh_shape_file::Entry;
use crate::profile::libs::hknp::mesh_shape::HknpMeshShape;
use crate::profile::libs::hknp::mesh_shape_file::materials;
use crate::profile::engines::modulesystem::scene::static_compound_body_mgr::section_files;
use crate::profile::libs::phive::static_compound_file::ground_mesh;
use crate::profile::libs::phive::static_compound_file::Bphsc;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The physics material an entry has.
pub fn material_of(entry: &Entry) -> u32 {
    u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]])
}

/// How many triangles use each entry, by what it holds.
pub fn usage(entries: &[Entry], triangles: &[([u32; 3], u32)]) -> HashMap<Entry, usize> {
    let mut usage: HashMap<Entry, usize> = HashMap::new();
    for (_, tag) in triangles {
        if let Some(e) = entries.get(*tag as usize) {
            *usage.entry(*e).or_default() += 1;
        }
    }
    usage
}

/// The ground of a section as the game ships it: its entries, how many triangles use each, and where its triangles are.
pub struct Shipped {
    pub entries: Vec<Entry>,
    /// How many triangles use an entry, by what it holds.
    pub usage: HashMap<Entry, usize>,
    vertices: Vec<[f32; 3]>,
    triangles: Vec<([u32; 3], u32)>,
    /// The triangles by the cells of a square grid over the ground (x, z from the section's corner).
    cells: Vec<Vec<u32>>,
    origin: [f32; 2],
    cell: f32,
    across: usize,
}

impl Shipped {
    /// The ground of a static compound file. None where it has none.
    pub fn read(file: &[u8]) -> Result<Option<Shipped>, String> {
        let Some((at, ..)) = ground_mesh(file) else { return Ok(None) };
        let bphsc = Bphsc::parse(file)?;
        let entries = materials(bphsc.ground().ok_or("a static compound file has no ground")?)?;
        let (vertices, triangles) = HknpMeshShape::new(file, at).triangles()?;
        Ok(Some(Self::of(entries, vertices, triangles)))
    }

    fn of(entries: Vec<Entry>, vertices: Vec<[f32; 3]>, triangles: Vec<([u32; 3], u32)>) -> Self {
        let usage = usage(&entries, &triangles);
        let low: [f32; 2] = std::array::from_fn(|k| vertices.iter().map(|v| v[2 * k]).fold(f32::MAX, f32::min));
        let high: [f32; 2] = std::array::from_fn(|k| vertices.iter().map(|v| v[2 * k]).fold(f32::MIN, f32::max));
        // A few triangles for each cell of the grid.
        let across = ((triangles.len() / 4) as f32).sqrt().ceil().max(1.0) as usize;
        let side = (high[0] - low[0]).max(high[1] - low[1]).max(f32::MIN_POSITIVE);
        let cell = side / across as f32;
        let mut cells = vec![Vec::new(); across * across];
        let at = |p: f32, from: f32| (((p - from) / cell) as usize).min(across - 1);
        for (i, (t, _)) in triangles.iter().enumerate() {
            let c = t.map(|v| vertices[v as usize]);
            let (a, b): ([f32; 2], [f32; 2]) = (
                std::array::from_fn(|k| c.iter().map(|v| v[2 * k]).fold(f32::MAX, f32::min)),
                std::array::from_fn(|k| c.iter().map(|v| v[2 * k]).fold(f32::MIN, f32::max)),
            );
            for z in at(a[1], low[1])..=at(b[1], low[1]) {
                for x in at(a[0], low[0])..=at(b[0], low[0]) {
                    cells[z * across + x].push(i as u32);
                }
            }
        }
        Shipped { entries, usage, vertices, triangles, cells, origin: low, cell, across }
    }

    /// The entry of the triangle over the point (x, z) (from the section's corner).
    pub fn entry_at(&self, x: f32, z: f32) -> Option<Entry> {
        let at = |p: f32, from: f32| (((p - from) / self.cell).max(0.0) as usize).min(self.across - 1);
        let cell = &self.cells[at(z, self.origin[1]) * self.across + at(x, self.origin[0])];
        cell.iter().find_map(|&i| {
            let (t, tag) = &self.triangles[i as usize];
            let [a, b, c] = t.map(|v| self.vertices[v as usize]);
            let side = |p: [f32; 3], q: [f32; 3]| (q[0] - p[0]) * (z - p[2]) - (q[2] - p[2]) * (x - p[0]);
            let s = [side(a, b), side(b, c), side(c, a)];
            (s.iter().all(|&v| v <= 0.0) || s.iter().all(|&v| v >= 0.0)).then(|| self.entries.get(*tag as usize).copied())?
        })
    }
}

/// The entries a file of ground has, with the tags they get: the game's own, and those that were added for materials it lacked.
pub struct Palette<'a> {
    pub entries: Vec<Entry>,
    /// How many triangles use an entry (see `Shipped`).
    usage: &'a HashMap<Entry, usize>,
    /// The entry the game uses for a physics material elsewhere, where entries can be added.
    others: Option<&'a mut dyn FnMut(u32) -> Option<Entry>>,
    /// The physics materials that no entry was found for.
    pub missing: Vec<u32>,
}

impl<'a> Palette<'a> {
    /// `entries` as a file has them; `others` gives the entry to add for a material the file has none of, where entries can
    /// be added to it.
    pub fn new(entries: Vec<Entry>, usage: &'a HashMap<Entry, usize>, others: Option<&'a mut dyn FnMut(u32) -> Option<Entry>>) -> Self {
        Palette { entries, usage, others, missing: Vec::new() }
    }

    /// The tag of the entry the file uses most for `material`, else one made from what other ground uses, else none.
    pub fn tag_for(&mut self, material: u32) -> Option<u32> {
        let best = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| material_of(e) == material)
            .max_by(|a, b| self.usage.get(a.1).unwrap_or(&0).cmp(self.usage.get(b.1).unwrap_or(&0)).then(b.0.cmp(&a.0)));
        if let Some((i, _)) = best {
            return Some(i as u32);
        }
        if self.missing.contains(&material) {
            return None;
        }
        let Some(entry) = self.others.as_mut().and_then(|others| others(material)) else {
            self.missing.push(material);
            return None;
        };
        self.entries.push(entry);
        Some(self.entries.len() as u32 - 1)
    }

    /// The tag of the first entry that holds `entry`.
    pub fn tag_of(&self, entry: &Entry) -> Option<u32> {
        self.entries.iter().position(|e| e == entry).map(|i| i as u32)
    }
}

/// The entry other ground of the game's has for a physics material: that of the nearest sections that have the material, the
/// one the most of their triangles use.
#[derive(Default)]
pub struct Elsewhere {
    /// How many triangles use each entry, by file; none where a file has no ground.
    used: HashMap<String, HashMap<Entry, usize>>,
}

impl Elsewhere {
    /// The entry for `material` in the ground of `field` nearest to the section with this corner and size.
    pub fn nearest(&mut self, field: &str, corner: [f32; 2], size: [f32; 2], material: u32) -> Result<Option<Entry>, String> {
        nearest(
            |ring| {
                let (x, z) = (corner[0] + size[0] * 0.5, corner[1] + size[1] * 0.5);
                let (dx, dz) = (size[0] * ring as f32, size[1] * ring as f32);
                section_files(field, [x - dx, z - dz, x + dx, z + dz])
            },
            |path| {
                if !self.used.contains_key(path) {
                    let used = match ZsDic::instance()?.shipped(path)? {
                        Some(file) => used_in(&file)?,
                        None => HashMap::new(),
                    };
                    self.used.insert(path.to_string(), used);
                }
                Ok(self.used[path].iter().filter(|(e, _)| material_of(e) == material).map(|(e, n)| (*e, *n)).collect())
            },
        )
    }
}

fn used_in(file: &[u8]) -> Result<HashMap<Entry, usize>, String> {
    let Some((at, ..)) = ground_mesh(file) else { return Ok(HashMap::new()) };
    let entries = materials(Bphsc::parse(file)?.ground().ok_or("a static compound file has no ground")?)?;
    Ok(usage(&entries, &HknpMeshShape::new(file, at).triangles()?.1))
}

/// The entry used most in the first ring of files that has any. `files` gives those up to a ring, `entries` a file's.
fn nearest(files: impl Fn(u32) -> Vec<String>, mut entries: impl FnMut(&str) -> Result<Vec<(Entry, usize)>, String>) -> Result<Option<Entry>, String> {
    let mut seen = HashSet::new();
    for ring in 0.. {
        let new: Vec<String> = files(ring).into_iter().filter(|f| !seen.contains(f)).collect();
        // Every ring has some until they are all there.
        if new.is_empty() {
            break;
        }
        let mut found: BTreeMap<Entry, usize> = BTreeMap::new();
        for file in new {
            for (entry, count) in entries(&file)? {
                *found.entry(entry).or_default() += count;
            }
            seen.insert(file);
        }
        if let Some((entry, _)) = found.into_iter().max_by_key(|&(_, count)| count) {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

/// What a point of ground has painted on it: none where no painted tile holds it, else the physics material it has now where
/// that is not the one it was shipped with.
pub type Target<'a> = &'a dyn Fn(f32, f32) -> Option<Option<u32>>;

/// Gives the triangles under paint the tag of what is painted, and those where the paint has not changed the physics material the
/// tag they were shipped with. `place` takes a vertex to the world.
pub fn retag(ground: &mut Triangles, place: impl Fn([f32; 3]) -> [f32; 2], target: Target<'_>, shipped: &Shipped, palette: &mut Palette) {
    for (t, tag) in &mut ground.triangles {
        let c = t.map(|v| ground.vertices[v as usize]);
        let (x, z) = ((c[0][0] + c[1][0] + c[2][0]) / 3.0, (c[0][2] + c[1][2] + c[2][2]) / 3.0);
        let [wx, wz] = place([x, 0.0, z]);
        let Some(painted) = target(wx, wz) else { continue };
        let now = match painted {
            Some(material) => palette.tag_for(material),
            None => shipped.entry_at(x, z).and_then(|e| if palette.entries.get(*tag as usize) == Some(&e) { Some(*tag) } else { palette.tag_of(&e) }),
        };
        if let Some(now) = now {
            *tag = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(material: u32, sub: u32, mask: u8) -> Entry {
        let mut e = [0u8; 16];
        e[0..4].copy_from_slice(&material.to_le_bytes());
        e[4..8].copy_from_slice(&sub.to_le_bytes());
        e[8] = mask;
        e
    }

    /// Two squares of 10 m side by side, a triangle pair each, with tags 1 and 2.
    fn ground() -> (Triangles, Shipped) {
        let vertices = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 10.0], [20.0, 0.0, 10.0]];
        let triangles = vec![([0, 3, 1], 1), ([1, 3, 4], 1), ([1, 4, 2], 2), ([2, 4, 5], 2)];
        let entries = vec![entry(0, 0, 0), entry(7, 1, 1), entry(2, 5, 2)];
        (Triangles { vertices: vertices.clone(), triangles: triangles.clone() }, Shipped::of(entries, vertices, triangles))
    }

    fn world(v: [f32; 3]) -> [f32; 2] {
        [v[0], v[2]]
    }

    #[test]
    fn paint_with_another_material_takes_the_files_most_used_entry() {
        let (mut g, shipped) = ground();
        let usage = shipped.usage.clone();
        let mut p = Palette::new(shipped.entries.clone(), &usage, None);
        // The right square has material 7 painted on it, the left is not painted.
        let target = |x: f32, _| (x > 10.0).then_some(Some(7));
        retag(&mut g, world, &target, &shipped, &mut p);
        assert_eq!(g.triangles.iter().map(|t| t.1).collect::<Vec<_>>(), [1, 1, 1, 1]);
        assert_eq!(p.entries.len(), 3);
    }

    #[test]
    fn paint_with_the_same_physics_material_keeps_the_shipped_tag() {
        let (mut g, shipped) = ground();
        // A tag a mod had given, which painting over again with the same material takes back to the shipped one.
        g.triangles[2].1 = 1;
        let usage = shipped.usage.clone();
        let mut p = Palette::new(shipped.entries.clone(), &usage, None);
        retag(&mut g, world, &|_, _| Some(None), &shipped, &mut p);
        assert_eq!(g.triangles.iter().map(|t| t.1).collect::<Vec<_>>(), [1, 1, 2, 2]);
    }

    #[test]
    fn a_material_the_file_lacks_is_added_from_elsewhere_else_the_tag_stays() {
        let (mut g, shipped) = ground();
        let usage = shipped.usage.clone();
        let donor = entry(3, 44, 9);
        let mut others = |m: u32| (m == 3).then_some(donor);
        let mut p = Palette::new(shipped.entries.clone(), &usage, Some(&mut others));
        retag(&mut g, world, &|x, _| (x < 10.0).then_some(Some(3)), &shipped, &mut p);
        assert_eq!(g.triangles.iter().map(|t| t.1).collect::<Vec<_>>(), [3, 3, 2, 2]);
        assert_eq!(p.entries[3], donor);
        // Nowhere else uses material 4: the tag stays.
        let (mut g, _) = ground();
        let mut p = Palette::new(shipped.entries.clone(), &usage, Some(&mut others));
        retag(&mut g, world, &|_, _| Some(Some(4)), &shipped, &mut p);
        assert_eq!(g.triangles.iter().map(|t| t.1).collect::<Vec<_>>(), [1, 1, 2, 2]);
        assert_eq!(p.entries.len(), 3);
    }

    #[test]
    fn painting_back_gives_the_shipped_tags() {
        let (mut g, shipped) = ground();
        let usage = shipped.usage.clone();
        let mut p = Palette::new(shipped.entries.clone(), &usage, None);
        retag(&mut g, world, &|_, _| Some(Some(2)), &shipped, &mut p);
        assert_eq!(g.triangles.iter().map(|t| t.1).collect::<Vec<_>>(), [2, 2, 2, 2]);
        retag(&mut g, world, &|_, _| Some(None), &shipped, &mut p);
        assert_eq!(g.triangles, ground().0.triangles);
    }

    #[test]
    fn the_entry_under_a_point() {
        let (_, shipped) = ground();
        assert_eq!(shipped.entry_at(2.0, 3.0), Some(entry(7, 1, 1)));
        assert_eq!(shipped.entry_at(17.0, 4.0), Some(entry(2, 5, 2)));
        assert_eq!(shipped.entry_at(-5.0, 4.0), None);
    }

    #[test]
    fn a_missing_material_comes_from_the_nearest_ring_that_has_it() {
        let files = |ring: u32| (0..=ring.min(2)).flat_map(|r| [format!("a{r}"), format!("b{r}")]).collect::<Vec<_>>();
        let find = |at: &'static [(&'static str, u32, usize)]| {
            nearest(files, |f| Ok(at.iter().filter(|e| e.0 == f).map(|e| (entry(2, e.1, 0), e.2)).collect())).unwrap()
        };
        // Farther ground has more of another; in the ring, the triangles of its files count together.
        assert_eq!(find(&[("a1", 10, 3), ("b1", 10, 3), ("b1", 12, 5), ("a2", 13, 90)]), Some(entry(2, 10, 0)));
        assert_eq!(find(&[]), None);
    }
}
