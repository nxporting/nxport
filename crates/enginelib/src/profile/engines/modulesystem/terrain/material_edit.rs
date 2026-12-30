// Painting the terrain's materials live: a material map tile holds, for each texel, two material indices and the weight of
// the second (0 = all the first, 255 = all the second), which the terrain is drawn from. The tiles are edited as the heights
// are (height_edit): written into the loaded tiles' memory, with their borders, the finer tiles that are not loaded and the
// levels above, kept when the game loads a tile again, undone from what a stroke overwrote. On the game's main thread,
// between frames.

use crate::profile::engines::modulesystem::terrain::height_edit::{Edited, Grid, Kind, Place, TileEdit, TileUndo};
use std::collections::{BTreeSet, HashMap};
use crate::profile::engines::modulesystem::terrain::material_map_resource::{MaterialMapResource, Texel};
use crate::profile::engines::modulesystem::terrain::material_table::MaterialTable;
use crate::profile::engines::modulesystem::terrain::tile_tree::{Tile, TileTree};

/// The material maps.
pub struct MaterialKind;

impl Kind for MaterialKind {
    type Texel = Texel;

    fn of(tree: &TileTree, height: &Tile) -> Option<Tile> {
        let at = crate::profile::engines::modulesystem::terrain::material_map_resource::AT.get()?;
        let (_, slot) = tree.resource_type(at.vtable)?;
        tree.of_type(height, slot)
    }

    fn decode(tree: &TileTree, file: &[u8], grid: &Grid) -> Result<Vec<Texel>, String> {
        codec(tree)?.decode(file, grid.inner, grid.border)
    }

    fn file_of(place: &Place) -> Option<Vec<u8>> {
        crate::profile::engines::modulesystem::terrain::height_save::loaded_file("mate", place)
    }

    // A material map has no pyramid or range to make again.
    fn refresh(_: &TileTree, _: &[Tile]) -> Result<Vec<Tile>, String> {
        Ok(Vec::new())
    }

    fn retry(_: &TileTree, _: &Tile) -> Result<bool, String> {
        Ok(false)
    }
}

/// The object of the material map resource type.
fn codec(tree: &TileTree) -> Result<MaterialMapResource, String> {
    let at = crate::profile::engines::modulesystem::terrain::material_map_resource::AT.get().ok_or("material maps: no addresses")?;
    tree.type_object(at.vtable).map(MaterialMapResource).ok_or_else(|| "the material map resource type was not found".into())
}

pub type MaterialEdit = TileEdit<MaterialKind>;
pub type MaterialUndo = TileUndo<Texel>;

impl crate::profile::engines::modulesystem::terrain::height_edit::Edited<Texel> {
    /// The file the game's tool would write for the tile.
    pub fn file(&self) -> Result<Vec<u8>, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        codec(&tree)?.encode(&self.texels, self.grid.inner, self.grid.border)
    }
}

/// The texel after a dab of material `id` of weight `t` (0 to 1) on it: the weight of `id` rises towards all of it by `t` of
/// the way. If the texel has `id` as one of its two materials, that one's weight is moved; else the material of the lesser
/// weight is replaced by `id`, which starts at weight 0. Nothing changes where the weight would not rise by a whole step.
pub fn painted(texel: Texel, id: u8, t: f32) -> Texel {
    let [first, second, blend, rest] = texel;
    // The weight the dab's material has now, the texel's materials and weight of the second after replacing, and the weight
    // of the second the dab takes it towards.
    let (had, first, second, now, goal) = if first == id {
        (255 - blend, first, second, blend, 0.0)
    } else if second == id {
        (blend, first, second, blend, 255.0)
    } else if blend <= 255 - blend {
        // The second is the lesser: replaced, at weight 0.
        (0, first, id, 0, 255.0)
    } else {
        // The first is the lesser: replaced, at weight 0, so the second has all.
        (0, id, second, 255, 0.0)
    };
    let to = (f32::from(now) + (goal - f32::from(now)) * t.clamp(0.0, 1.0)).round() as u8;
    let has = if goal == 0.0 { 255 - to } else { to };
    if has <= had { texel } else { [first, second, to, rest] }
}

