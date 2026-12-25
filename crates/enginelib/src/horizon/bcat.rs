// nn::bcat as the game calls it: the delivery cache (data distribution). Its storage is files.bcat_dir, by default
// the game's data directory's bcat/, in the console's storage layout: one folder per delivery directory, the files in
// <dir>/files/, their metadata in <dir>/files.meta (name, id, size and digest per file). Without that folder the cache
// is empty and sync requests fail as on a console that never went online. Nothing is downloaded: a sync request
// completes at once with what the folder holds.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

// Result codes use module 122 (result = module | description << 9).
pub(crate) const BCAT_NOT_FOUND: u32 = 122 | (2 << 9);
pub(crate) const BCAT_ALREADY_OPENED: u32 = 122 | (6 << 9);
pub(crate) const BCAT_NOT_OPENED: u32 = 122 | (7 << 9);
pub(crate) const BCAT_INTERNET_REQUEST_NOT_ACCEPTED: u32 = 122 | (8 << 9);
pub(crate) const BCAT_INVALID_ARGUMENT: u32 = 122 | (1 << 9);

const NAME_LEN: usize = 32;
/// DeliveryCacheDirectoryEntry: file name (32 bytes), size (i64), digest (16 bytes).
const DIRECTORY_ENTRY_SIZE: usize = 0x38;
/// files.meta: a u32 header (1), then one 0x80-byte entry per file: name (32), id (u64), size (i64), digest (16).
const META_ENTRY_SIZE: usize = 0x80;
const PROGRESS_DONE: i32 = 9;

fn storage() -> Option<PathBuf> {
    let set = crate::settings::try_get().and_then(|s| s.files.bcat_dir.clone());
    let dir = set.or_else(|| crate::profile::data_subdir("bcat"))?;
    dir.is_dir().then_some(dir)
}

/// A delivery directory name: letters, digits, '_' and '-'.
fn valid_directory_name(s: &str) -> bool {
    !s.is_empty() && s.len() < NAME_LEN && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// A delivery file name: letters, digits, '_' and '.', not ending in '.'.
fn valid_file_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() < NAME_LEN
        && !s.ends_with('.')
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
}

unsafe fn guest_str(p: *const u8) -> Option<String> {
    if p.is_null() {
        return None;
    }
    crate::guest::memory::read_cstr(p as u64, NAME_LEN * 2 + 2)
}

struct MetaEntry {
    name: String,
    size: i64,
    digest: [u8; 16],
}

/// The entries of <dir>/files.meta, in its order; None without one.
fn read_meta(dir: &std::path::Path) -> Option<Vec<MetaEntry>> {
    let data = std::fs::read(dir.join("files.meta")).ok()?;
    if data.len() < 4 || u32::from_le_bytes(data[0..4].try_into().ok()?) != 1 {
        return None;
    }
    Some(
        data[4..]
            .chunks_exact(META_ENTRY_SIZE)
            .filter_map(|e| {
                let end = e[..NAME_LEN].iter().position(|&c| c == 0).unwrap_or(NAME_LEN);
                let name = std::str::from_utf8(&e[..end]).ok()?.to_string();
                Some(MetaEntry {
                    name,
                    size: i64::from_le_bytes(e[0x28..0x30].try_into().ok()?),
                    digest: e[0x30..0x40].try_into().ok()?,
                })
            })
            .collect(),
    )
}

/// The files of one delivery directory: from files.meta when present (its order and digests, sizes from the files),
/// else the files in <dir>/files with zero digests.
fn directory_entries(dir_name: &str) -> Option<Vec<MetaEntry>> {
    let dir = storage()?.join(dir_name);
    let files = dir.join("files");
    if !files.is_dir() {
        return None;
    }
    let size_of = |name: &str| std::fs::metadata(files.join(name)).ok().filter(|m| m.is_file()).map(|m| m.len() as i64);
    if let Some(meta) = read_meta(&dir) {
        return Some(
            meta.into_iter()
                .filter_map(|mut e| {
                    e.size = size_of(&e.name)?;
                    Some(e)
                })
                .collect(),
        );
    }
    let mut names: Vec<String> = std::fs::read_dir(&files)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| valid_file_name(n))
        .collect();
    names.sort();
    Some(names.into_iter().filter_map(|n| Some(MetaEntry { size: size_of(&n)?, name: n, digest: [0; 16] })).collect())
}

enum Handle {
    File { file: std::fs::File, size: i64 },
    Directory { entries: Vec<MetaEntry> },
}

