// Which game dump runs: --game-dir (or --dump, config.rs; an app bundle's own copy) names a dump directory with
// ExeFS/ (main, sdk, subsdk*) and RomFS/.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub fn dir() -> &'static Path {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| match &crate::settings::get().files.game_dir {
        Some(d) => d.clone(),
        None => {
            eprintln!("[-] No game dump: pass --dump <DIR> or set --game-dir to a directory with ExeFS/ and RomFS/.");
            std::process::exit(2);
        }
    })
}

pub fn exefs() -> PathBuf {
    dir().join("ExeFS")
}

pub fn exefs_file(name: &str) -> PathBuf {
    exefs().join(name)
}

/// The ExeFS directory of the dump at `dir` (dumps name it "ExeFS" or lowercase "exefs").
fn exefs_of(dir: &Path) -> PathBuf {
    let e = dir.join("ExeFS");
    if e.is_dir() { e } else { dir.join("exefs") }
}

/// main.npdm of the dump at `dir`, if it is readable and starts with its META header.
fn main_npdm(dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(exefs_of(dir).join("main.npdm")).ok().filter(|d| d.starts_with(b"META"))
}

pub fn romfs() -> &'static Path {
    static R: OnceLock<PathBuf> = OnceLock::new();
    R.get_or_init(|| dir().join("RomFS"))
}

/// The game's program (title) id from ExeFS/main.npdm (the ACI0 section's program id), if readable.
pub fn title_id() -> Option<u64> {
    static T: OnceLock<u64> = OnceLock::new();
    if let Some(&tid) = T.get() {
        return Some(tid);
    }
    let dir = crate::settings::try_get()?.files.game_dir.as_deref()?;
    if let Some(tid) = title_id_of(dir) {
        let _ = T.set(tid);
        Some(tid)
    } else {
        None
    }
}

/// The program id of the dump at `dir`.
pub fn title_id_of(dir: &Path) -> Option<u64> {
    npdm_program_id(&exefs_of(dir).join("main.npdm"))
}

/// A game's control data (control.nacp): its title and display version.
pub struct Control {
    pub title: Option<String>,
    pub version: Option<String>,
}

/// The control data of the dump at `dir`: control.nacp beside ExeFS/ and RomFS/, or in Control/.
pub fn control_of(dir: &Path) -> Option<Control> {
    let d = ["control.nacp", "Control/control.nacp", "control/control.nacp"]
        .iter()
        .find_map(|p| std::fs::read(dir.join(p)).ok())?;
    let text = |at: usize, len: usize| {
        let b = d.get(at..at + len)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        let t = String::from_utf8_lossy(&b[..end]).trim().to_string();
        (!t.is_empty()).then_some(t)
    };
    // 16 language entries of 0x300 bytes (name 0x200, publisher 0x100; American English first), then the display
    // version at 0x3060. Newer control data may store the titles compressed (TitleCompression, the byte at 0x3215, 1):
    // the title area then holds a little-endian u16 length and that many bytes of raw deflate, which inflate to 32
    // entries (as LibHac reads them; BotW 1.9.0).
    let inflated = (d.get(0x3215) == Some(&1)).then(|| {
        let len = u16::from_le_bytes([*d.first()?, *d.get(1)?]) as usize;
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::DeflateDecoder::new(d.get(2..2 + len)?), &mut out).ok()?;
        Some(out)
    }).flatten();
    let title_text = |b: &[u8], at: usize| {
        let b = b.get(at..at + 0x200)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        let t = String::from_utf8_lossy(&b[..end]).trim().to_string();
        (!t.is_empty()).then_some(t)
    };
    let title = match &inflated {
        Some(t) => (0..t.len() / 0x300).find_map(|i| title_text(t, i * 0x300)),
        None => (0..16).find_map(|i| text(i * 0x300, 0x200)),
    };
    Some(Control {
        title,
        version: text(0x3060, 0x10),
    })
}

/// Save-data sizes from a game's control data, in bytes (0 where the game sets none).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct SaveSizes {
    pub user: i64,
    pub user_journal: i64,
    pub device: i64,
    pub device_journal: i64,
    pub user_max: i64,
    pub user_journal_max: i64,
    pub temporary: i64,
    pub cache: i64,
    pub cache_journal: i64,
    pub cache_max: i64,
    pub cache_index_max: u16,
}

