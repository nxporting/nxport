// Vertex attributes of 10, 10, 10 and 2 bit integers, for devices that cannot fetch them: a repacked stream has them as
// 16-bit ones.

/// Whether an NVN format packs integers in 10, 10, 10 and 2 bits, and if so whether they are signed.
pub fn packed_integers(nvn: u32) -> Option<bool> {
    match nvn {
        62 | 107 => Some(false),
        106 | 108 => Some(true),
        _ => None,
    }
}

/// Such an attribute as four 16-bit integers.
pub fn unpack_integers(v: u32, signed: bool) -> u64 {
    // Each number's place from the top of the word, and its width.
    [(22, 10), (12, 10), (2, 10), (0, 2)].iter().enumerate().fold(0, |all, (i, &(up, bits))| {
        let top = v << up;
        let n = if signed { (top as i32 >> (32 - bits)) as u16 } else { (top >> (32 - bits)) as u16 };
        all | (n as u64) << (16 * i)
    })
}

#[cfg(test)]
mod tests {
    use super::unpack_integers;

    #[test]
    fn ten_ten_ten_two() {
        let v = 1 | 1023 << 10 | 512 << 20 | 2 << 30;
        assert_eq!(unpack_integers(v, false), 1 | 1023 << 16 | 512 << 32 | 2 << 48);
        let s = |x: i16| x as u16 as u64;
        assert_eq!(unpack_integers(v, true), 1 | s(-1) << 16 | s(-512) << 32 | s(-2) << 48);
    }
}
