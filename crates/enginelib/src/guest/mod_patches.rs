// ExeFS code mods: IPS / IPS32 / pchtxt patches from the enabled mods' exefs/ folders (see horizon::fs::mods), applied to a
// loaded module selected by its NSO build id, as Atmosphere and Ryujinx do.
//
// - `<build id>.ips` (IPS: "PATCH" ... "EOF") and IPS32 ("IPS32" ... "EEOF"). The file name is the module's build id
//   in hex (Atmosphere trims trailing zero bytes; any prefix of at least 16 hex digits matches). Offsets count the
//   0x100-byte NSO header, so module offset = patch offset - 0x100.
// - `*.pchtxt`: text patches. `@nsobid-<build id>` selects the module, `@flag offset_shift <n>` sets the header shift
//   (default 0x100 like IPS... pchtxt files usually say `@flag offset_shift 0x100` themselves), `@enabled` / `@disabled`
//   toggle the following patches, lines `<offset> <hex bytes>` patch, `@stop` ends the file.
//
// Patches are applied right after the module is relocated, before the engine's own instruction rewriting, so patched
// code goes through the same tpidr/svc handling as the game's. --no-exefs-patches skips them.

pub use super::nso::nso_build_id;

fn id_matches(file_id: &str, build_id: &str) -> bool {
    let file_id = file_id.trim().to_ascii_uppercase();
    file_id.len() >= 16 && file_id.len() <= build_id.len() && build_id.starts_with(&file_id)
}

/// One patch: module offset (header already removed) and the bytes to write.
struct Patch {
    offset: usize,
    bytes: Vec<u8>,
}

fn parse_ips(data: &[u8]) -> Option<Vec<Patch>> {
    let mut out = Vec::new();
    for (offset, bytes) in ips_records(data)? {
        // What falls in the NSO header is nothing in memory.
        let skip = 0x100usize.saturating_sub(offset).min(bytes.len());
        if skip < bytes.len() {
            out.push(Patch {
                offset: (offset + skip) - 0x100,
                bytes: bytes[skip..].to_vec(),
            });
        }
    }
    Some(out)
}

/// The records of an IPS ("PATCH" ... "EOF") or IPS32 ("IPS32" ... "EEOF") file: (offset, bytes), RLE records expanded.
/// None: not such a file, or cut short.
pub(crate) fn ips_records(data: &[u8]) -> Option<Vec<(usize, Vec<u8>)>> {
    let (ips32, mut p) = if data.starts_with(b"IPS32") {
        (true, 5)
    } else if data.starts_with(b"PATCH") {
        (false, 5)
    } else {
        return None;
    };
    let mut out = Vec::new();
    loop {
        if ips32 && data.get(p..p + 4) == Some(b"EEOF")
            || !ips32 && data.get(p..p + 3) == Some(b"EOF")
        {
            return Some(out);
        }
        let off_len = if ips32 { 4 } else { 3 };
        let off_bytes = data.get(p..p + off_len)?;
        let offset = off_bytes.iter().fold(0usize, |a, &b| (a << 8) | b as usize);
        p += off_len;
        let size = u16::from_be_bytes([*data.get(p)?, *data.get(p + 1)?]) as usize;
        p += 2;
        let bytes = if size == 0 {
            // RLE record: count, value
            let count = u16::from_be_bytes([*data.get(p)?, *data.get(p + 1)?]) as usize;
            let value = *data.get(p + 2)?;
            p += 3;
            vec![value; count]
        } else {
            let b = data.get(p..p + size)?.to_vec();
            p += size;
            b
        };
        out.push((offset, bytes));
    }
}

