// nn::fs: RomFS and game paths mapped to the dump's files (mods layered over them), and writable save mounts.

use std::ffi::CStr;
use std::fs::File;
use std::os::raw::c_char;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod mods;
#[cfg(nx_runtime)]
pub mod mod_writer;
pub(crate) mod romfs;
pub(crate) mod romfs_patch;
mod dirs;
mod save_journal;
mod storage;
pub(crate) mod posix;
pub use mods::*;
pub(crate) use romfs::*;
pub use dirs::*;
pub use storage::*;

use super::packed_mods::{self, ImageDirEntry, RomfsImage};

/// Reads `buf.len()` bytes at `off`, or up to the end of the file: as nn::fs::ReadFile does. One pread / ReadFile may
/// return fewer bytes than asked without being at the end (a mounted image, a FUSE or WinFsp file system, a large
/// request), and the game's reads without a byte count take the rest of the buffer as file data. Windows also moves the
/// file position, which nothing here uses.
fn read_at(f: &File, buf: &mut [u8], off: u64) -> std::io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(f, &mut buf[done..], off + done as u64);
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], off + done as u64);
        match n {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // The caller retries a buffer fault from the start (ReadFile below).
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

/// pwrite, as `read_at`.
fn write_at(f: &File, buf: &[u8], off: u64) -> std::io::Result<usize> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::write_at(f, buf, off);
    #[cfg(windows)]
    return std::os::windows::fs::FileExt::seek_write(f, buf, off);
}

/// The OS could not write the destination buffer (EFAULT; Windows: ERROR_NOACCESS).
fn is_buffer_fault(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    return e.raw_os_error() == Some(libc::EFAULT);
    #[cfg(windows)]
    return e.raw_os_error() == Some(998);
}

fn romfs_root() -> &'static std::path::Path {
    crate::game::romfs()
}
// Writable save-data mounts ("save:", "data:") are backed by this host directory.

/// Host directory behind the "save:" / "data:" mounts: the game's data directory's save/ unless --save-dir names one.
fn default_save_dir() -> String {
    let dir = crate::profile::data_subdir("save").unwrap_or_else(|| "save".into());
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("[!] save directory {}: {e}", dir.display());
    }
    dir.to_string_lossy().into_owned()
}

fn save_root() -> &'static str {
    static ROOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        if let Some(dir) = &crate::settings::get().files.save_dir {
            return dir.display().to_string();
        }
        default_save_dir()
    })
}

// nn::fs Results (module 2): raw = module | (description << 9).
const RESULT_PATH_NOT_FOUND: i32 = 0x202; // 2002-0001
const RESULT_PATH_ALREADY_EXISTS: i32 = 0x402; // 2002-0002
const RESULT_TARGET_LOCKED: i32 = 2 | (7 << 9); // 2002-0007
const RESULT_DIRECTORY_NOT_EMPTY: i32 = 0x1002; // 2002-0008
const RESULT_TARGET_NOT_FOUND: i32 = 2 | (1002 << 9); // 2002-1002
const RESULT_USABLE_SPACE_NOT_ENOUGH: i32 = 2 | (30 << 9); // 2002-0030
const RESULT_DATA_CORRUPTED: i32 = 2 | (4000 << 9); // 2002-4000
const RESULT_UNEXPECTED: i32 = 2 | (5000 << 9); // 2002-5000

/// Every mount name the game has mounted and not unmounted (nn::fs::IsMounted). The routing tables below are kept
/// separately: a path under a name stays resolvable after an unmount.
static MOUNTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(crate) fn note_mounted(name: &str) {
    let mut m = MOUNTED.lock().unwrap();
    if !m.iter().any(|n| n == name) {
        m.push(name.to_string());
    }
}

/// nn::fs::IsMounted(const char*), from the names the engine's mount calls recorded (the SDK's own mount table is
/// not filled by them). Unity's IL2CPP checks "rom" before opening its metadata.
pub unsafe extern "C" fn is_mounted(name: *const c_char) -> bool {
    if name.is_null() {
        return false;
    }
    let name = CStr::from_ptr(name).to_string_lossy();
    MOUNTED.lock().unwrap().iter().any(|n| *n == name)
}

