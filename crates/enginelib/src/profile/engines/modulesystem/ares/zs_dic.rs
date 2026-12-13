// ZsDic (Pack/ZsDic.pack): the zstd dictionaries the resource system decompresses its files with; files compressed with
// them here, so the game reads them as its own.

/// The level the editor compresses at. The game decompresses any level.
pub const LEVEL: i32 = 16;

/// Compresses `data` with a dictionary of the game's.
pub fn compress_with_dict(data: &[u8], dict: &[u8], level: i32) -> Result<Vec<u8>, String> {
    let mut c = zstd::bulk::Compressor::with_dictionary(level, dict).map_err(|e| format!("zstd (dict) compress: {e}"))?;
    c.compress(data).map_err(|e| format!("zstd (dict) compress: {e}"))
}

/// Compresses `data` without a dictionary.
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
        assert_eq!(zstd::stream::decode_all(z.as_slice()).expect("decompress"), data);
    }
}
