// ZsDic (Pack/ZsDic.pack): the zstd dictionaries the resource system decompresses its files with; files compressed with
// them here, so the game reads them as its own.

/// The level the editor compresses at. The game decompresses any level.
pub const LEVEL: i32 = 16;

/// Compresses `data` with a dictionary of the game's.
pub fn compress_with_dict(data: &[u8], dict: &[u8], level: i32) -> Result<Vec<u8>, String> {
    let mut c = zstd::bulk::Compressor::with_dictionary(level, dict).map_err(|e| format!("zstd (dict) compress: {e}"))?;
    c.compress(data).map_err(|e| format!("zstd (dict) compress: {e}"))
}

/// Decompresses `data`, compressed with a dictionary of the game's.
pub fn decompress_with_dict(data: &[u8], dict: &[u8]) -> Result<Vec<u8>, String> {
    let mut d = zstd::stream::Decoder::with_dictionary(data, dict).map_err(|e| format!("zstd (dict) decompress: {e}"))?;
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut d, &mut out).map_err(|e| format!("zstd (dict) decompress: {e}"))?;
    Ok(out)
}

/// Compresses `data` without a dictionary.
pub fn compress(data: &[u8], level: i32) -> Result<Vec<u8>, String> {
    zstd::bulk::compress(data, level).map_err(|e| format!("zstd compress: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_round_trip() {
        let dict = b"the quick brown fox jumps over the lazy dog".repeat(8);
        let data = b"a lazy dog and a quick brown fox".repeat(20);
        let z = compress_with_dict(&data, &dict, LEVEL).expect("compress");
        assert_eq!(decompress_with_dict(&z, &dict).expect("decompress"), data);
    }

    #[test]
    fn plain_round_trip() {
        let data = b"the quick brown fox jumps over the lazy dog".repeat(50);
        let z = compress(&data, LEVEL).expect("compress");
        assert!(z.len() < data.len());
        assert_eq!(zstd::stream::decode_all(z.as_slice()).expect("decompress"), data);
    }
}