/// Whether `id` is a material of `table`, else the error to give.
fn known(table: &MaterialTable, id: u8) -> Result<(), String> {
    if usize::from(id) < table.materials.len() {
        Ok(())
    } else {
        Err(format!("material {id} is not in the field's table of {}", table.materials.len()))
    }
}

impl MaterialEdit {
    /// Paints material `id` into the rectangle [x0, z0, x1, z1] (world units): at each sample the dab has the weight
    /// `weight(x, z)` (0 to 1). See `set_with` for which samples. Returns how many texels were written. An error where the
    /// field's table has no such material.
    pub fn paint(&mut self, area: [f32; 4], id: u8, weight: impl Fn(f32, f32) -> f32, undo: &mut MaterialUndo) -> Result<usize, String> {
        let field = crate::profile::libs::phive::static_compound::field().ok_or("the game's current field is not known")?;
        let table = MaterialTable::of_field(&field)?;
        known(&table, id)?;
        self.set_with(area, |grid, texel| grid.changes_with(area, texel, |x, z, was| Ok(painted(was, id, weight(x, z)))), undo)
    }
}

/// The materials that show somewhere in `texels`.
pub fn used(texels: &[Texel]) -> BTreeSet<u8> {
    texels.iter().flat_map(|&[first, second, blend, _]| [(blend < 255).then_some(first), (blend > 0).then_some(second)]).flatten().collect()
}

/// A painted tile: its texels now and as the game ships them.
struct PaintedTile {
    grid: Grid,
    now: Vec<Texel>,
    shipped: Vec<Texel>,
}

/// The tiles painted in a rectangle, and what physics material each terrain material index has.
pub struct Painted {
    /// The finest first.
    tiles: Vec<PaintedTile>,
    classes: Vec<u32>,
}

/// The material that has more of a texel: the blend's second plane from 128 (a negative signed byte), as the game's readers take it
/// (TotK 1.1.2 main+0x80a4cc, 0xb107d0, 0xb75434, 0x133a7f4, 0x166e6f8).
pub fn dominant(texel: Texel) -> u8 {
    if texel[2] >= 128 { texel[1] } else { texel[0] }
}

impl Painted {
    /// The finest tile that holds the point, and the texel nearest to it.
    fn at(&self, x: f32, z: f32) -> Option<(&PaintedTile, usize)> {
        let tile = self.tiles.iter().find(|t| {
            let g = &t.grid;
            (x - g.center[0]).abs() <= g.size * 0.5 && (z - g.center[1]).abs() <= g.size * 0.5
        })?;
        let g = &tile.grid;
        let (col, row) = g.nearest(x, z);
        Some((tile, (row * g.side() + col) as usize))
    }

    /// The physics material at the point, where it is not the one the ground was shipped with; None where no painted tile has
    /// the point.
    pub fn target(&self, x: f32, z: f32) -> Option<Option<u32>> {
        let (tile, i) = self.at(x, z)?;
        let class = |t: Texel| self.classes.get(usize::from(dominant(t))).copied();
        let (now, was) = (class(tile.now[i])?, class(tile.shipped[i])?);
        Some((now != was).then_some(now))
    }