/// Patches in a pchtxt file that apply to `build_id`.
fn parse_pchtxt(text: &str, build_id: &str) -> Vec<Patch> {
    let mut out = Vec::new();
    let mut matches = false;
    let mut enabled = true;
    let mut little_endian = false;
    let mut shift: i64 = 0;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if let Some(id) = line.strip_prefix("@nsobid-") {
            matches = id_matches(strip_comment(id).trim(), build_id);
            continue;
        }
        let bare = strip_comment(line).trim();
        match bare {
            "" => continue,
            "@stop" => break,
            "@enabled" => {
                enabled = true;
                continue;
            }
            "@disabled" => {
                enabled = false;
                continue;
            }
            "@little-endian" => {
                little_endian = true;
                continue;
            }
            "@big-endian" => {
                little_endian = false;
                continue;
            }
            _ => {}
        }
        if let Some(rest) = bare.strip_prefix("@flag") {
            let mut it = rest.split_whitespace();
            if it.next() == Some("offset_shift") {
                if let Some(v) = it.next() {
                    shift = i64::from_str_radix(
                        v.trim_start_matches("0x"),
                        if v.starts_with("0x") { 16 } else { 10 },
                    )
                    .unwrap_or(0);
                }
            }
            continue;
        }
        if bare.starts_with('@') || !matches || !enabled {
            continue;
        }
        let Some((off, value)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(off) = i64::from_str_radix(off.trim_start_matches("0x"), 16) else {
            continue;
        };
        let value = value.trim_start();
        let bytes = if let Some(quoted) = value.strip_prefix('"') {
            match quoted_bytes(quoted) {
                Some(b) => b,
                None => {
                    println!("[!] Mods: pchtxt: an unclosed string in '{line}': skipped");
                    continue;
                }
            }
        } else {
            let hex: String = strip_comment(value).chars().filter(|c| !c.is_whitespace()).collect();
            let valid = hex.len() % 2 == 0 && !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
            if !valid {
                println!("[!] Mods: pchtxt: not hex in '{line}': skipped");
                continue;
            }
            let mut b: Vec<u8> = (0..hex.len()).step_by(2).filter_map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect();
            if little_endian {
                b.reverse();
            }
            b
        };
        let offset = off + shift - 0x100;
        if offset >= 0 {
            out.push(Patch {
                offset: offset as usize,
                bytes,
            });
        }
    }
    out
}

/// `line` up to a `//` comment.
fn strip_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or("")
}

/// The bytes of a string whose opening quote has gone, up to its closing quote: no terminator is added.
fn quoted_bytes(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut chars = s.chars();
    let mut buf = [0u8; 4];
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push(b'\n'),
                'r' => out.push(b'\r'),
                't' => out.push(b'\t'),
                '0' => out.push(0),
                other => out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes()),
            },
            _ => out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes()),
        }
    }
    None
}

/// Whether a patch file names only other builds: `name` an .ips file's name, or `pchtxt` its text. A file naming no build
/// says nothing about its version.
pub fn for_other_build(name: &str, pchtxt: Option<&str>, build_ids: &[&str]) -> bool {
    let named: Vec<&str> = match pchtxt {
        Some(text) => text.lines().filter_map(|l| l.trim().strip_prefix("@nsobid-")).map(|id| strip_comment(id).trim()).collect(),
        None => name.rsplit_once('.').map(|(stem, _)| stem).into_iter().filter(|s| s.len() >= 16 && s.chars().all(|c| c.is_ascii_hexdigit())).collect(),
    };
    !named.is_empty() && !named.iter().any(|id| build_ids.iter().any(|b| id_matches(id, b)))
}

/// Says which patch files apply to none of `build_ids`, the modules loaded: a mod for another version of the game does
/// nothing otherwise, and looks like a bug in the mod or in this program. Atmosphere and the emulators skip them too.
pub fn report_other_builds(build_ids: &[&str]) {
    if crate::settings::get().files.no_exefs_patches {
        return;
    }
    for (mod_name, exefs) in crate::horizon::fs::exefs_patch_dirs() {
        let Ok(rd) = std::fs::read_dir(&exefs) else { continue };
        for path in rd.filter_map(|e| e.ok()).map(|e| e.path()) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
            let other = match ext.as_deref() {
                Some("ips") => for_other_build(&name, None, build_ids),
                Some("pchtxt") => for_other_build(&name, Some(&String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default())), build_ids),
                _ => false,
            };
            if other {
                println!("[!] Mods: '{mod_name}' {name} matches no loaded module, so it is probably for another version of the game: not applied");
            }
        }
    }
}

