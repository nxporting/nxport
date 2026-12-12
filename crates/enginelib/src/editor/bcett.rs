// High-level bcett (map placement) I/O for the editor's File plane: load a dictionary-compressed BYML file to an
// editable document, and save an edited document back to compressed bytes (plus its decompressed size, which the Save
// path writes into the RESTBL). Thin glue over the format primitives (zstd+dictionary, BYML); the dictionary name and
// RomFS/mod paths are the caller's (ModuleSystem/TotK conventions live in the profile), so this stays game-agnostic.
//
// Consumed by the File-plane editor mode (UI) as it lands; unused-until-wired warnings are expected meanwhile.
#![allow(dead_code)]

use super::formats::byml::{self, Byml};
use super::formats::{restbl, zstd_dict};
use super::output::{ModBuilder, Project};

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

const DICTIONARY: &str = "bcett.byml.zsdic";
const DICTIONARIES: &str = "Pack/ZsDic.pack.zs";

/// A map file (RomFS path, compressed) as an edit starts from it.
pub fn open(staged: &ModBuilder, project: &Project, path: &str) -> Result<Byml, String> {
    let pack = project.original(DICTIONARIES).ok_or_else(|| format!("{DICTIONARIES} not found"))?;
    let bytes = project.base(staged, path).ok_or_else(|| format!("{path} not found"))?;
    load(&bytes, &pack, DICTIONARY)
}

/// Adds the map file `path`, changed to `doc`, to `staged`, with its size in the resource size table.
pub fn stage(staged: &mut ModBuilder, project: &Project, path: &str, doc: &Byml) -> Result<(), String> {
    let pack = project.original(DICTIONARIES).ok_or_else(|| format!("{DICTIONARIES} not found"))?;
    let table = project.size_table().ok_or("the resource size table was not found")?;
    let sizes = project.base(staged, &table).ok_or_else(|| format!("{table} not found"))?;
    export_mod(staged, doc, path, path.strip_suffix(".zs").unwrap_or(path), &pack, &table, &sizes)
}

/// Gives the running game the map files in `staged`, for when it loads them again: an area come back to is as saved. `allow`
/// has the game make room for a file of a size (the game's table of them is read at the start). Returns the files it
/// did not.
pub fn show(project: &Project, staged: &ModBuilder, allow: &dyn Fn(&str, u32) -> bool) -> Vec<String> {
    let sizes = || -> Option<restbl::Restbl> {
        let zs = staged.get(&format!("romfs/{}", project.size_table()?))?;
        restbl::Restbl::parse(&zstd_dict::decompress(zs).ok()?).ok()
    };
    let (sizes, dir) = (sizes(), project.shown());
    let mut later = Vec::new();
    for path in staged.paths().filter(|p| p.ends_with(".bcett.byml.zs")) {
        let file = path.strip_prefix("romfs/").and_then(|p| p.strip_suffix(".zs")).unwrap_or(path);
        let shown = || -> Option<()> {
            if !allow(file, sizes.as_ref()?.get(file)?) {
                return None;
            }
            // In one step: the game may be loading it.
            let to = dir.as_ref()?.join(path);
            let new = to.with_extension("new");
            std::fs::create_dir_all(to.parent()?).ok()?;
            std::fs::write(&new, staged.get(path)?).ok()?;
            std::fs::rename(&new, &to).ok()
        };
        if shown().is_none() {
            later.push(file.to_string());
        }
    }
    later
}

