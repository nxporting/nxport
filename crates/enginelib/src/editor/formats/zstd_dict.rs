// zstd decompression for the editor's File plane, including TotK's dictionary-compressed files. TotK compresses most
// RomFS files with zstd; placement (bcett), packs, and generic files each use a trained dictionary shipped in
// Pack/ZsDic.pack.zs (itself plain-zstd-compressed SARC holding zs.zsdic / bcett.byml.zsdic / pack.zsdic). Verified
// against the game's files (work/docs/MODULESYSTEM.md).

use std::collections::HashMap;
use std::io::Read;

use super::sarc::Sarc;

/// Load the named zstd dictionaries from a ZsDic pack's bytes (the contents of Pack/ZsDic.pack.zs).
pub fn load_dictionaries(zsdic_pack_zs: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    let pack = decompress(zsdic_pack_zs)?;
    let sarc = Sarc::parse(pack)?;
    let mut out = HashMap::new();
    for name in sarc.names().map(str::to_string).collect::<Vec<_>>() {
        if let Some(bytes) = sarc.get(&name) {
            out.insert(name, bytes.to_vec());
        }
    }
    Ok(out)
}

/// The dictionary a file's name implies: ".bcett.byml.zs" uses the bcett dictionary, ".pack.zs" the pack dictionary,
/// anything else the generic zs dictionary. Returns the dictionary-map key.
pub fn dict_name_for(file: &str) -> &'static str {
    if file.ends_with(".bcett.byml.zs") {
        "bcett.byml.zsdic"
    } else if file.ends_with(".pack.zs") {
        "pack.zsdic"
    } else {
        "zs.zsdic"
    }
}

/// Decompress a plain (no-dictionary) zstd blob.
pub fn decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    zstd::stream::decode_all(data).map_err(|e| format!("zstd: {e}"))
}

/// Decompress a zstd blob compressed with a dictionary.
pub fn decompress_with_dict(data: &[u8], dict: &[u8]) -> Result<Vec<u8>, String> {
    let mut dec = zstd::stream::read::Decoder::with_dictionary(data, dict)
        .map_err(|e| format!("zstd (dict): {e}"))?;
    let mut out = Vec::new();
    dec.read_to_end(&mut out).map_err(|e| format!("zstd (dict) read: {e}"))?;
    Ok(out)
}