/// Applies every enabled mod's exefs patches for the module with `build_id`, loaded at `base` with `size` bytes of
/// image. `text` is the module's text range (start, len) and `text_prot` its current protection, restored after each
/// write into it. Returns the number of patches applied.
pub unsafe fn apply(
    module_name: &str,
    build_id: &str,
    base: usize,
    size: usize,
    text: (usize, usize),
    text_prot: crate::platform::os::Prot,
) -> usize {
    if crate::settings::get().files.no_exefs_patches {
        return 0;
    }
    let mut applied = 0;
    // Built-in mods' code is in an app's overlay; mods added after the build reach lifted code through live patches.
    let overlay = crate::settings::get().files.guest_overlay.is_some();
    for (mod_name, exefs) in crate::horizon::fs::exefs_patch_dirs() {
        let Ok(rd) = std::fs::read_dir(&exefs) else {
            continue;
        };
        let lifted = overlay && crate::horizon::fs::built_in_mod(&exefs);
        let mut files: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        files.sort();
        for path in files {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let patches = match path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref()
            {
                Some("ips")
                    if id_matches(
                        name.trim_end_matches(".ips").trim_end_matches(".IPS"),
                        build_id,
                    ) =>
                {
                    match std::fs::read(&path).ok().as_deref().and_then(parse_ips) {
                        Some(p) => p,
                        None => {
                            println!(
                                "[!] Mods: '{}' {}: not a valid IPS/IPS32 file",
                                mod_name, name
                            );
                            continue;
                        }
                    }
                }
                // Lossy: comments are often in another encoding, and the patches are ASCII.
                Some("pchtxt") => parse_pchtxt(
                    &String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()),
                    build_id,
                ),
                _ => continue,
            };
            if patches.is_empty() {
                continue;
            }
            let mut n = 0;
            for p in &patches {
                if p.offset + p.bytes.len() > size {
                    println!(
                        "[!] Mods: '{}' {}: patch at {:#x} is outside {}",
                        mod_name,
                        name,
                        p.offset + 0x100,
                        module_name
                    );
                    continue;
                }
                #[cfg(windows)]
                record_mod_code(&mod_name, base + p.offset, &p.bytes, text, text_prot, lifted);
                write_bytes(base + p.offset, &p.bytes, text, text_prot, lifted);
                n += 1;
            }
            println!(
                "[+] Mods: '{}' {}: {} patches applied to {}",
                mod_name, name, n, module_name
            );
            applied += n;
        }
    }
    applied
}

/// Code patched at load that the guest library was not lifted with: an app without mods of its own lifts none, so mods
/// added to the data directory after the build reach lifted code only through live patches (crate::guest::exec::live_patch), which
/// take these ranges once they are enabled. (start, len)
static NOT_LIFTED: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

/// The code ranges patched at load that the guest library does not have (taken once).
#[cfg(windows)]
pub fn take_not_lifted() -> Vec<(usize, usize)> {
    std::mem::take(&mut *NOT_LIFTED.lock().unwrap())
}

/// Whether code was patched at load that the guest library does not have.
#[cfg(windows)]
pub fn any_not_lifted() -> bool {
    !NOT_LIFTED.lock().unwrap().is_empty()
}

/// Per code mod added after the build (its patches reach the game through live patches): the ranges it changed, with the
/// bytes before and after, so the Mods menu can turn it on or off while the game runs. Filled by record_mod_code at
/// load, for enabled mods (apply, before it writes) and disabled ones (record_disabled_mods). Windows only for now (the
/// live-patch thread-stop is Windows); mac-worker can port it.
#[cfg(windows)]
struct ModCodeRange {
    mod_name: String,
    addr: usize,
    original: Vec<u8>,
    patched: Vec<u8>,
    prot: crate::platform::os::Prot,
}
#[cfg(windows)]
static MOD_CODE: std::sync::Mutex<Vec<ModCodeRange>> = std::sync::Mutex::new(Vec::new());

/// Records a code mod's range (addr, the mod's patched bytes, and the bytes in memory now as the original) so the Mods
/// menu can turn it on or off while the game runs, whether or not it is applied at load. Only a range in the module's
/// text that reaches the game through live patches (a mod added after the build, not a built-in lifted one). Reads the
/// original from memory, so for a mod being applied call it before the patch is written. A range already recorded is
/// left as it is.
#[cfg(windows)]
unsafe fn record_mod_code(mod_name: &str, addr: usize, patched: &[u8], text: (usize, usize), text_prot: crate::platform::os::Prot, lifted: bool) {
    let in_text = addr < text.0 + text.1 && addr + patched.len() > text.0;
    if !in_text || lifted || crate::settings::get().files.guest_library.is_none() {
        return;
    }
    let mut code = MOD_CODE.lock().unwrap();
    if code.iter().any(|r| r.mod_name == mod_name && r.addr == addr) {
        return;
    }
    let original = std::slice::from_raw_parts(addr as *const u8, patched.len()).to_vec();
    code.push(ModCodeRange {
        mod_name: mod_name.to_string(),
        addr,
        original,
        patched: patched.to_vec(),
        prot: text_prot,
    });
}