    /// The spacing of the finest tile's texels.
    pub fn spacing(&self) -> f32 {
        self.tiles.first().map_or(f32::MAX, |t| t.grid.spacing())
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Whether the physics material the paint gives is not the same all over the triangle (x, z of its corners): its border is
    /// where the paint's is.
    pub fn mixed(&self, corners: [[f32; 2]; 3]) -> bool {
        let [a, b, c] = corners;
        let twice = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if twice == 0.0 {
            return false;
        }
        let low: [f32; 2] = std::array::from_fn(|k| a[k].min(b[k]).min(c[k]));
        let high: [f32; 2] = std::array::from_fn(|k| a[k].max(b[k]).max(c[k]));
        let area = [low[0], low[1], high[0], high[1]];
        let mut first: Option<Option<u32>> = None;
        self.tiles.iter().filter(|t| t.grid.meets(area)).any(|t| {
            let g = &t.grid;
            let [from, end] = g.texels_in(area);
            (from[1]..end[1]).any(|row| {
                (from[0]..end[0]).any(|col| {
                    let p = g.position(col, row);
                    let v = ((p[0] - a[0]) * (c[1] - a[1]) - (p[1] - a[1]) * (c[0] - a[0])) / twice;
                    let w = ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / twice;
                    if !(v >= 0.0 && w >= 0.0 && v + w <= 1.0) {
                        return false;
                    }
                    let here = self.target(p[0], p[1]).flatten();
                    *first.get_or_insert(here) != here
                })
            })
        })
    }
}

impl MaterialEdit {
    /// The tiles of `field` painted that have texels in the rectangle, with the texels as the game ships them (read through
    /// `shipped`, which keeps them) and the physics material the game gives each terrain material index.
    pub fn painted_in(&self, field: &str, area: [f32; 4], shipped: &mut HashMap<Place, Vec<Texel>>) -> Result<Painted, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let mut tiles: Vec<(&Place, &Edited<Texel>)> = self.tiles().filter(|(p, e)| p.0 == field && e.grid.meets(area)).collect();
        tiles.sort_by(|a, b| a.1.grid.size.total_cmp(&b.1.grid.size));
        let mut out = Vec::new();
        for (place, edited) in tiles {
            if !shipped.contains_key(place) {
                let file = crate::profile::engines::modulesystem::terrain::height_save::game_file(crate::game::romfs(), "mate", place).ok_or("a material tile of the game's was not found")?;
                shipped.insert(place.clone(), MaterialKind::decode(&tree, &file, &edited.grid)?);
            }
            out.push(PaintedTile { grid: edited.grid, now: edited.texels.clone(), shipped: shipped[place].clone() });
        }
        let classes = if out.is_empty() { Vec::new() } else { tree.physics_materials().ok_or("the game's physics materials were not found")? };
        Ok(Painted { tiles: out, classes })
    }
}

#[cfg(test)]
mod tests {
    use super::{dominant, known, painted, MaterialTable, Painted, PaintedTile};
    use crate::profile::engines::modulesystem::terrain::material_table::Material;
    use crate::profile::engines::modulesystem::terrain::height_edit::Grid;

    /// A tile of 8 m, a texel each 0.5 m, with material 5 (class 2) everywhere shipped and the left half painted 9 (class 3).
    fn tile() -> Painted {
        let grid = Grid { center: [4.0, 4.0], size: 8.0, inner: 16, border: 2 };
        let shipped = vec![[5, 5, 0, 0]; 400];
        let mut now = shipped.clone();
        for row in 0..20 {
            for col in 0..10 {
                now[row * 20 + col] = [9, 5, 0, 0];
            }
        }
        let mut classes = vec![0; 10];
        classes[5] = 2;
        classes[9] = 3;
        Painted { tiles: vec![PaintedTile { grid, now, shipped }], classes }
    }

    #[test]
    fn the_dominant_material_follows_the_blend() {
        assert_eq!((dominant([5, 9, 127, 0]), dominant([5, 9, 128, 0])), (5, 9));
    }

    #[test]
    fn the_target_is_where_the_physics_material_changed() {
        let p = tile();
        assert_eq!(p.target(0.5, 4.0), Some(Some(3)));
        assert_eq!(p.target(7.0, 4.0), Some(None));
        assert_eq!(p.target(30.0, 4.0), None);
    }

