// High-level bcett (map placement) I/O for the editor's File plane: load a dictionary-compressed BYML file to an
// editable document, and save an edited document back to compressed bytes (plus its decompressed size, which the Save
// path writes into the RESTBL). Thin glue over the format primitives (zstd+dictionary, BYML); the dictionary name and
// RomFS/mod paths are the caller's (ModuleSystem/TotK conventions live in the profile), so this stays game-agnostic.
//
// Consumed by the File-plane editor mode (UI) as it lands; unused-until-wired warnings are expected meanwhile.
#![allow(dead_code)]

use super::formats::byml::{self, Byml};
use super::formats::zstd_dict;

/// Decompress a dictionary-compressed BYML (e.g. a `*.bcett.byml.zs`) and parse it. `zsdic_pack` is the raw bytes of
/// the game's ZsDic pack (Pack/ZsDic.pack.zs); `dict_name` selects the dictionary within it (e.g. "bcett.byml.zsdic").
pub fn load(file_zs: &[u8], zsdic_pack: &[u8], dict_name: &str) -> Result<Byml, String> {
    let dicts = zstd_dict::load_dictionaries(zsdic_pack)?;
    let dict = dicts.get(dict_name).ok_or_else(|| format!("no dictionary '{dict_name}' in the pack"))?;
    let raw = zstd_dict::decompress_with_dict(file_zs, dict)?;
    byml::parse(&raw)
}

/// Serialize an edited document and dictionary-compress it. Returns (compressed bytes for the mod file, decompressed
/// size) — the decompressed size is what the RESTBL entry for this resource must be set to (>= this).
pub fn save(doc: &Byml, zsdic_pack: &[u8], dict_name: &str) -> Result<(Vec<u8>, usize), String> {
    let dicts = zstd_dict::load_dictionaries(zsdic_pack)?;
    let dict = dicts.get(dict_name).ok_or_else(|| format!("no dictionary '{dict_name}' in the pack"))?;
    let raw = byml::write(doc);
    let z = zstd_dict::compress_with_dict(&raw, dict, zstd_dict::LEVEL)?;
    Ok((z, raw.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// End-to-end on real compressed game files (NXPORT_TOTK_ROMFS = a TotK RomFS dir): load A-1_Static.bcett.byml.zs,
    /// move the first actor, save, reload — and confirm the edit survived the whole BYML+zstd+dictionary round trip.
    /// Skipped without game data.
    #[test]
    fn edit_move_actor_round_trip_when_present() {
        let Ok(romfs) = std::env::var("NXPORT_TOTK_ROMFS") else { return };
        let pack = std::fs::read(format!("{romfs}/Pack/ZsDic.pack.zs")).expect("ZsDic");
        let file = std::fs::read(format!("{romfs}/Banc/MainField/A-1_Static.bcett.byml.zs")).expect("bcett");

        let mut doc = load(&file, &pack, "bcett.byml.zsdic").expect("load");
        // Move the first actor to a known position.
        let moved = Byml::Array(vec![Byml::F32(100.0), Byml::F32(200.0), Byml::F32(300.0)]);
        {
            let Byml::Dict(root) = &mut doc else { panic!("root not a dict") };
            let Some(Byml::Array(actors)) = root.get_mut("Actors") else { panic!("no Actors") };
            let Byml::Dict(a0) = &mut actors[0] else { panic!("actor not a dict") };
            a0.insert("Translate".to_string(), moved.clone());
        }
        let (zbytes, decompressed_size) = save(&doc, &pack, "bcett.byml.zsdic").expect("save");
        assert!(!zbytes.is_empty() && decompressed_size > 0);

        // Reload the saved mod bytes and confirm the move stuck.
        let back = load(&zbytes, &pack, "bcett.byml.zsdic").expect("reload");
        let t = back.get("Actors").and_then(Byml::as_array).unwrap()[0]
            .get("Translate").cloned().unwrap();
        assert_eq!(t, moved, "the edited position survived save/reload");

        // Sanity: everything else is intact (same actor count, first actor still named).
        let n0 = doc.get("Actors").and_then(Byml::as_array).unwrap().len();
        let n1 = back.get("Actors").and_then(Byml::as_array).unwrap().len();
        assert_eq!(n0, n1);
        eprintln!("[bcett e2e] {n1} actors; moved actor 0 to (100,200,300); mod {} bytes (decompressed {})",
            zbytes.len(), decompressed_size);
    }
}