/// Whether mod `name` has code that can be toggled while the game runs (added after the build, reaching lifted code
/// through live patches). Built-in (lifted) mods' code is baked and changes only at the next launch.
#[cfg(windows)]
pub fn mod_has_live_code(name: &str) -> bool {
    MOD_CODE.lock().unwrap().iter().any(|r| r.mod_name == name)
}

/// Whether any code mod's ranges are recorded (enabled or shipped off): the live-patch dispatcher is enabled for them
/// so the Mods menu can turn one on or off while the game runs, even one that is off at launch and without
/// --live-patches. Filled by record_mod_code / record_disabled_mods.
#[cfg(windows)]
pub fn any_recorded_mod_code() -> bool {
    !MOD_CODE.lock().unwrap().is_empty()
}

/// Turns mod `name`'s code patches on (its patched bytes) or off (the bytes from before it) while the game runs, then
/// tells live patches the code changed so the affected functions follow it. Only the ranges record_mod_code recorded
/// (those that reach the game through live patches). On Windows the guest bytes are data the interpreter reads, not
/// running code, so writing them is safe; code_written does the thread-stopped work on the lifted dispatch. Returns
/// whether any range changed.
#[cfg(windows)]
pub unsafe fn set_mod_code_active(name: &str, on: bool) -> bool {
    let ranges = MOD_CODE.lock().unwrap();
    let mut changed = false;
    for r in ranges.iter().filter(|r| r.mod_name == name) {
        let bytes: &[u8] = if on { &r.patched } else { &r.original };
        let page = r.addr & !0x3fff;
        let span = ((r.addr + bytes.len() + 0x3fff) & !0x3fff) - page;
        let _ = crate::platform::os::protect(page, span, crate::platform::os::Prot::ReadWrite);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), r.addr as *mut u8, bytes.len());
        let _ = crate::platform::os::protect(page, span, r.prot);
        crate::platform::os::flush_icache(r.addr, bytes.len());
        crate::guest::exec::live_patch::code_written(r.addr, bytes.len());
        changed = true;
    }
    changed
}

/// Records the code ranges of mods turned off at launch (apply skips them, so it does not record them): their patches
/// are parsed but not written, so the Mods menu can still turn them on while the game runs. Call it after apply for the
/// module with `build_id`. Enabled mods are recorded by apply itself, before it writes each patch.
#[cfg(windows)]
pub unsafe fn record_disabled_mods(build_id: &str, base: usize, size: usize, text: (usize, usize), text_prot: crate::platform::os::Prot) {
    let s = crate::settings::get();
    if s.files.no_exefs_patches || s.files.no_mods || s.files.guest_library.is_none() {
        return;
    }
    let overlay = s.files.guest_overlay.is_some();
    for (mod_name, dir) in crate::horizon::fs::all_mods() {
        if !s.files.disabled_mods.iter().any(|n| n == &mod_name) {
            continue; // enabled mods are recorded by apply
        }
        let exefs = crate::horizon::fs::mod_subdir(&dir, "exefs");
        if overlay && crate::horizon::fs::built_in_mod(&exefs) {
            continue; // built-in mods are baked, not live-toggleable
        }
        let Ok(rd) = std::fs::read_dir(&exefs) else { continue };
        let mut files: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        files.sort();
        for path in files {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let patches = match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
                Some("ips") if id_matches(name.trim_end_matches(".ips").trim_end_matches(".IPS"), build_id) => {
                    match std::fs::read(&path).ok().as_deref().and_then(parse_ips) {
                        Some(p) => p,
                        None => continue,
                    }
                }
                Some("pchtxt") => parse_pchtxt(&String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()), build_id),
                _ => continue,
            };
            for p in &patches {
                if p.offset + p.bytes.len() > size {
                    continue;
                }
                record_mod_code(&mod_name, base + p.offset, &p.bytes, text, text_prot, false);
            }
        }
    }
}