/// Mount names the guest registered through the writable mount calls (MountSaveData & co). "save"/"data" are
/// always writable; any other name the game mounts (e.g. "prsv") gets its own subdirectory of the save root.
static EXTRA_MOUNTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(crate) unsafe fn register_writable_mount(kind: &str, name: *const c_char) {
    if name.is_null() {
        return;
    }
    let name = std::ffi::CStr::from_ptr(name)
        .to_string_lossy()
        .into_owned();
    println!("[+] HLE: nn::fs::{} name='{}'", kind, name);
    note_mounted(&name);
    if matches!(kind, "MountSaveData" | "MountDeviceSaveData" | "MountCacheStorage") {
        open_journal(&name);
    }
    if name != "save" && name != "data" {
        // A mounted storage's root exists on the console: TotK creates savc:/icon at mount time and saves its icons
        // there.
        let root = Path::new(save_root()).join(format!("mount_{}", name));
        if let Err(e) = std::fs::create_dir_all(&root) {
            println!(
                "[!] HLE: nn::fs::{}: cannot create the mount root {}: {}",
                kind,
                root.display(),
                e
            );
        }
        let mut mounts = EXTRA_MOUNTS.lock().unwrap();
        if !mounts.contains(&name) {
            mounts.push(name);
        }
    }
}

/// The journals of the mounts whose changes last only once they are committed, by mount name.
static JOURNALS: Mutex<std::collections::BTreeMap<String, save_journal::Journal>> = Mutex::new(std::collections::BTreeMap::new());

/// The name a mount's journal goes by: "save:" and "data:" are one folder and have one.
fn journal_of(mount: &str) -> &str {
    if mount == "data" {
        "save"
    } else {
        mount
    }
}

/// An unmount drops what the game did not commit, unless the folder is still mounted by its other name.
fn discard_uncommitted(name: &str) {
    if MOUNTED.lock().unwrap().iter().any(|m| journal_of(m) == journal_of(name)) {
        return;
    }
    match JOURNALS.lock().unwrap().get_mut(journal_of(name)).map(|j| j.discard()) {
        Some(Ok(n)) if n > 0 => println!("[+] Save data '{name}': unmounted with {n} changes not committed, taken back"),
        Some(Err(e)) => println!("[!] Save data '{name}': its changes that are not committed cannot be taken back: {e}"),
        _ => {}
    }
}

/// Starts the journal of a mount, putting back what an earlier run changed and never committed. A mount that has one keeps it.
fn open_journal(name: &str) {
    let name = journal_of(name);
    let mut journals = JOURNALS.lock().unwrap();
    if journals.contains_key(name) {
        return;
    }
    match save_journal::Journal::open(Path::new(save_root()), name) {
        Ok((journal, back)) => {
            if back > 0 {
                println!("[+] Save data '{name}': {back} changes the last run did not commit were taken back");
            }
            journals.insert(name.to_string(), journal);
        }
        Err(e) => println!("[!] Save data '{name}': no journal ({e}); its changes last at once"),
    }
}

/// To be called before a call changes what is at `host`, the file of the guest path `guest`: the Result to give the game if what
/// is there cannot be kept.
fn before_change(guest: &str, host: &Path) -> Result<(), i32> {
    let mount = guest.trim_start_matches('/').split(':').next().unwrap_or("");
    let mut journals = JOURNALS.lock().unwrap();
    let Some(journal) = journals.get_mut(journal_of(mount)) else { return Ok(()) };
    journal.before_change(host).map_err(|e| {
        println!("[!] Save data: '{guest}' cannot be kept before a change: {e}");
        errno_to_result(&e)
    })
}

/// Whether the entry `name` of the host folder `dir` is another mount's folder: the "save:" / "data:" mounts are the save
/// folder itself, which has the folders of the others (register_writable_mount) and of the journals. They are no files of the game's there.
fn is_other_mount(save_root: &Path, dir: &Path, name: &str) -> bool {
    (name.starts_with("mount_") || name == save_journal::FOLDER) && dir.components().eq(save_root.components())
}

/// Read-only mounts of host directories (system data): mount name -> directory.
static READ_ONLY_MOUNTS: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// Splits "<mount>:/rest" into (directory, rest) for a read-only mount.
fn read_only_mount_of(guest_path: &str) -> Option<(PathBuf, String)> {
    let p = guest_path.trim_start_matches('/');
    let (name, rest) = p.split_once(':')?;
    READ_ONLY_MOUNTS
        .lock()
        .unwrap()
        .iter()
        .find(|(m, _)| m == name)
        .map(|(_, dir)| (dir.clone(), rest.to_string()))
}