    #[test]
    fn ground_is_split_along_the_paint_border_and_keeps_its_tags() {
        use crate::profile::engines::modulesystem::terrain::mesh_refine::Triangles;
        let p = tile();
        let mut ground = Triangles { vertices: vec![[0.0, 0.0, 0.0], [8.0, 0.0, 0.0], [8.0, 0.0, 8.0], [0.0, 0.0, 8.0]], triangles: vec![([0, 1, 2], 3), ([0, 2, 3], 3)] };
        ground.refine(|t| Triangles::longest_side(t) > p.spacing() && p.mixed(t.map(|v| [v[0], v[2]])));
        assert!(ground.triangles.len() > 2);
        assert!(ground.triangles.iter().all(|t| t.1 == 3));
        // None longer than a texel is left across the border; the split ones cover the square as before.
        let area: f32 = ground.triangles.iter().map(|(t, _)| {
            let [a, b, c] = t.map(|v| ground.vertices[v as usize]);
            ((b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0])).abs() / 2.0
        }).sum();
        assert!((area - 64.0).abs() < 1e-3);
        for (t, _) in &ground.triangles {
            let c = t.map(|v| ground.vertices[v as usize]);
            assert!(!p.mixed(c.map(|v| [v[0], v[2]])) || Triangles::longest_side(c) <= p.spacing());
        }
    }

    #[test]
    fn a_triangle_across_the_edge_of_a_tile_with_no_change_there_is_not_mixed() {
        let p = tile();
        // Across the tile's right edge (x = 8 plus its border), where the paint is far away.
        assert!(!p.mixed([[6.0, 2.0], [12.0, 2.0], [6.0, 6.0]]));
        // Across the paint border it still is.
        assert!(p.mixed([[2.0, 2.0], [12.0, 2.0], [2.0, 6.0]]));
    }

    #[test]
    fn a_triangle_across_the_paint_border_is_mixed() {
        let p = tile();
        assert!(p.mixed([[0.0, 0.0], [8.0, 0.0], [0.0, 8.0]]));
        assert!(!p.mixed([[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]]));
        assert!(!p.mixed([[6.0, 6.0], [7.0, 6.0], [6.0, 7.0]]));
    }

    #[test]
    fn a_dab_of_the_first_material_lowers_the_blend() {
        assert_eq!(painted([5, 9, 200, 7], 5, 0.5), [5, 9, 100, 7]);
        assert_eq!(painted([5, 9, 0, 7], 5, 1.0), [5, 9, 0, 7]);
    }

    #[test]
    fn a_dab_of_the_second_material_raises_the_blend() {
        assert_eq!(painted([5, 9, 100, 0], 9, 0.5), [5, 9, 178, 0]);
        assert_eq!(painted([5, 9, 255, 0], 9, 1.0), [5, 9, 255, 0]);
    }

    #[test]
    fn another_material_replaces_the_lesser_one() {
        // The second has the lesser weight: replaced, then brought up.
        assert_eq!(painted([5, 9, 60, 0], 3, 0.5), [5, 3, 128, 0]);
        // The first has the lesser weight: replaced, then brought up (the blend goes down).
        assert_eq!(painted([5, 9, 200, 0], 3, 0.5), [3, 9, 128, 0]);
        // An even blend replaces the second.
        assert_eq!(painted([5, 9, 127, 0], 3, 1.0), [5, 3, 255, 0]);
    }

    #[test]
    fn a_dab_too_light_to_move_a_step_leaves_the_texel() {
        assert_eq!(painted([5, 9, 60, 0], 3, 0.001), [5, 9, 60, 0]);
        assert_eq!(painted([5, 9, 100, 0], 9, 0.001), [5, 9, 100, 0]);
    }

    #[test]
    fn a_material_of_no_weight_is_not_used() {
        assert_eq!(super::used(&[[5, 9, 0, 0], [7, 3, 255, 0], [1, 2, 9, 0]]).into_iter().collect::<Vec<_>>(), [1, 2, 3, 5]);
    }

    #[test]
    fn ids_outside_the_table_are_refused() {
        let table = MaterialTable { materials: vec![Material { layer: 0, scale: [0.0; 2], color: [0.0; 3] }; 3] };
        assert!(known(&table, 2).is_ok());
        assert!(known(&table, 3).unwrap_err().contains("not in"));
    }
}
