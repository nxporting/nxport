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
    let exefs = dir.join("ExeFS");
    let exefs = if exefs.is_dir() { exefs } else { dir.join("exefs") };
    npdm_program_id(&exefs.join("main.npdm"))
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

/// main.npdm of the game's ExeFS, if it is readable and starts with its META header.
fn npdm_meta() -> Option<Vec<u8>> {
    let dir = crate::settings::try_get()?.files.game_dir.as_deref()?;
    let exefs = dir.join("ExeFS");
    let exefs = if exefs.is_dir() { exefs } else { dir.join("exefs") };
    std::fs::read(exefs.join("main.npdm")).ok().filter(|d| d.starts_with(b"META"))
}

/// Whether the dump at `dir` is a 32-bit (AArch32) program (main.npdm META flags bit 0 clear). Apple CPUs cannot run
/// 32-bit ARM code, so these games do not run.
pub fn is_32bit_of(dir: &Path) -> bool {
    let exefs = dir.join("ExeFS");
    let exefs = if exefs.is_dir() { exefs } else { dir.join("exefs") };
    std::fs::read(exefs.join("main.npdm"))
        .ok()
        .filter(|d| d.starts_with(b"META"))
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

/// The default game (TotK 1.1.2): engine code with TotK-specific patches (frame pacer, ...) checks this; those patches
/// also verify the instructions they replace. Identified by its title id, never by what a game lacks.
pub fn is_totk() -> bool {
    crate::profile::is_totk()
}