/// Open files and directories by handle number; the guest object's handle pointer holds the number.
struct Handles {
    next: u64,
    open: HashMap<u64, Handle>,
}

static HANDLES: LazyLock<Mutex<Handles>> = LazyLock::new(|| Mutex::new(Handles { next: 1, open: HashMap::new() }));

/// Sync requests by progress object: status, result and the bytes the synced directories hold.
static PROGRESS: Mutex<Option<HashMap<u64, (i32, u32, i64)>>> = Mutex::new(None);

unsafe fn handle_of(this: *const u8) -> u64 {
    if this.is_null() {
        0
    } else {
        (this as *const u64).read()
    }
}

unsafe fn set_handle(this: *mut u8, h: u64) {
    if !this.is_null() {
        (this as *mut u64).write(h);
    }
}

unsafe fn open(this: *mut u8, handle: Handle) -> u32 {
    if handle_of(this) != 0 {
        return BCAT_ALREADY_OPENED;
    }
    let mut hs = HANDLES.lock().unwrap();
    let h = hs.next;
    hs.next += 1;
    hs.open.insert(h, handle);
    set_handle(this, h);
    0
}

pub(crate) unsafe extern "C" fn initialize() {}

pub(crate) unsafe extern "C" fn mount_delivery_cache_storage() -> u32 {
    0
}

pub(crate) unsafe extern "C" fn unmount_delivery_cache_storage() {}

pub(crate) unsafe extern "C" fn enumerate_delivery_cache_directory(out_count: *mut i32, names: *mut u8, count: i32) -> u32 {
    let mut dirs: Vec<String> = storage()
        .and_then(|root| std::fs::read_dir(root).ok())
        .map(|it| {
            it.filter_map(|e| {
                let e = e.ok()?;
                e.path().join("files").is_dir().then_some(())?;
                e.file_name().into_string().ok()
            })
            .filter(|n| valid_directory_name(n))
            .collect()
        })
        .unwrap_or_default();
    dirs.sort();
    let n = dirs.len().min(count.max(0) as usize);
    for (i, d) in dirs.iter().take(n).enumerate() {
        let out = names.add(i * NAME_LEN);
        std::ptr::write_bytes(out, 0, NAME_LEN);
        std::ptr::copy_nonoverlapping(d.as_ptr(), out, d.len());
    }
    if !out_count.is_null() {
        *out_count = n as i32;
    }
    0
}