/// The save-data sizes in control data `d`: user account and device save data at 0x3080..0x30a0, the extension
/// maxima, temporary and cache storage at 0x3148..0x318a.
pub fn save_sizes_of(d: &[u8]) -> SaveSizes {
    let q = |at: usize| d.get(at..at + 8).map_or(0, |b| i64::from_le_bytes(b.try_into().unwrap()));
    SaveSizes {
        user: q(0x3080),
        user_journal: q(0x3088),
        device: q(0x3090),
        device_journal: q(0x3098),
        user_max: q(0x3148),
        user_journal_max: q(0x3150),
        temporary: q(0x3168),
        cache: q(0x3170),
        cache_journal: q(0x3178),
        cache_max: q(0x3180),
        cache_index_max: d.get(0x3188..0x318a).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])),
    }
}

/// The running game's save-data sizes (zero without control data).
pub fn save_sizes() -> SaveSizes {
    static S: OnceLock<SaveSizes> = OnceLock::new();
    *S.get_or_init(|| {
        ["control.nacp", "Control/control.nacp", "control/control.nacp"]
            .iter()
            .find_map(|p| std::fs::read(dir().join(p)).ok())
            .map(|d| save_sizes_of(&d))
            .unwrap_or_default()
    })
}

/// The process's default core (main.npdm META 0x0f, the main thread's core): where a thread created without a core
/// runs (Horizon's ideal core -2, "use the process value"). None without a readable npdm.
pub fn default_core() -> Option<i32> {
    static C: OnceLock<Option<i32>> = OnceLock::new();
    *C.get_or_init(|| npdm_meta()?.get(0xf).copied().filter(|&c| c < 4).map(|c| c as i32))
}

/// The process's system resource size (main.npdm META 0x14): memory the kernel sets aside for the process's own kernel
/// objects and page tables, what svcGetInfo type 16 reports. 0 without one, or without a readable npdm.
pub fn system_resource_size() -> u64 {
    static S: OnceLock<u64> = OnceLock::new();
    *S.get_or_init(|| {
        npdm_meta().and_then(|d| Some(u32::from_le_bytes(d.get(0x14..0x18)?.try_into().ok()?) as u64)).unwrap_or(0)
    })
}

/// main.npdm of the running game's dump (from --game-dir).
fn npdm_meta() -> Option<Vec<u8>> {
    main_npdm(crate::settings::try_get()?.files.game_dir.as_deref()?)
}

/// Whether the dump at `dir` is a 32-bit (AArch32) program (main.npdm META flags bit 0 clear). Apple CPUs cannot run
/// 32-bit ARM code, so these games do not run.
pub fn is_32bit_of(dir: &Path) -> bool {
    main_npdm(dir)
        .and_then(|d| d.get(0xc).copied())
        .is_some_and(|flags| flags & 1 == 0)
}

/// Whether a mod's folder is named for another program. Its main.npdm cannot say: Atmosphere overwrites the program ids
/// in it with the running program's, and exlaunch's template names a fixed one.
pub fn is_other_title_dir(dir: &Path, tid: u64) -> bool {
    let name = dir.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    name.len() == 16 && u64::from_str_radix(&name, 16).is_ok_and(|t| t != tid)
}

/// The program id in an npdm file (its ACI0 section).
pub fn npdm_program_id(path: &Path) -> Option<u64> {
    let d = std::fs::read(path).ok()?;
    let i = d.windows(4).position(|w| w == b"ACI0")?;
    Some(u64::from_le_bytes(
        d.get(i + 0x10..i + 0x18)?.try_into().ok()?,
    ))
}

#[cfg(test)]
mod save_size_tests {
    use super::*;

    #[test]
    fn save_sizes_from_control_data() {
        // TotK 1.1.2's sizes at their offsets.
        let mut d = vec![0u8; 0x4000];
        let mut put = |at: usize, v: u64| d[at..at + 8].copy_from_slice(&v.to_le_bytes());
        put(0x3078, 0x0100f2c0115b6000);
        put(0x3080, 0x6690000);
        put(0x3088, 0x33c000);
        put(0x3168, 0x33c000);
        put(0x3180, 0x33dc000);
        d[0x3188] = 7;
        let s = save_sizes_of(&d);
        assert_eq!((s.user, s.user_journal, s.temporary, s.cache_max, s.cache_index_max), (0x6690000, 0x33c000, 0x33c000, 0x33dc000, 7));
        assert_eq!((s.device, s.user_max, s.cache), (0, 0, 0));
        assert_eq!(save_sizes_of(&[]), SaveSizes::default());
    }
}
