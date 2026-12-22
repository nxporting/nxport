// Static compound files (.bphsc): a map section's scenery collision, one Havok compound shape instance per entry. When
// entries with such collision move, the file is saved with their instances where they now are, so the section loads
// with its collision in place. Only the instances' transforms are taken from the running game: the game loads the file
// in place and changes other bytes of it while it runs.

use super::objects::MapEntry;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::zs_dic;
use crate::profile::libs::{hknp_compound_shape, phive_static_compound::StaticCompoundSet};
use std::collections::BTreeMap;

/// The game's dictionaries, and the one its static compound files are compressed with.
const DICTIONARIES: &str = "Pack/ZsDic.pack";
const DICTIONARY: &str = "zs.zsdic";

/// The files a map file's section may have its collision in (RomFS paths, ".zs"): the loader names them by field, the
/// section's letter and number, and a quarter of it in each direction.
fn candidates(map_file: &str) -> Vec<String> {
    // Banc/<field>/<section>_<Static|Dynamic>.bcett.byml
    let mut parts = map_file.trim_start_matches('/').split('/');
    let (Some("Banc"), Some(field), Some(name)) = (parts.next(), parts.next(), parts.next()) else { return Vec::new() };
    let Some(section) = name.split('_').next().filter(|s| s.contains('-')) else { return Vec::new() };
    (0..4)
        .flat_map(|x| (0..4).map(move |z| (x, z)))
        .map(|(x, z)| format!("Phive/StaticCompoundBody/{field}/{field}_{section}_X{x}_Z{z}.Nin_NX_NVN.bphsc.zs"))
        .collect()
}

/// The bytes of [addr, addr+len) in guest memory.
fn bytes(addr: u64, len: usize) -> Option<Vec<u8>> {
    crate::guest::memory::readable(addr, len as u64).then(|| {
        let mut v = vec![0u8; len];
        // SAFETY: checked readable.
        unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, v.as_mut_ptr(), len) };
        v
    })
}

/// A static compound file (RomFS path, ".zs") as an edit starts from it: as the mod last made it, else the game's,
/// decompressed with `dictionary` (the resource system has the loaded file in place and does not hand it out again).
/// None unless it is `size` bytes.
fn base(staged: &ModBuilder, project: &Project, path: &str, dictionary: &[u8], size: usize) -> Option<Vec<u8>> {
    project
        .saved_source(staged, path)
        .or_else(|| {
            let z = std::fs::read(project.romfs.join(path)).ok()?;
            zstd::bulk::Decompressor::with_dictionary(dictionary).ok()?.decompress(&z, size).ok()
        })
        .filter(|f| f.len() == size)
}

/// Of the candidate files, the one loaded at [base, base+size): the same size, and the fewest bytes differing.
fn loaded_as(
    staged: &ModBuilder,
    project: &Project,
    dictionary: &[u8],
    candidates: &[String],
    at: u64,
    size: usize,
) -> Option<(String, Vec<u8>)> {
    let loaded = bytes(at, size)?;
    candidates
        .iter()
        .filter_map(|path| {
            let file = base(staged, project, path, dictionary, size)?;
            let differing = file.iter().zip(&loaded).filter(|(a, b)| a != b).count();
            Some((differing, path.clone(), file))
        })
        .min_by_key(|c| c.0)
        .map(|(_, path, file)| (path, file))
}

/// Adds to `staged` the static compound files of the entries `moved` (hash, map file entry) whose collision is in one, with
/// their instances' transforms as the game has them now. On the game's main thread.
pub fn stage(staged: &mut ModBuilder, project: &Project, moved: &[(u64, &MapEntry)]) -> Result<(), String> {
    let Some(shape_at) = hknp_compound_shape::AT.get() else { return Ok(()) };
    // By set: its loaded file, the files it may be, and the instance records to take over (address).
    let mut sets: BTreeMap<u64, ((u64, usize), Vec<String>, Vec<u64>)> = BTreeMap::new();
    for &(hash, entry) in moved {
        let Some((set, index)) = super::live_edits::find(hash).and_then(|p| p.static_compound()).and_then(StaticCompoundSet::of)
        else {
            continue;
        };
        let file = set.loaded_file().ok_or_else(|| format!("the collision file of entry {hash:#x} was not found in memory"))?;
        let instances = set.entry_instances(index);
        let set = sets.entry(set.0).or_insert_with(|| (file, candidates(&entry.file), Vec::new()));
        for (shape, id) in instances {
            let r = shape.instance(id).ok_or_else(|| format!("entry {hash:#x}: instance {id} not found"))?;
            if r < file.0 || r + shape_at.instance_size > file.0 + file.1 as u64 {
                return Err(format!("entry {hash:#x}: its collision is not in its section's file"));
            }
            set.2.push(r);
        }
    }
    if sets.is_empty() {
        return Ok(());
    }
    let dictionary = super::with(|b| b.file_in_archive(DICTIONARIES, DICTIONARY))
        .flatten()
        .ok_or_else(|| format!("{DICTIONARY} not found in {DICTIONARIES}"))?;
    for ((base, size), candidates, records) in sets.into_values() {
        let (path, mut file) = loaded_as(staged, project, &dictionary, &candidates, base, size)
            .ok_or_else(|| format!("no collision file of {} matches the one loaded", candidates.first().map_or("?", |c| c.as_str())))?;
        for r in records {
            let offset = (r - base) as usize;
            for (field, len) in [(shape_at.rotation, 16), (shape_at.translation, 12), (shape_at.scale, 12)] {
                let now = bytes(r + field, len).ok_or("an instance could not be read")?;
                let at = offset + field as usize;
                file[at..at + len].copy_from_slice(&now);
            }
        }
        staged.set(format!("romfs/{}.zs", game_path(&path)), zs_dic::compress_with_dict(&file, &dictionary, zs_dic::LEVEL)?);
        staged.set_source(&path, file);
    }
    Ok(())
}

/// Gives the running game the static compound files in `staged`, for when it loads a section again: its collision comes
/// back where it was saved. They keep the size the game made room for.
pub fn show(project: &Project, staged: &ModBuilder) {
    let Some(dir) = project.shown() else { return };
    for path in staged.paths().filter(|p| p.ends_with(".bphsc.zs")) {
        let (Some(bytes), to) = (staged.get(path), dir.join(path)) else { continue };
        // In one step: the game may be loading it.
        let new = to.with_extension("new");
        let _ = to.parent().map(std::fs::create_dir_all);
        if std::fs::write(&new, bytes).is_ok() {
            let _ = std::fs::rename(&new, &to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sections_collision_files() {
        let c = candidates("Banc/MainField/I-7_Static.bcett.byml");
        assert_eq!(c.len(), 16);
        assert!(c.contains(&"Phive/StaticCompoundBody/MainField/MainField_I-7_X1_Z0.Nin_NX_NVN.bphsc.zs".to_string()));
        assert!(candidates("Banc/SmallDungeon/DgnSmall_001.bcett.byml").is_empty());
    }
}