unsafe fn write_bytes(addr: usize, bytes: &[u8], text: (usize, usize), text_prot: crate::platform::os::Prot, lifted: bool) {
    let in_text = addr < text.0 + text.1 && addr + bytes.len() > text.0;
    // A guest library has only the code of the app's built-in mods, in its overlay.
    if in_text && !lifted && crate::settings::get().files.guest_library.is_some() {
        NOT_LIFTED.lock().unwrap().push((addr, bytes.len()));
    }
    let page = addr & !0x3fff;
    let span = ((addr + bytes.len() + 0x3fff) & !0x3fff) - page;
    if in_text {
        let _ = crate::platform::os::protect(page as usize, span, crate::platform::os::Prot::ReadWrite);
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
    if in_text {
        let _ = crate::platform::os::protect(page, span, text_prot);
        crate::platform::os::flush_icache(addr as usize, bytes.len());
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    const ID: &str = "AABBCCDDEEFF00112233445566778899AABBCCDD";

    fn bytes(text: &str) -> Vec<(usize, Vec<u8>)> {
        parse_pchtxt(text, ID).into_iter().map(|p| (p.offset, p.bytes)).collect()
    }

    #[test]
    fn pchtxt_values() {
        let head = "\u{feff}@nsobid-AABBCCDDEEFF0011\n@flag offset_shift 0x100\n";
        assert_eq!(bytes(&format!("{head}00000010 01020304 // note\n")), [(0x10, vec![1, 2, 3, 4])]);
        assert_eq!(bytes(&format!("{head}00000010 01 02\t03\n")), [(0x10, vec![1, 2, 3])]);
        assert_eq!(bytes(&format!("{head}@little-endian\n00000010 01020304\n@big-endian\n00000020 0506\n")), [(0x10, vec![4, 3, 2, 1]), (0x20, vec![5, 6])]);
        assert_eq!(bytes(&format!("{head}00000010 \"a//b\\n\"\n")), [(0x10, b"a//b\n".to_vec())]);
        // Not read as the hex digits a string holds.
        assert_eq!(bytes(&format!("{head}00000010 \"abcd\"\n")), [(0x10, b"abcd".to_vec())]);
        assert!(bytes(&format!("{head}00000010 \"open\n00000020 zz\n00000030 123\n")).is_empty());
    }

    #[test]
    fn patch_files_for_other_builds() {
        let ids = [ID, "1122334455667788000000000000000000000000"];
        assert!(for_other_build("0011223344556677.ips", None, &ids));
        assert!(!for_other_build("AABBCCDDEEFF0011.ips", None, &ids));
        assert!(!for_other_build("aabbccddeeff0011.IPS", None, &ids));
        assert!(!for_other_build("readme.ips", None, &ids));
        assert!(for_other_build("x.pchtxt", Some("@nsobid-0011223344556677\n"), &ids));
        assert!(!for_other_build("x.pchtxt", Some("@nsobid-0011223344556677\n@nsobid-1122334455667788 // 1.1\n"), &ids));
        assert!(!for_other_build("x.pchtxt", Some("00000010 01\n"), &ids));
    }

    #[test]
    fn pchtxt_selection() {
        assert!(bytes("@nsobid-0011223344556677\n@flag offset_shift 0x100\n00000010 01\n").is_empty());
        assert_eq!(bytes("@nsobid-AABBCCDDEEFF0011 // v1.1\n@flag offset_shift 0x100\n@disabled\n00000010 01\n@enabled\n00000020 02\n@stop\n00000030 03\n"), [(0x20, vec![2])]);
    }

    #[test]
    fn ips_record_across_the_header() {
        let mut f = b"PATCH".to_vec();
        f.extend_from_slice(&[0x00, 0x00, 0xFE, 0x00, 0x04, 1, 2, 3, 4]);
        f.extend_from_slice(&[0x00, 0x00, 0x10, 0x00, 0x01, 9]);
        f.extend_from_slice(b"EOF");
        let p = parse_ips(&f).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].offset, p[0].bytes.clone()), (0, vec![3, 4]));
    }
}
