// sead::HashCRC32: the CRC-32 (IEEE) Nintendo's libraries hash names and paths with (agl parameter names, the resource
// size table's paths).

/// The hash of `data`.
pub fn calc_hash(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_standard_check_values() {
        assert_eq!(calc_hash(b""), 0);
        assert_eq!(calc_hash(b"123456789"), 0xCBF4_3926);
        assert_eq!(calc_hash(b"a"), 0xE8B7_BE43);
    }
}
