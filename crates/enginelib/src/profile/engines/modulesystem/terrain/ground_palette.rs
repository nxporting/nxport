// The materials the ground can be painted with, as the Terrain window shows them: those of the field's table by index, each
// with the name the game's grass setting of the same index gives its texture, its average colour, and a picture of the layer
// of the ground's texture array it is drawn from (decoded on a worker thread, handed to the workspace's image store).

use crate::profile::libs::byaml::byml;
use crate::horizon::fs::romfs::resolve_to_file;
use crate::profile::engines::modulesystem::terrain::material_table::MaterialTable;
use crate::profile::libs::agl::common::texture_data::TextureFile;
use std::sync::{Arc, Mutex};

pub struct GroundMaterial {
    /// The index a tile's texels name it by.
    pub id: u8,
    pub name: String,
    /// The texture layer, and the average colour (sRGB).
    pub layer: u32,
    pub color: [f32; 3],
}

/// The materials of the field they were last read for.
static MATERIALS: Mutex<Option<(String, Arc<Vec<GroundMaterial>>)>> = Mutex::new(None);

/// The materials of the current field, once `load` has read them.
pub fn materials() -> Arc<Vec<GroundMaterial>> {
    MATERIALS.lock().unwrap().as_ref().map(|m| m.1.clone()).unwrap_or_default()
}

/// Reads the materials of `field` where they are not read yet. On the game's thread.
pub fn load(field: &str) -> Result<(), String> {
    if MATERIALS.lock().unwrap().as_ref().is_some_and(|m| m.0 == field) {
        return Ok(());
    }
    let table = MaterialTable::of_field(field)?;
    let list: Vec<GroundMaterial> = table
        .materials
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let id = u8::try_from(i).ok()?;
            Some(GroundMaterial { id, name: name_of(id).unwrap_or_else(|| format!("Material {id}")), layer: m.layer, color: m.color.map(srgb) })
        })
        .collect();
    *MATERIALS.lock().unwrap() = Some((field.to_string(), Arc::new(list)));
    static PICTURES: std::sync::Once = std::sync::Once::new();
    PICTURES.call_once(|| {
        std::thread::spawn(|| {
            if let Err(e) = read_pictures() {
                eprintln!("[!] Terrain: pictures of the ground's materials: {e}");
            }
        });
    });
    Ok(())
}

/// The picture of a texture layer, once it is ready.
pub fn picture(layer: u32) -> Option<dear_imgui_rs::texture::ManagedTextureId> {
    crate::host::workspace::images::get(&key(layer))
}

fn key(layer: u32) -> String {
    format!("ground_material/{layer}")
}

fn srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// The texture's name in the grass setting of material `id`; the last materials of a table have none.
fn name_of(id: u8) -> Option<String> {
    let path = format!("Grass/ResTeraMatItem/TeraMat{id:03}.game__grass__ResTeraMatItem.bgyml");
    let file = crate::profile::engines::modulesystem::ares::file_in_archive("Pack/Grass.pack", &path)?;
    byml::parse(&file).ok()?.get("TexName")?.as_str().map(str::to_string)
}

/// The side of the pictures: the level of the texture that has it is taken.
const SIDE: usize = 128;

/// Queues the picture of every layer.
fn read_pictures() -> Result<(), String> {
    let path = resolve_to_file("TexToGo/MaterialAlb.txtg").ok_or("the ground's textures were not found")?;
    let texture = TextureFile::read(std::fs::read(path).map_err(|e| e.to_string())?)?;
    let level = (0..texture.levels).find(|l| texture.width >> l <= SIDE).unwrap_or(0);
    for layer in 0..texture.layers {
        let (w, h, mut rgba) = texture.pixels(layer, level).ok_or_else(|| format!("layer {layer} could not be decoded"))?;
        // The array's alpha is not opacity.
        rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        crate::host::workspace::images::queue(key(layer as u32), w as u32, h as u32, rgba);
    }
    Ok(())
}