/// nn::bcat::RequestSyncDeliveryCache(progress[, directory]): completes at once with the folder's content.
unsafe fn request_sync(progress: *mut u8, dir: Option<String>) -> u32 {
    let Some(root) = storage() else {
        return BCAT_INTERNET_REQUEST_NOT_ACCEPTED;
    };
    let dirs: Vec<String> = match dir {
        Some(d) => {
            if !valid_directory_name(&d) {
                return BCAT_INVALID_ARGUMENT;
            }
            vec![d]
        }
        None => std::fs::read_dir(&root)
            .map(|it| it.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
            .unwrap_or_default(),
    };
    let total: i64 = dirs.iter().filter_map(|d| directory_entries(d)).flatten().map(|e| e.size).sum();
    PROGRESS.lock().unwrap().get_or_insert_with(HashMap::new).insert(progress as u64, (PROGRESS_DONE, 0, total));
    0
}

pub(crate) unsafe extern "C" fn request_sync_delivery_cache(progress: *mut u8) -> u32 {
    request_sync(progress, None)
}

pub(crate) unsafe extern "C" fn request_sync_delivery_cache_directory(progress: *mut u8, dir: *const u8) -> u32 {
    match guest_str(dir) {
        Some(d) => request_sync(progress, Some(d)),
        None => BCAT_INVALID_ARGUMENT,
    }
}

fn progress(this: *const u8) -> Option<(i32, u32, i64)> {
    PROGRESS.lock().unwrap().as_ref()?.get(&(this as u64)).copied()
}

pub(crate) unsafe extern "C" fn progress_update(_this: *mut u8) {}

pub(crate) unsafe extern "C" fn progress_get_status(this: *const u8) -> i32 {
    // A progress no request was made with reports done, with the no-Internet result.
    progress(this).map_or(PROGRESS_DONE, |p| p.0)
}

pub(crate) unsafe extern "C" fn progress_get_result(this: *const u8) -> u32 {
    progress(this).map_or(BCAT_INTERNET_REQUEST_NOT_ACCEPTED, |p| p.1)
}

pub(crate) unsafe extern "C" fn progress_get_whole_downloaded(this: *const u8) -> i64 {
    progress(this).map_or(0, |p| p.2)
}

pub(crate) unsafe extern "C" fn construct(this: *mut u8) {
    set_handle(this, 0);
}

/// nn::bcat::DeliveryCacheFile::Open("<directory>/<file>").
pub(crate) unsafe extern "C" fn file_open(this: *mut u8, path: *const u8) -> u32 {
    let Some(path) = guest_str(path) else {
        return BCAT_INVALID_ARGUMENT;
    };
    let Some((dir, name)) = path.split_once('/') else {
        return BCAT_INVALID_ARGUMENT;
    };
    if !valid_directory_name(dir) || !valid_file_name(name) {
        return BCAT_INVALID_ARGUMENT;
    }
    let Some(root) = storage() else {
        return BCAT_NOT_FOUND;
    };
    let Ok(file) = std::fs::File::open(root.join(dir).join("files").join(name)) else {
        return BCAT_NOT_FOUND;
    };
    let size = file.metadata().map(|m| m.len() as i64).unwrap_or(0);
    open(this, Handle::File { file, size })
}

pub(crate) unsafe extern "C" fn file_read(this: *mut u8, out_size: *mut usize, offset: i64, buf: *mut u8, size: usize) -> u32 {
    if !out_size.is_null() {
        *out_size = 0;
    }
    let mut hs = HANDLES.lock().unwrap();
    let Some(Handle::File { file, size: total }) = hs.open.get_mut(&handle_of(this)) else {
        return BCAT_NOT_OPENED;
    };
    if offset < 0 || (buf.is_null() && size != 0) {
        return BCAT_INVALID_ARGUMENT;
    }
    let want = size.min((*total - offset).max(0) as usize);
    let dst = std::slice::from_raw_parts_mut(buf, want);
    let mut got = 0;
    if file.seek(SeekFrom::Start(offset as u64)).is_ok() {
        while got < want {
            match file.read(&mut dst[got..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => got += n,
            }
        }
    }
    if !out_size.is_null() {
        *out_size = got;
    }
    0
}

pub(crate) unsafe extern "C" fn file_get_size(this: *mut u8) -> i64 {
    match HANDLES.lock().unwrap().open.get(&handle_of(this)) {
        Some(Handle::File { size, .. }) => *size,
        _ => 0,
    }
}

/// nn::bcat::DeliveryCacheDirectory::Open("<directory>").
pub(crate) unsafe extern "C" fn directory_open(this: *mut u8, dir: *const u8) -> u32 {
    let Some(dir) = guest_str(dir).filter(|d| valid_directory_name(d)) else {
        return BCAT_INVALID_ARGUMENT;
    };
    match directory_entries(&dir) {
        Some(entries) => open(this, Handle::Directory { entries }),
        None => BCAT_NOT_FOUND,
    }
}

pub(crate) unsafe extern "C" fn directory_read(this: *mut u8, out_count: *mut i32, entries: *mut u8, count: i32) -> u32 {
    if !out_count.is_null() {
        *out_count = 0;
    }
    let hs = HANDLES.lock().unwrap();
    let Some(Handle::Directory { entries: list }) = hs.open.get(&handle_of(this)) else {
        return BCAT_NOT_OPENED;
    };
    let n = list.len().min(count.max(0) as usize);
    for (i, e) in list.iter().take(n).enumerate() {
        let out = entries.add(i * DIRECTORY_ENTRY_SIZE);
        std::ptr::write_bytes(out, 0, DIRECTORY_ENTRY_SIZE);
        std::ptr::copy_nonoverlapping(e.name.as_ptr(), out, e.name.len().min(NAME_LEN - 1));
        (out.add(NAME_LEN) as *mut i64).write_unaligned(e.size);
        std::ptr::copy_nonoverlapping(e.digest.as_ptr(), out.add(NAME_LEN + 8), 16);
    }
    if !out_count.is_null() {
        *out_count = n as i32;
    }
    0
}

pub(crate) unsafe extern "C" fn directory_get_count(this: *mut u8) -> i32 {
    match HANDLES.lock().unwrap().open.get(&handle_of(this)) {
        Some(Handle::Directory { entries }) => entries.len() as i32,
        _ => 0,
    }
}

pub(crate) unsafe extern "C" fn close(this: *mut u8) {
    let h = handle_of(this);
    if h != 0 {
        HANDLES.lock().unwrap().open.remove(&h);
        set_handle(this, 0);
    }
}