/// Assemble a complete, loadable mod for an edited bcett: the recompressed placement file plus an updated RESTBL (so
/// the game allocates enough for the new decompressed size). Paths are RomFS-relative (no leading slash). `zs_name`/
/// `restbl` identify the .zs resource names the game requests (without .zs) for the RESTBL CRC. Over-allocation is
/// safe; the exact buffer overhead is uncertain, so a margin is added (validate in play).
pub fn export_mod(
    out: &mut ModBuilder,
    doc: &Byml,
    bcett_romfs_zs: &str,     // "Banc/MainField/A-1_Static.bcett.byml.zs"
    bcett_resource: &str,     // "Banc/MainField/A-1_Static.bcett.byml" (RESTBL key)
    zsdic_pack: &[u8],
    restbl_romfs_zs: &str,    // "System/Resource/ResourceSizeTable.Product.121.rsizetable.zs"
    current_restbl_zs: &[u8],
) -> Result<(), String> {
    let (zbytes, dec_size) = save(doc, zsdic_pack, "bcett.byml.zsdic")?;
    out.set(format!("romfs/{bcett_romfs_zs}"), zbytes);

    let zs_dict = zstd_dict::load_dictionaries(zsdic_pack)?
        .get("zs.zsdic").cloned().ok_or("no zs dictionary")?;
    let restbl_raw = zstd_dict::decompress_with_dict(current_restbl_zs, &zs_dict)?;
    let mut tbl = restbl::Restbl::parse(&restbl_raw)?;
    // The file and some room; never less than the game gives it.
    let size = dec_size as u32 + 0x1000;
    tbl.set(bcett_resource, tbl.get(bcett_resource).map_or(size, |now| now.max(size)));
    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    let new_zs = zstd_dict::compress(&tbl.write(), zstd_dict::LEVEL)?;
    out.set(format!("romfs/{restbl_romfs_zs}"), new_zs);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// End-to-end on real compressed game files (crate::editor::test_romfs): load A-1_Static.bcett.byml.zs,
    /// move the first actor, save, reload — and confirm the edit survived the whole BYML+zstd+dictionary round trip.
    /// Skipped without game data.
    #[test]
    fn edit_move_actor_round_trip_when_present() {
        let Some(romfs) = crate::editor::test_romfs() else { return };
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

    /// A nested per-instance (Dynamic) parameter edit — what the File-plane property editor does via set_dynamic —
    /// survives the BYML+zstd round trip, and the actor's other Dynamic params are left intact. Gated on game data.
    #[test]
    fn edit_dynamic_param_round_trip_when_present() {
        let Some(romfs) = crate::editor::test_romfs() else { return };
        let pack = std::fs::read(format!("{romfs}/Pack/ZsDic.pack.zs")).expect("ZsDic");
        let file = std::fs::read(format!("{romfs}/Banc/MainField/A-1_Static.bcett.byml.zs")).expect("bcett");
        let mut doc = load(&file, &pack, "bcett.byml.zsdic").expect("load");

        // Find the first actor with a non-empty Dynamic dict, pick one scalar param, and flip it the way the editor
        // would (a bool is negated, a number is bumped), leaving the rest of Dynamic alone.
        let actors = doc.get("Actors").and_then(Byml::as_array).expect("Actors");
        let (idx, key, before, after, others) = actors
            .iter()
            .enumerate()
            .find_map(|(i, a)| {
                let d = a.get("Dynamic").and_then(Byml::as_dict)?;
                let (k, v) = d.iter().find(|(_, v)| {
                    matches!(v, Byml::Bool(_) | Byml::I32(_) | Byml::U32(_) | Byml::F32(_))
                })?;
                let new = match v {
                    Byml::Bool(b) => Byml::Bool(!b),
                    Byml::I32(n) => Byml::I32(n + 1),
                    Byml::U32(n) => Byml::U32(n + 1),
                    Byml::F32(f) => Byml::F32(f + 1.0),
                    _ => unreachable!(),
                };
                // The other params, to confirm they survive untouched.
                let others: Vec<(String, Byml)> =
                    d.iter().filter(|(ok, _)| *ok != k).map(|(ok, ov)| (ok.clone(), ov.clone())).collect();
                Some((i, k.clone(), v.clone(), new, others))
            })
            .expect("an actor with an editable Dynamic scalar");
        assert_ne!(before, after);

        if let Byml::Dict(root) = &mut doc {
            if let Some(Byml::Array(actors)) = root.get_mut("Actors") {
                if let Some(Byml::Dict(a)) = actors.get_mut(idx) {
                    if let Some(Byml::Dict(dynamic)) = a.get_mut("Dynamic") {
                        dynamic.insert(key.clone(), after.clone());
                    }
                }
            }
        }

        let (zbytes, _) = save(&doc, &pack, "bcett.byml.zsdic").expect("save");
        let back = load(&zbytes, &pack, "bcett.byml.zsdic").expect("reload");
        let d = back.get("Actors").and_then(Byml::as_array).unwrap()[idx]
            .get("Dynamic").and_then(Byml::as_dict).expect("Dynamic back");
        assert_eq!(d.get(&key), Some(&after), "the edited Dynamic param persisted");
        for (ok, ov) in &others {
            assert_eq!(d.get(ok), Some(ov), "another Dynamic param ({ok}) was left intact");
        }
        eprintln!("[dynamic e2e] actor {idx}: {key} {before:?} -> {after:?}; {} other params intact", others.len());
    }

    /// Full "Save as a mod": edit, export_mod (bcett + updated RESTBL), write the mod folder to disk, then read both
    /// files back and confirm the edit and the bumped RESTBL entry. Skipped without a dump (crate::editor::test_romfs).
    #[test]
    fn export_mod_writes_a_loadable_mod_when_present() {
        let Some(romfs) = crate::editor::test_romfs() else { return };
        let pack = std::fs::read(format!("{romfs}/Pack/ZsDic.pack.zs")).expect("ZsDic");
        let bcett_zs_path = "Banc/MainField/A-1_Static.bcett.byml.zs";
        let bcett_res = "Banc/MainField/A-1_Static.bcett.byml";
        let restbl_zs_path = "System/Resource/ResourceSizeTable.Product.112.rsizetable.zs";
        let file = std::fs::read(format!("{romfs}/{bcett_zs_path}")).expect("bcett");
        let restbl_zs = std::fs::read(format!("{romfs}/{restbl_zs_path}")).expect("restbl");

        let mut doc = load(&file, &pack, "bcett.byml.zsdic").expect("load");
        let moved = Byml::Array(vec![Byml::F32(10.0), Byml::F32(20.0), Byml::F32(30.0)]);
        if let Byml::Dict(root) = &mut doc {
            if let Some(Byml::Array(actors)) = root.get_mut("Actors") {
                if let Byml::Dict(a0) = &mut actors[0] {
                    a0.insert("Translate".to_string(), moved.clone());
                }
            }
        }
        let mut out = ModBuilder::default();
        export_mod(&mut out, &doc, bcett_zs_path, bcett_res, &pack, restbl_zs_path, &restbl_zs).expect("export");
        assert_eq!(out.len(), 2, "mod has the bcett + the RESTBL");

        let dir = std::env::temp_dir().join(format!("nxport-editor-modtest-{}", std::process::id()));
        out.add_to(&dir).expect("write mod");

        // bcett round-trips from the written mod.
        let got = std::fs::read(dir.join(format!("romfs/{bcett_zs_path}"))).expect("read bcett from mod");
        let back = load(&got, &pack, "bcett.byml.zsdic").expect("reload");
        assert_eq!(
            back.get("Actors").and_then(Byml::as_array).unwrap()[0].get("Translate"),
            Some(&moved)
        );
        // RESTBL entry bumped.
        let rb = std::fs::read(dir.join(format!("romfs/{restbl_zs_path}"))).expect("read restbl from mod");
        let zs_dict = zstd_dict::load_dictionaries(&pack).unwrap().get("zs.zsdic").cloned().unwrap();
        let tbl = restbl::Restbl::parse(&zstd_dict::decompress_with_dict(&rb, &zs_dict).unwrap()).unwrap();
        let sz = tbl.get(bcett_res).expect("restbl entry");
        assert!(zstd_dict::decompress(&rb).is_ok(), "the RESTBL needs no dictionary");
        eprintln!("[export] mod at {}; RESTBL {bcett_res} => {sz}", dir.display());
        assert!(sz > 100_000, "restbl size bumped to cover the edited file: {sz}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Map files written again read back the same and, with the same nodes written once, are no bigger than the game's
    /// (crate::editor::test_romfs).
    #[test]
    fn rewritten_files_are_no_bigger_when_present() {
        let Some(romfs) = crate::editor::test_romfs() else { return };
        let dicts = zstd_dict::load_dictionaries(&std::fs::read(format!("{romfs}/Pack/ZsDic.pack.zs")).unwrap()).unwrap();
        for file in ["I-7_Static", "I-7_Dynamic", "H-7_Static", "H-7_Dynamic", "Cave/Well_0049_GroupSet_000_Dynamic"] {
            let zs = std::fs::read(format!("{romfs}/Banc/MainField/{file}.bcett.byml.zs")).unwrap();
            let raw = zstd_dict::decompress_with_dict(&zs, &dicts[DICTIONARY]).unwrap();
            let doc = byml::parse(&raw).unwrap();
            let written = byml::write(&doc);
            assert!(byml::parse(&written).unwrap() == doc, "{file} reads back the same");
            assert!(written.len() <= raw.len(), "{file}: {} bytes written, {} in the game", written.len(), raw.len());
        }
    }
}
