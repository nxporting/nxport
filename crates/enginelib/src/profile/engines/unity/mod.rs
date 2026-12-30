// Unity games (IL2CPP): Unity's own quality settings, changed while the game runs as a game's options menu would change
// them, through the engine functions Unity registers for its scripts.

mod internal_calls;
mod quality_settings;

use std::sync::OnceLock;

pub use quality_settings::{real_time, tick, unavailable};

/// Whether the running game is Unity (IL2CPP).
pub fn detected() -> bool {
    internal_calls::resolver().is_some()
}

/// The game's Unity version (major, minor, patch), from the header of its RomFS's Data/globalgamemanagers: a Unity
/// SerializedFile, big-endian, whose metadata starts with the NUL-terminated version string ("2017.4.9f1"). The header
/// is 20 bytes (metadata size, file size, format, data offset, endianness + 3 reserved); from format 22 on, 48 (then
/// u32 metadata size, u64 file size, u64 data offset, u64 reserved).
pub fn version() -> Option<(u32, u32, u32)> {
    static V: OnceLock<Option<(u32, u32, u32)>> = OnceLock::new();
    *V.get_or_init(|| {
        let file = std::fs::read(crate::game::romfs().join("Data/globalgamemanagers")).ok()?;
        let (s, v) = parse_version(&file)?;
        println!("[+] Unity {s}");
        Some(v)
    })
}

/// A SerializedFile's version string and its (major, minor, patch) (see `version`).
fn parse_version(file: &[u8]) -> Option<(&str, (u32, u32, u32))> {
    let format = u32::from_be_bytes(file.get(8..12)?.try_into().ok()?);
    let s = file.get(if format >= 22 { 48 } else { 20 }..)?;
    let s = std::str::from_utf8(&s[..s.iter().position(|&c| c == 0)?]).ok()?;
    // "2017.4.9f1": the release letter and its number follow the patch.
    let mut n = s.split(|c: char| !c.is_ascii_digit()).map(|p| p.parse::<u32>());
    Some((s, (n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(format: u32, version: &str) -> Vec<u8> {
        let mut f = vec![0u8; if format >= 22 { 48 } else { 20 }];
        f[8..12].copy_from_slice(&format.to_be_bytes());
        f.extend_from_slice(version.as_bytes());
        f.push(0);
        f
    }

    /// Both header layouts, as Cuphead (format 17, 2017.4.9f1) and Among Us (format 22, 2022.3.44f1) have them.
    #[test]
    fn version_from_both_header_layouts() {
        assert_eq!(parse_version(&header(17, "2017.4.9f1")), Some(("2017.4.9f1", (2017, 4, 9))));
        assert_eq!(parse_version(&header(22, "2022.3.44f1")), Some(("2022.3.44f1", (2022, 3, 44))));
        assert_eq!(parse_version(&[0; 8]), None);
    }
}
