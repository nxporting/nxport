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

/// Default compression level for editor output (the Save path). TotK's own files use a higher level; this trades a
/// little size for speed. The game decompresses any level.
pub const LEVEL: i32 = 16;

/// Compress a blob with a dictionary (the inverse of decompress_with_dict), for writing e.g. a bcett.byml.zs mod file.
pub fn compress_with_dict(data: &[u8], dict: &[u8], level: i32) -> Result<Vec<u8>, String> {
    let mut c = zstd::bulk::Compressor::with_dictionary(level, dict)
        .map_err(|e| format!("zstd (dict) compress: {e}"))?;
    c.compress(data).map_err(|e| format!("zstd (dict) compress: {e}"))
}

/// Compress a blob without a dictionary.
pub fn compress(data: &[u8], level: i32) -> Result<Vec<u8>, String> {
    zstd::bulk::compress(data, level).map_err(|e| format!("zstd compress: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_round_trip() {
        let data = b"the quick brown fox jumps over the lazy dog".repeat(50);
        let z = compress(&data, LEVEL).expect("compress");
        assert!(z.len() < data.len());
        assert_eq!(decompress(&z).expect("decompress"), data);
    }

    /// With the game's bcett dictionary, round-trips one of its map files (compress -> decompress -> equal). Skipped
    /// without a dump (crate::editor::test_romfs).
    #[test]
    fn dict_round_trip_when_present() {
        let Some((data, dict)) = crate::editor::test_map_file() else { return };
        let z = compress_with_dict(&data, &dict, LEVEL).expect("compress");
        assert_eq!(decompress_with_dict(&z, &dict).expect("decompress"), data);
    }
}
