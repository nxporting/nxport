// Painting the terrain's materials live: a material map tile holds, for each texel, two material indices and the weight of
// the second (0 = all the first, 255 = all the second), which the terrain is drawn from. The tiles are edited as the heights
// are (height_edit): written into the loaded tiles' memory, with their borders, the finer tiles that are not loaded and the
// levels above, kept when the game loads a tile again, undone from what a stroke overwrote. On the game's main thread,
// between frames.

use super::height_edit::{Grid, Kind, Place, TileEdit, TileUndo};
use crate::profile::engines::modulesystem::terrain::material_map_resource::{MaterialMapResource, Texel};
use crate::profile::engines::modulesystem::terrain::material_table::{Material, MaterialTable};
use crate::profile::engines::modulesystem::terrain::tile_tree::{Tile, TileTree};

/// The material maps.
pub struct MaterialKind;

impl Kind for MaterialKind {
    type Texel = Texel;

    fn of(tree: &TileTree, height: &Tile) -> Option<Tile> {
        let at = super::super::terrain::material_map_resource::AT.get()?;
        let (_, slot) = tree.resource_type(at.vtable)?;
        tree.of_type(height, slot)
    }

    fn decode(tree: &TileTree, file: &[u8], grid: &Grid) -> Result<Vec<Texel>, String> {
        codec(tree)?.decode(file, grid.inner, grid.border)
    }

    fn file_of(place: &Place) -> Option<Vec<u8>> {
        super::height_save::loaded_file("mate", place)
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
    let at = super::super::terrain::material_map_resource::AT.get().ok_or("material maps: no addresses")?;
    tree.type_object(at.vtable).map(MaterialMapResource).ok_or_else(|| "the material map resource type was not found".into())
}

pub type MaterialEdit = TileEdit<MaterialKind>;
pub type MaterialUndo = TileUndo<Texel>;

impl super::height_edit::Edited<Texel> {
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
        let field = crate::profile::libs::phive_static_compound::field().ok_or("the game's current field is not known")?;
        known(&MaterialTable::of_field(&field)?, id)?;
        self.set_with(area, |grid, texel| grid.changes_with(area, texel, |x, z, was| Ok(painted(was, id, weight(x, z)))), undo)
    }
}

#[cfg(test)]
mod tests {
    use super::{known, painted, Material, MaterialTable};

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
    fn ids_outside_the_table_are_refused() {
        let table = MaterialTable { materials: vec![Material { layer: 0, scale: [0.0; 2], color: [0.0; 3] }; 3] };
        assert!(known(&table, 2).is_ok());
        assert!(known(&table, 3).unwrap_err().contains("not in"));
    }
}
