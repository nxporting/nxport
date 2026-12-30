// The materials the ground can be painted with, as the Terrain window shows them: those of the field's table by index, each
// with the name the game's grass setting of the same index gives its texture, its average colour, and a picture of the layer
// of the ground's texture array it is drawn from (decoded on a worker thread, handed to the workspace's image store).

use crate::profile::libs::byaml::byml;
use crate::horizon::fs::romfs::resolve_to_file;
use crate::profile::engines::modulesystem::terrain::material_table::MaterialTable;
use std::io::{Read, Seek, SeekFrom};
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
    let file = crate::profile::engines::modulesystem::editor::with(|b| b.file_in_archive("Pack/Grass.pack", &path)).flatten()?;
    byml::parse(&file).ok()?.get("TexName")?.as_str().map(str::to_string)
}

/// A .txtg file: a header, a record (layer, level) and a size for each surface, then the surfaces one after another,
/// each compressed.
const TXTG_MAGIC: &[u8; 4] = b"6PK0";
/// ASTC with blocks of 8 x 8, sRGB.
const ASTC_8X8_SRGB: u16 = 0x101;
/// The side of the pictures: the level of the texture that has it is taken.
const SIDE: usize = 128;

struct Txtg {
    width: usize,
    height: usize,
    /// Layer, level, and where the surface is in the file.
    surfaces: Vec<(u32, u32, u64, usize)>,
}

impl Txtg {
    fn read(file: &mut impl Read) -> Result<Self, String> {
        let mut take = |n: usize| -> Result<Vec<u8>, String> {
            let mut b = vec![0; n];
            file.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ok(b)
        };
        let half = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
        let mut header = take(0x50)?;
        if &header[4..8] != TXTG_MAGIC {
            return Err("not a texture file".into());
        }
        if half(&header, 0x3c) != ASTC_8X8_SRGB {
            return Err(format!("format {:#x} is not read here", half(&header, 0x3c)));
        }
        let size = usize::from(half(&header, 0));
        header.extend(take(size.checked_sub(0x50).ok_or("a short header")?)?);
        let (width, height, count) = (usize::from(half(&header, 8)), usize::from(half(&header, 10)), usize::from(half(&header, 12)) * usize::from(header[14]));
        let (records, sizes) = (take(4 * count)?, take(8 * count)?);
        let mut at = (size + 12 * count) as u64;
        let surfaces = (0..count)
            .map(|i| {
                let bytes = u32::from_le_bytes([0, 1, 2, 3].map(|k| sizes[8 * i + k])) as usize;
                let here = at;
                at += bytes as u64;
                (u32::from(half(&records, 4 * i)), u32::from(records[4 * i + 2]), here, bytes)
            })
            .collect();
        Ok(Txtg { width, height, surfaces })
    }
}

/// Queues the picture of every layer.
fn read_pictures() -> Result<(), String> {
    let path = resolve_to_file("TexToGo/MaterialAlb.txtg").ok_or("the ground's textures were not found")?;
    let mut file = std::io::BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let texture = Txtg::read(&mut file)?;
    let level = (0..).find(|l| texture.width >> l <= SIDE).unwrap_or(0);
    let (w, h) = ((texture.width >> level).max(1), (texture.height >> level).max(1));
    for &(layer, _, at, bytes) in texture.surfaces.iter().filter(|s| s.1 == level) {
        let mut packed = vec![0; bytes];
        file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(&mut packed)).map_err(|e| e.to_string())?;
        let tiled = zstd::stream::decode_all(&packed[..]).map_err(|e| e.to_string())?;
        let rgba = pixels(&tiled, w, h).ok_or_else(|| format!("layer {layer} could not be decoded"))?;
        crate::host::workspace::images::queue(key(layer), w as u32, h as u32, rgba);
    }
    Ok(())
}

/// The RGBA pixels of a block-linear surface of ASTC 8 x 8 blocks.
fn pixels(tiled: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let (cols, rows) = (w.div_ceil(8), h.div_ceil(8));
    let pitch = (cols * 16).next_multiple_of(64);
    // A level has the largest blocks, up to 16 GOBs, that its rows fill more than half of.
    let mut gobs = 16;
    while gobs > 1 && rows <= gobs / 2 * 8 {
        gobs /= 2;
    }
    let mut linear = vec![0u8; cols * rows * 16];
    for y in 0..rows {
        for x in 0..cols {
            let from = crate::nvn::layout::block_linear_offset(x * 16, y, pitch, gobs);
            linear[(y * cols + x) * 16..][..16].copy_from_slice(tiled.get(from..from + 16)?);
        }
    }
    let mut out = vec![0u32; w * h];
    texture2ddecoder::decode_astc(&linear, w, h, 8, 8, &mut out).ok()?;
    // (Packed as blue, green, red, alpha bytes; the array's alpha is not opacity.)
    Some(out.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_follow_each_other_in_the_file() {
        let mut f = vec![0u8; 0x50];
        f[0] = 0x50;
        f[4..8].copy_from_slice(TXTG_MAGIC);
        f[8..14].copy_from_slice(&[0, 4, 0, 4, 2, 0]);
        f[14] = 2;
        f[0x3c..0x3e].copy_from_slice(&ASTC_8X8_SRGB.to_le_bytes());
        for (layer, level) in [(0u8, 0u8), (1, 0), (0, 1), (1, 1)] {
            f.extend([layer, 0, level, 1]);
        }
        for size in [10u32, 20, 5, 6] {
            f.extend(size.to_le_bytes());
            f.extend(6u32.to_le_bytes());
        }
        let t = Txtg::read(&mut &f[..]).unwrap();
        assert_eq!((t.width, t.height), (1024, 1024));
        let start = f.len() as u64;
        assert_eq!(t.surfaces, [(0, 0, start, 10), (1, 0, start + 10, 20), (0, 1, start + 30, 5), (1, 1, start + 35, 6)]);
        f[0x3c] = 2;
        assert!(Txtg::read(&mut &f[..]).is_err());
    }
}
