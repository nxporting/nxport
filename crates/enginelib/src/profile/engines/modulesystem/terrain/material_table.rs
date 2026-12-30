// The terrain's material table: the field's .tscb file lists the materials a tile's texels name by index. Each has the layer
// of the material texture arrays it is drawn from, the texture scale and an average colour.
// Read from the file: it is none of the types the game's file loader has (TotK 1.1.2 main+0xef2e8c lists them).

use crate::horizon::fs::romfs::resolve_to_file;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// One material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// The layer of the material texture arrays.
    pub layer: u32,
    /// The texture scale along the two axes, per metre.
    pub scale: [f32; 2],
    /// The average colour (linear RGB).
    pub color: [f32; 3],
}

/// The materials of a field, by index.
#[derive(Debug, PartialEq)]
pub struct MaterialTable {
    pub materials: Vec<Material>,
}

/// In the file: the magic, where the count is, where the offsets are, and the size of a record (the layer, then 15 floats), with the
/// places in it of the scale and the colour.
const MAGIC: &[u8; 4] = b"TSCB";
const COUNT_AT: usize = 0x34;
const OFFSETS_AT: usize = 0x394;
const RECORD: usize = 64;
const SCALE_AT: usize = 4 + 3 * 4;
const COLOR_AT: usize = 4 + 11 * 4;

impl MaterialTable {
    /// The table of a .tscb file's bytes.
    pub fn parse(file: &[u8]) -> Result<Self, String> {
        if file.get(..4) != Some(MAGIC) {
            return Err("not a terrain scene file".into());
        }
        let word = |at: usize| -> Result<u32, String> {
            file.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| format!("the terrain scene file ends before {at:#x}"))
        };
        let float = |at: usize| word(at).map(f32::from_bits);
        let count = word(COUNT_AT)? as usize;
        let mut materials = Vec::with_capacity(count);
        for i in 0..count {
            let at = OFFSETS_AT + 4 * i;
            // The offset is from its own place.
            let record = at + word(at)? as usize;
            if record + RECORD > file.len() {
                return Err(format!("material {i} lies past the end of the file"));
            }
            materials.push(Material {
                layer: word(record)?,
                scale: [float(record + SCALE_AT)?, float(record + SCALE_AT + 4)?],
                color: [float(record + COLOR_AT)?, float(record + COLOR_AT + 4)?, float(record + COLOR_AT + 8)?],
            });
        }
        Ok(MaterialTable { materials })
    }

    /// The table of the running game's `field` ("MainField").
    pub fn of_field(field: &str) -> Result<Arc<Self>, String> {
        static READ: Mutex<BTreeMap<String, Arc<MaterialTable>>> = Mutex::new(BTreeMap::new());
        let mut read = READ.lock().unwrap();
        if let Some(table) = read.get(field) {
            return Ok(table.clone());
        }
        let path = resolve_to_file(&format!("TerrainArc/{field}.tscb")).ok_or_else(|| format!("the terrain scene file of {field} was not found"))?;
        let table = Arc::new(Self::parse(&std::fs::read(path).map_err(|e| e.to_string())?)?);
        read.insert(field.to_string(), table.clone());
        Ok(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(records: &[(u32, [f32; 2], [f32; 3])]) -> Vec<u8> {
        let mut f = vec![0u8; OFFSETS_AT + 4 * records.len()];
        f[..4].copy_from_slice(MAGIC);
        f[COUNT_AT..COUNT_AT + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
        for (i, (layer, scale, color)) in records.iter().enumerate() {
            let at = OFFSETS_AT + 4 * i;
            let record = f.len();
            f[at..at + 4].copy_from_slice(&((record - at) as u32).to_le_bytes());
            let mut r = [0u8; RECORD];
            r[..4].copy_from_slice(&layer.to_le_bytes());
            for (k, v) in scale.iter().enumerate() {
                r[SCALE_AT + 4 * k..][..4].copy_from_slice(&v.to_le_bytes());
            }
            for (k, v) in color.iter().enumerate() {
                r[COLOR_AT + 4 * k..][..4].copy_from_slice(&v.to_le_bytes());
            }
            f.extend_from_slice(&r);
        }
        f
    }

    #[test]
    fn reads_layers_scales_and_colors() {
        let table = MaterialTable::parse(&file(&[(7, [0.1, 0.2], [0.5, 0.25, 0.125]), (0, [0.05, 0.05], [1.0, 0.0, 0.0])])).unwrap();
        assert_eq!(table.materials.len(), 2);
        assert_eq!(table.materials[0], Material { layer: 7, scale: [0.1, 0.2], color: [0.5, 0.25, 0.125] });
        assert_eq!(table.materials[1].layer, 0);
    }

    #[test]
    fn refuses_other_files_and_short_ones() {
        assert!(MaterialTable::parse(b"TSCX").is_err());
        let mut f = file(&[(1, [0.0; 2], [0.0; 3])]);
        f.truncate(f.len() - 8);
        assert!(MaterialTable::parse(&f).is_err());
    }
}