/// Splits "<extra mount>:/rest" into (mount name, rest) when the mount was registered as writable.
fn extra_mount_of(guest_path: &str) -> Option<(String, String)> {
    let p = guest_path.trim_start_matches('/');
    let (name, rest) = p.split_once(':')?;
    EXTRA_MOUNTS
        .lock()
        .unwrap()
        .iter()
        .any(|m| m == name)
        .then(|| (name.to_string(), rest.to_string()))
}

fn is_save_path(guest_path: &str) -> bool {
    let p = guest_path.trim_start_matches('/');
    p.starts_with("save:")
        || p.starts_with("data:")
        || p.starts_with("sd:")
        || extra_mount_of(guest_path).is_some()
}

/// The Result of a host file error. PathNotFound only where the path is not there: a game takes it as leave to create the
/// file anew.
fn errno_to_result(err: &std::io::Error) -> i32 {
    // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION: another program has the file open.
    #[cfg(windows)]
    if matches!(err.raw_os_error(), Some(32 | 33)) {
        return RESULT_TARGET_LOCKED;
    }
    match err.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => RESULT_PATH_NOT_FOUND,
        std::io::ErrorKind::AlreadyExists => RESULT_PATH_ALREADY_EXISTS,
        std::io::ErrorKind::DirectoryNotEmpty => RESULT_DIRECTORY_NOT_EMPTY,
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded | std::io::ErrorKind::FileTooLarge => RESULT_USABLE_SPACE_NOT_ENOUGH,
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ResourceBusy | std::io::ErrorKind::ReadOnlyFilesystem => RESULT_TARGET_LOCKED,
        _ => RESULT_UNEXPECTED,
    }
}

enum FileData {
    Fd(File),
    Buf(Vec<u8>),
}

struct OpenFile {
    data: FileData,
    #[allow(dead_code)]
    path: String,
    size: i64,
    /// Where it starts in `data`'s file: non-zero for a file inside a mod's romfs.bin (opened read-only, so writes fail).
    base: u64,
    /// The OpenMode the game passed (GetFileOpenMode).
    mode: i32,
}

/// before_change for an open file. Not under OPEN_FILES: keeping a file waits on the disk, and every other file call of the
/// game would wait with it.
fn before_change_of(handle: u64) -> Result<(), i32> {
    let path = match OPEN_FILES.lock().unwrap().get(handle.wrapping_sub(1) as usize) {
        Some(Some(f)) if is_save_path(&f.path) => f.path.clone(),
        _ => return Ok(()),
    };
    resolve_path(&path).map_or(Ok(()), |host| before_change(&path, &host))
}

static OPEN_FILES: Mutex<Vec<Option<OpenFile>>> = Mutex::new(Vec::new());

#[no_mangle]
pub unsafe extern "C" fn query_mount_rom_cache_size(out_size: *mut usize) -> i32 {
    if !out_size.is_null() {
        *out_size = 0;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn mount_rom(
    name: *const c_char,
    _cache_buf: *mut (),
    _cache_size: usize,
) -> i32 {
    let name_str = if !name.is_null() {
        CStr::from_ptr(name).to_string_lossy().into_owned()
    } else {
        "unknown".to_string()
    };
    {
        let mut mounts = ROM_MOUNTS.lock().unwrap();
        if !mounts.contains(&name_str) {
            mounts.push(name_str.clone());
        }
    }
    note_mounted(&name_str);
    println!(
        "[+] HLE: nn::fs::MountRom('{}') -> mapped to '{}'",
        name_str,
        romfs_root().display()
    );
    0
}

#[no_mangle]
pub unsafe extern "C" fn open_file(
    out_handle: *mut u64,
    path: *const c_char,
    mode: i32,
) -> i32 {
    if path.is_null() || out_handle.is_null() {
        return RESULT_PATH_NOT_FOUND;
    }
    let path_str = CStr::from_ptr(path).to_string_lossy();
    let host_path = match resolve_path(&path_str) {
        Some(p) => p,
        None => {
            eprintln!(
                "[-] HLE: nn::fs::OpenFile failed to resolve path: '{}'",
                path_str
            );
            return RESULT_PATH_NOT_FOUND;
        }
    };

    if is_save_path(&path_str) {
        // Save data is plain host files: no .zs fallback, writable when OpenMode_Write (2) is set.
        // A directory is not a file (Unix would open it, Windows would not): PathNotFound either way.
        if host_path.is_dir() {
            return RESULT_PATH_NOT_FOUND;
        }
        let f = match std::fs::OpenOptions::new().read(true).write(mode & 2 != 0).open(&host_path) {
            Ok(f) => f,
            Err(err) => {
                log_fs_miss(
                    "OpenFile(save)",
                    &path_str,
                    &format!("mode={} -> {}", mode, err),
                );
                return errno_to_result(&err);
            }
        };
        let size = f.metadata().map_or(0, |m| m.len() as i64);
        let mut files = OPEN_FILES.lock().unwrap();
        files.push(Some(OpenFile {
            data: FileData::Fd(f),
            path: path_str.to_string(),
            size,
            base: 0,
            mode,
        }));
        *out_handle = files.len() as u64;
        println!(
            "[+] HLE: nn::fs::OpenFile (save) handle={} '{}' mode={} ({} bytes)",
            files.len(),
            path_str,
            mode,
            size
        );
        return 0;
    }

    match image_entry(&path_str) {
        // A directory is not a file: PathNotFound, as below.
        Some(ImageEntry::Dir) => return RESULT_PATH_NOT_FOUND,
        Some(ImageEntry::File(image, off, size, zs)) => return open_image_file(out_handle, &path_str, image, off, size, zs, mode),
        None => {}
    }

    // The bare path first, then the .zs compressed variant (TotK's RomFS stores its files with an extra .zs suffix).
    let candidates = [
        host_path.clone(),
        host_path.with_extension(
            host_path
                .extension()
                .map(|e| format!("{}.zs", e.to_string_lossy()))
                .unwrap_or_else(|| "zs".to_string()),
        ),
    ];

    // Checked before opening: Windows cannot open a directory as a file at all.
    if host_path.is_dir() {
        println!(
            "[-] HLE: nn::fs::OpenFile rejected directory: '{}' -> PathNotFound",
            path_str
        );
        return RESULT_PATH_NOT_FOUND;
    }

    let mut opened = Err(std::io::ErrorKind::NotFound.into());
    let mut chosen_path = host_path.clone();
    for candidate in &candidates {
        opened = File::open(candidate);
        if opened.is_ok() {
            chosen_path = candidate.clone();
            break;
        }
    }
    let f = match opened {
        Ok(f) => f,
        Err(err) => {
            println!(
                "[-] HLE: nn::fs::OpenFile NOT FOUND: '{}' -> '{}' ({err})",
                path_str,
                host_path.display()
            );
            return RESULT_PATH_NOT_FOUND; // PathNotFound Result
        }
    };
    if crate::coverage::on() {
        crate::coverage::note(crate::coverage::Kind::File, &path_str);
    }

    // Decompress only when we did a transparent fallback: the game requested a
    // plain file but on disk it only exists as a .zs archive.  If the game
    // explicitly asked for the .zs file it will decompress it itself via its
    // built-in Zstandard decompressor.
    let used_zs_fallback =
        chosen_path != candidates[0] && chosen_path.extension().map(|e| e == "zs").unwrap_or(false);

    let (file_data, size) = if used_zs_fallback {
        let mut decompressed = Vec::new();
        match zstd::stream::copy_decode(f, &mut decompressed) {
            Ok(_) => {
                let sz = decompressed.len() as i64;
                println!(
                    "[+] HLE: nn::fs::OpenFile (zstd) '{}' -> '{}' (decompressed {} bytes)",
                    path_str,
                    chosen_path.display(),
                    sz
                );
                (FileData::Buf(decompressed), sz)
            }
            Err(e) => {
                eprintln!(
                    "[-] HLE: nn::fs::OpenFile zstd decode failed for '{}': {e}",
                    chosen_path.display()
                );
                return RESULT_DATA_CORRUPTED;
            }
        }
    } else {
        let sz = f.metadata().map_or(0, |m| m.len() as i64);
        (FileData::Fd(f), sz)
    };

    let mut files = OPEN_FILES.lock().unwrap();
    let handle_idx = files.len();
    files.push(Some(OpenFile {
        data: file_data,
        path: path_str.to_string(),
        size,
        base: 0,
        mode,
    }));

    let handle_id = (handle_idx + 1) as u64;
    *out_handle = handle_id;
    println!(
        "[+] HLE: nn::fs::OpenFile handle={} path='{}' -> '{}' ({} bytes)",
        handle_id,
        path_str,
        chosen_path.display(),
        size
    );
    0
}

/// OpenFile of a file in a mod's romfs.bin, with its fallback: a path that found only `<path>.zs` reads decompressed.
unsafe fn open_image_file(out_handle: *mut u64, path: &str, image: &RomfsImage, off: u64, size: u64, zs: bool, mode: i32) -> i32 {
    let opened = File::open(&image.path).and_then(|mut f| {
        if !zs {
            return Ok((FileData::Fd(f), size, off));
        }
        use std::io::{Read, Seek};
        f.seek(std::io::SeekFrom::Start(off))?;
        let mut out = Vec::new();
        zstd::stream::copy_decode(f.take(size), &mut out)?;
        let n = out.len() as u64;
        Ok((FileData::Buf(out), n, 0))
    });
    let (data, size, base) = match opened {
        Ok(o) => o,
        Err(e) => {
            println!("[-] HLE: nn::fs::OpenFile '{path}' in {}: {e}", image.path.display());
            return RESULT_PATH_NOT_FOUND;
        }
    };
    let mut files = OPEN_FILES.lock().unwrap();
    files.push(Some(OpenFile { data, path: path.to_string(), size: size as i64, base, mode }));
    *out_handle = files.len() as u64;
    println!("[+] HLE: nn::fs::OpenFile handle={} path='{path}' -> {}+{off:#x} ({size} bytes)", files.len(), image.path.display());
    0
}

#[no_mangle]
pub unsafe extern "C" fn get_file_size(out_size: *mut i64, handle: u64) -> i32 {
    if handle == 0 || out_size.is_null() {
        return RESULT_PATH_NOT_FOUND;
    }
    let idx = (handle - 1) as usize;
    let files = OPEN_FILES.lock().unwrap();
    if let Some(Some(entry)) = files.get(idx) {
        *out_size = entry.size;
        0
    } else {
        eprintln!("[-] HLE: nn::fs::GetFileSize invalid handle {}", handle);
        RESULT_PATH_NOT_FOUND
    }
}

/// nn::fs::GetFileOpenMode(FileHandle) -> int: the OpenMode the file was opened with.
pub unsafe extern "C" fn get_file_open_mode(handle: u64) -> i32 {
    let files = OPEN_FILES.lock().unwrap();
    match handle.checked_sub(1).and_then(|i| files.get(i as usize)) {
        Some(Some(entry)) => entry.mode,
        _ => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn read_file(
    out_bytes_read: *mut usize,
    handle: u64,
    offset: i64,
    buffer: *mut u8,
    size: usize,
    _read_option: *const (),
) -> i32 {
    if handle == 0 || buffer.is_null() {
        return RESULT_PATH_NOT_FOUND;
    }
    let idx = (handle - 1) as usize;
    let files = OPEN_FILES.lock().unwrap();
    if let Some(Some(entry)) = files.get(idx) {
        let bytes_read = match &entry.data {
            FileData::Fd(f) => {
                // The kernel cannot write write-tracked (read-only) pages: unprotect them first, and retry if the
                // executor re-protected them in between (a buffer fault).
                // A file inside a romfs.bin ends at its size, not the image's end.
                let size = if entry.base != 0 { size.min((entry.size - offset).max(0) as usize) } else { size };
                crate::platform::os::ensure_committed(buffer as usize, size);
                let dst = std::slice::from_raw_parts_mut(buffer, size);
                let mut n = Err(std::io::ErrorKind::Other.into());
                for _ in 0..4 {
                    crate::guest::dirty_track::before_host_write(buffer as usize, size);
                    n = read_at(f, dst, entry.base + offset as u64);
                    if !n.as_ref().is_err_and(is_buffer_fault) {
                        break;
                    }
                }
                match n {
                    Ok(n) => n,
                    Err(err) => {
                        eprintln!(
                            "[-] HLE: nn::fs::ReadFile error reading handle {}: {err}",
                            handle
                        );
                        return RESULT_PATH_NOT_FOUND;
                    }
                }
            }
            FileData::Buf(buf) => {
                let off = offset as usize;
                if off >= buf.len() {
                    0
                } else {
                    let available = buf.len() - off;
                    let n = size.min(available);
                    std::ptr::copy_nonoverlapping(buf.as_ptr().add(off), buffer, n);
                    n
                }
            }
        };
        if !out_bytes_read.is_null() {
            *out_bytes_read = bytes_read;
        }
        romfs_patch::patch_read(&entry.path, offset as u64, std::slice::from_raw_parts_mut(buffer, bytes_read));
        println!(
            "[+] HLE: nn::fs::ReadFile handle={} '{}' off={} sz={} -> read={} buf={:p}",
            handle, entry.path, offset, size, bytes_read, buffer
        );
        0
    } else {
        eprintln!("[-] HLE: nn::fs::ReadFile invalid handle {}", handle);
        RESULT_PATH_NOT_FOUND
    }
}

#[no_mangle]
pub unsafe extern "C" fn read_file_no_option(
    out_bytes_read: *mut usize,
    handle: u64,
    offset: i64,
    buffer: *mut u8,
    size: usize,
) -> i32 {
    read_file(
        out_bytes_read,
        handle,
        offset,
        buffer,
        size,
        std::ptr::null(),
    )
}

#[no_mangle]
pub unsafe extern "C" fn read_file_simple(
    handle: u64,
    offset: i64,
    buffer: *mut u8,
    size: usize,
) -> i32 {
    read_file(
        std::ptr::null_mut(),
        handle,
        offset,
        buffer,
        size,
        std::ptr::null(),
    )
}

/// nn::fs::ReadFile(FileHandle, long, void*, size_t, const ReadOption&): read_file_simple with read options (none
/// changes what a read returns).
pub unsafe extern "C" fn read_file_simple_option(
    handle: u64,
    offset: i64,
    buffer: *mut u8,
    size: usize,
    option: *const (),
) -> i32 {
    read_file(std::ptr::null_mut(), handle, offset, buffer, size, option)
}

#[no_mangle]
pub unsafe extern "C" fn close_file(handle: u64) {
    if handle == 0 {
        return;
    }
    let idx = (handle - 1) as usize;
    let mut files = OPEN_FILES.lock().unwrap();
    if let Some(slot) = files.get_mut(idx) {
        // Dropping the entry closes its file.
        slot.take();
    }
}

/// Logs a failed filesystem lookup once per (operation, path), then every 5000th repeat, so a thread that polls for a
/// file that never appears is visible without flooding the log.
fn log_fs_miss(op: &str, path: &str, detail: &str) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashMap<(String, String), u64>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap();
    let n = seen.entry((op.to_string(), path.to_string())).or_insert(0);
    *n += 1;
    if *n == 1 || *n % 5000 == 0 {
        println!("[fs-miss] {} '{}' {} (x{})", op, path, detail, n);
    }
}

#[no_mangle]
pub unsafe extern "C" fn get_entry_type(out_type: *mut i32, path: *const c_char) -> i32 {
    if path.is_null() || out_type.is_null() {
        return RESULT_PATH_NOT_FOUND;
    }
    let path_str = CStr::from_ptr(path).to_string_lossy();
    match image_entry(&path_str) {
        Some(ImageEntry::Dir) => {
            *out_type = 0;
            return 0;
        }
        Some(ImageEntry::File(..)) => {
            *out_type = 1;
            return 0;
        }
        None => {}
    }
    let host_path = match resolve_path(&path_str) {
        Some(p) => p,
        None => return RESULT_PATH_NOT_FOUND,
    };

    // As OpenFile: a file may be stored with an extra .zs suffix.
    let zs = PathBuf::from(format!("{}.zs", host_path.display()));
    let Ok(meta) = std::fs::metadata(&host_path).or_else(|_| std::fs::metadata(&zs)) else {
        log_fs_miss(
            "GetEntryType",
            &path_str,
            &format!("-> host '{}'", host_path.display()),
        );
        return RESULT_PATH_NOT_FOUND;
    };

    // nn::fs::DirectoryEntryType: Directory = 0, File = 1 (TotK's album code retries CreateFile forever on a save file
    // that does not read as a file).
    *out_type = if meta.is_dir() { 0 } else { 1 };
    0
}

#[no_mangle]
pub unsafe extern "C" fn commit(name: *const c_char) -> i32 {
    if name.is_null() {
        return 0;
    }
    let name = CStr::from_ptr(name).to_string_lossy();
    match JOURNALS.lock().unwrap().get_mut(journal_of(&name)).map(|j| j.commit()) {
        Some(Err(e)) => {
            println!("[!] Save data '{name}': commit: {e}");
            errno_to_result(&e)
        }
        _ => 0,
    }
}

/// nn::fs::Commit(const char* const* names, int count): commits several mounts together; each is committed as
/// `commit` does.
pub unsafe extern "C" fn commit_many(names: *const *const c_char, count: i32) -> i32 {
    for i in 0..count.max(0) as usize {
        let r = commit(*names.add(i));
        if r != 0 {
            return r;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn unmount(name: *const c_char) -> i32 {
    if !name.is_null() {
        let name = CStr::from_ptr(name).to_string_lossy();
        MOUNTED.lock().unwrap().retain(|n| *n != name);
        discard_uncommitted(&name);
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn write_file(
    handle: u64,
    offset: i64,
    buffer: *const u8,
    size: usize,
    _option: *const (),
) -> i32 {
    if handle == 0 || (buffer.is_null() && size != 0) {
        return RESULT_PATH_NOT_FOUND;
    }
    if let Err(r) = before_change_of(handle) {
        return r;
    }
    let mut files = OPEN_FILES.lock().unwrap();
    match files.get_mut((handle - 1) as usize) {
        Some(Some(entry)) => match &entry.data {
            FileData::Fd(f) => {
                crate::platform::os::ensure_committed(buffer as usize, size);
                let src = if size == 0 { &[][..] } else { std::slice::from_raw_parts(buffer, size) };
                match write_at(f, src, offset as u64) {
                    Ok(n) if n == size => {}
                    r => {
                        eprintln!("[-] HLE: nn::fs::WriteFile short/failed write on handle {handle}: {r:?}");
                        // A short write leaves no space for the rest.
                        return r.map_or_else(|e| errno_to_result(&e), |_| RESULT_USABLE_SPACE_NOT_ENOUGH);
                    }
                }
                entry.size = entry.size.max(offset + size as i64);
                0
            }
            FileData::Buf(_) => RESULT_PATH_NOT_FOUND,
        },
        _ => RESULT_PATH_NOT_FOUND,
    }
}

#[no_mangle]
pub unsafe extern "C" fn flush_file(handle: u64) -> i32 {
    // Synced through a second handle to the same file, outside OPEN_FILES: a sync waits on the disk (tens of
    // milliseconds), and under the lock every other file call of the game would wait with it.
    let file = {
        let files = OPEN_FILES.lock().unwrap();
        match files.get((handle.wrapping_sub(1)) as usize) {
            Some(Some(OpenFile { data: FileData::Fd(f), .. })) => f.try_clone().ok(),
            _ => None,
        }
    };
    match file.map(|f| f.sync_all()) {
        Some(Err(e)) => {
            eprintln!("[-] HLE: nn::fs::FlushFile on handle {handle}: {e}");
            errno_to_result(&e)
        }
        _ => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn set_file_size(handle: u64, size: i64) -> i32 {
    if let Err(r) = before_change_of(handle) {
        return r;
    }
    let mut files = OPEN_FILES.lock().unwrap();
    match files.get_mut((handle.wrapping_sub(1)) as usize) {
        Some(Some(entry)) => match &entry.data {
            FileData::Fd(f) => {
                if let Err(e) = f.set_len(size as u64) {
                    return errno_to_result(&e);
                }
                entry.size = size;
                0
            }
            FileData::Buf(_) => RESULT_PATH_NOT_FOUND,
        },
        _ => RESULT_PATH_NOT_FOUND,
    }
}

#[no_mangle]
pub(crate) unsafe extern "C" fn set_priority_on_current_thread(_prio: i32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_mounts_are_no_entries_of_the_save_mount() {
        let root = Path::new("/saves/game");
        assert!(is_other_mount(root, Path::new("/saves/game/"), "mount_sd"));
        assert!(!is_other_mount(root, Path::new("/saves/game"), "slot_00"));
        assert!(!is_other_mount(root, Path::new("/saves/game/slot_00"), "mount_sd"));
    }

    /// A file that is there but cannot be opened is locked, not missing.
    #[cfg(unix)]
    #[test]
    fn a_file_without_permission_is_not_missing() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("nxport_fs_locked_{}", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0)).unwrap();
        let locked = std::fs::File::open(&path).map(|_| 0).unwrap_or_else(|e| errno_to_result(&e));
        std::fs::remove_file(&path).unwrap();
        let missing = std::fs::File::open(&path).map(|_| 0).unwrap_or_else(|e| errno_to_result(&e));
        assert_eq!((locked, missing), (RESULT_TARGET_LOCKED, RESULT_PATH_NOT_FOUND));
    }
}
