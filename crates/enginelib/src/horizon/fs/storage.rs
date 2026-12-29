// nn::fs storage: save data, cache storage, system data and temporary storage mounts, and creating, deleting,
// renaming and sizing files and directories in writable mounts.

use super::*;

#[no_mangle]
pub unsafe extern "C" fn mount_save_data(name: *const c_char, _uid: *const ()) -> i32 {
    register_writable_mount("MountSaveData", name);
    let _ = std::fs::create_dir_all(save_root());
    0
}

#[no_mangle]
pub unsafe extern "C" fn mount_save_data_read_only(
    name: *const c_char,
    _app_id: u64,
    _uid: *const (),
) -> i32 {
    register_writable_mount("MountSaveDataReadOnly", name);
    0
}

/// System data archives (ncm::SystemDataId) come with the console's firmware: <system data dir>/<id as 16 hex
/// digits>/ holds an archive's files (--system-data-dir, default: the data directory's system_data/).
pub(crate) fn system_data_dir(id: u64) -> Option<PathBuf> {
    let id_hex = format!("{id:016x}");
    let mut candidate_roots: Vec<PathBuf> = Vec::new();

    if let Some(dir) = crate::settings::get().files.system_data_dir.clone() {
        candidate_roots.push(dir.clone());
        if dir.is_relative() {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(parent) = exe.parent() {
                    candidate_roots.push(parent.join(&dir));
                    if let Some(grandparent) = parent.parent() {
                        candidate_roots.push(grandparent.join(&dir));
                    }
                }
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidate_roots.push(parent.join("system_data"));
            candidate_roots.push(parent.join("Resources/system_data"));
            if let Some(grandparent) = parent.parent() {
                candidate_roots.push(grandparent.join("Resources/system_data"));
                candidate_roots.push(grandparent.join("system_data"));
            }
        }
    }

    if let Some(game_dir) = &crate::settings::get().files.game_dir {
        candidate_roots.push(game_dir.join("system_data"));
        candidate_roots.push(game_dir.join("RomFS/system_data"));
    }

    if let Some(app_data) = crate::profile::data_dir() {
        if let Some(nxport_dir) = app_data.parent().and_then(|p| p.parent()) {
            candidate_roots.push(nxport_dir.join("system_data"));
        }
    }

    if let Some(d) = crate::config::support_dir() {
        candidate_roots.push(d.join("system_data"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home);
        candidate_roots.push(p.join("Documents/system_data"));
        candidate_roots.push(p.join("Documents/Game/system_data"));
    }

    candidate_roots.push(PathBuf::from("system_data"));

    for root in candidate_roots {
        let target = root.join(&id_hex);
        if target.is_dir() {
            return Some(target);
        }
    }
    None
}

#[no_mangle]
pub unsafe extern "C" fn query_mount_system_data_cache_size(out_size: *mut u64, _id: u64) -> i32 {
    if !out_size.is_null() {
        *out_size = 0;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn mount_system_data(name: *const c_char, id: u64, _cache: *mut u8, _size: usize) -> i32 {
    if name.is_null() {
        return RESULT_TARGET_NOT_FOUND;
    }
    let name = std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned();
    let Some(dir) = system_data_dir(id) else {
        println!("[!] HLE: nn::fs::MountSystemData('{name}', {id:016x}): no system data {id:016x} (--system-data-dir)");
        return RESULT_TARGET_NOT_FOUND;
    };
    println!("[+] HLE: nn::fs::MountSystemData('{name}', {id:016x}) -> {}", dir.display());
    super::note_mounted(&name);
    let mut m = READ_ONLY_MOUNTS.lock().unwrap();
    m.retain(|(n, _)| *n != name);
    m.push((name, dir));
    0
}

/// Device save data (shared by the console's users); MountDeviceSaveData(name, ApplicationId) mounts another
/// application's, which here is this one's.
#[no_mangle]
pub unsafe extern "C" fn mount_device_save_data(name: *const c_char, _app_id: u64) -> i32 {
    register_writable_mount("MountDeviceSaveData", name);
    let _ = std::fs::create_dir_all(save_root());
    0
}

#[no_mangle]
pub unsafe extern "C" fn is_save_data_existing(_app_id: u64, _uid: *const ()) -> bool {
    true
}

#[no_mangle]
pub unsafe extern "C" fn mount_temporary_storage(name: *const c_char) -> i32 {
    register_writable_mount("MountTemporaryStorage", name);
    0
}

// ── Cache storage (nn::fs::*CacheStorage*) ──────────────────────────────────
// Cache storage lives in the fs sysmodule, so the game's sdk module entry points abort
// without a session. A fresh console has no cache storage: the list is empty,
// and Create/Mount/Delete succeed like the save-data mounts above.
#[no_mangle]
pub unsafe extern "C" fn open_cache_storage_list(out_handle: *mut u64) -> i32 {
    if !out_handle.is_null() {
        *out_handle = 1;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn read_cache_storage_list(
    out_count: *mut i32,
    _out_infos: *mut (),
    _handle: u64,
    _count: i32,
) -> i32 {
    if !out_count.is_null() {
        *out_count = 0;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn close_cache_storage_list(_handle: u64) {}

#[no_mangle]
pub unsafe extern "C" fn mount_cache_storage(name: *const c_char, _index: i32) -> i32 {
    register_writable_mount("MountCacheStorage", name);
    0
}

/// MountCacheStorage(const char*): the index-less overload (Smash's blocker after present #1; its SDK impl opens
/// fsp-srv by IPC and aborts). Same handler as the indexed one.
#[no_mangle]
pub unsafe extern "C" fn mount_cache_storage_no_index(name: *const c_char) -> i32 {
    register_writable_mount("MountCacheStorage", name);
    0
}

/// Sizes of the cache storages created this run, by index.
static CACHE_STORAGE_SIZES: std::sync::Mutex<Vec<(i32, i64, i64)>> = std::sync::Mutex::new(Vec::new());

#[no_mangle]
pub unsafe extern "C" fn create_cache_storage(index: i32, size: i64, journal_size: i64) -> i32 {
    let mut sizes = CACHE_STORAGE_SIZES.lock().unwrap();
    sizes.retain(|e| e.0 != index);
    sizes.push((index, size, journal_size));
    0
}

#[no_mangle]
pub unsafe extern "C" fn delete_cache_storage(index: i32) -> i32 {
    CACHE_STORAGE_SIZES.lock().unwrap().retain(|e| e.0 != index);
    0
}

// ── Save-data write path ────────────────────────────────────────────────────
pub(crate) unsafe fn save_host_path(path: *const c_char) -> Option<(String, PathBuf)> {
    if path.is_null() {
        return None;
    }
    let guest = CStr::from_ptr(path).to_string_lossy().into_owned();
    if !is_save_path(&guest) {
        eprintln!("[-] HLE: nn::fs write op on read-only path '{}'", guest);
        return None;
    }
    let host = resolve_path(&guest)?;
    Some((guest, host))
}

#[no_mangle]
pub unsafe extern "C" fn create_directory(path: *const c_char) -> i32 {
    let Some((guest, host)) = save_host_path(path) else {
        return RESULT_PATH_NOT_FOUND;
    };
    if let Err(r) = before_change(&guest, &host) {
        return r;
    }
    if let Err(err) = std::fs::create_dir(&host) {
        log_fs_miss(
            "CreateDirectory",
            &guest,
            &format!("-> {} (host '{}')", err, host.display()),
        );
        return errno_to_result(&err);
    }
    println!("[+] HLE: nn::fs::CreateDirectory '{}'", guest);
    0
}

#[no_mangle]
pub unsafe extern "C" fn create_file(path: *const c_char, size: i64) -> i32 {
    let Some((guest, host)) = save_host_path(path) else {
        return RESULT_PATH_NOT_FOUND;
    };
    if let Err(r) = before_change(&guest, &host) {
        return r;
    }
    let f = match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&host) {
        Ok(f) => f,
        Err(err) => {
            log_fs_miss(
                "CreateFile",
                &guest,
                &format!("size={} -> {} (host '{}')", size, err, host.display()),
            );
            return errno_to_result(&err);
        }
    };
    if size > 0 {
        if let Err(err) = f.set_len(size as u64) {
            // Not made at all where its size does not fit.
            drop(f);
            let _ = std::fs::remove_file(&host);
            log_fs_miss("CreateFile", &guest, &format!("size={size} -> {err}"));
            return errno_to_result(&err);
        }
    }
    println!("[+] HLE: nn::fs::CreateFile '{}' size={}", guest, size);
    0
}

#[no_mangle]
pub unsafe extern "C" fn delete_file(path: *const c_char) -> i32 {
    let Some((guest, host)) = save_host_path(path) else {
        return RESULT_PATH_NOT_FOUND;
    };
    if let Err(r) = before_change(&guest, &host) {
        return r;
    }
    if let Err(err) = std::fs::remove_file(&host) {
        return errno_to_result(&err);
    }
    println!("[+] HLE: nn::fs::DeleteFile '{}'", guest);
    0
}

#[no_mangle]
pub unsafe extern "C" fn delete_directory_recursively(path: *const c_char) -> i32 {
    let Some((guest, host)) = save_host_path(path) else {
        return RESULT_PATH_NOT_FOUND;
    };
    // A mount's root always exists on the console: deleting it leaves it empty. Here it is the host save folder,
    // which must never go.
    if is_mount_root(&guest) {
        return clean_directory_recursively(path);
    }
    if let Err(r) = before_change(&guest, &host) {
        return r;
    }
    match std::fs::remove_dir_all(&host) {
        Ok(_) => {
            println!("[+] HLE: nn::fs::DeleteDirectoryRecursively '{}'", guest);
            0
        }
        Err(e) => errno_to_result(&e),
    }
}

/// Whether a guest path names its mount's root ("save:/", "save:").
fn is_mount_root(guest: &str) -> bool {
    guest.split_once(':').is_some_and(|(_, rest)| rest.trim_matches('/').is_empty())
}

/// nn::fs::CleanDirectoryRecursively: deletes everything inside the directory and keeps the directory itself.
#[no_mangle]
pub unsafe extern "C" fn clean_directory_recursively(path: *const c_char) -> i32 {
    let Some((guest, host)) = save_host_path(path) else {
        return RESULT_PATH_NOT_FOUND;
    };
    let entries = match std::fs::read_dir(&host) {
        Ok(e) => e,
        Err(e) => return errno_to_result(&e),
    };
    for e in entries.flatten() {
        if is_other_mount(std::path::Path::new(save_root()), &host, &e.file_name().to_string_lossy()) {
            continue;
        }
        let p = e.path();
        if let Err(r) = before_change(&guest, &p) {
            return r;
        }
        let r = if p.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        if let Err(err) = r {
            return errno_to_result(&err);
        }
    }
    println!("[+] HLE: nn::fs::CleanDirectoryRecursively '{}'", guest);
    0
}

/// nn::fs::EnsureSaveData(Uid): the user's save data is a host directory that mounting creates; nothing to do.
#[no_mangle]
pub unsafe extern "C" fn ensure_save_data(_uid: *const u8) -> i32 {
    0
}

/// The user account save data's size set by ExtendSaveData this run (data, journal).
static EXTENDED_SAVE_SIZE: std::sync::Mutex<Option<(i64, i64)>> = std::sync::Mutex::new(None);

/// The user account save data's current data and journal sizes: the control data's, or what ExtendSaveData set.
fn user_save_size() -> (i64, i64) {
    let c = crate::game::save_sizes();
    EXTENDED_SAVE_SIZE.lock().unwrap().unwrap_or((c.user, c.user_journal))
}

unsafe fn write_pair(a: *mut i64, b: *mut i64, (va, vb): (i64, i64)) {
    if !a.is_null() {
        *a = va;
    }
    if !b.is_null() {
        *b = vb;
    }
}

/// nn::fs::GetSaveDataSizeMax: the control data's extension maxima (0 where the game sets none).
#[no_mangle]
pub unsafe extern "C" fn get_save_data_size_max(size: *mut i64, journal: *mut i64) -> i32 {
    let c = crate::game::save_sizes();
    write_pair(size, journal, (c.user_max, c.user_journal_max));
    0
}

/// nn::fs::GetCacheStorageSize(index): the sizes it was created with; the index-less cache storage the system creates
/// has the control data's sizes.
#[no_mangle]
pub unsafe extern "C" fn get_cache_storage_size(size: *mut i64, journal: *mut i64, index: i32) -> i32 {
    let c = crate::game::save_sizes();
    let created = CACHE_STORAGE_SIZES.lock().unwrap().iter().find(|e| e.0 == index).map(|e| (e.1, e.2));
    write_pair(size, journal, created.unwrap_or((c.cache, c.cache_journal)));
    0
}

// Save-data size / flag queries: their SDK implementations ask fsp-srv by IPC.
/// nn::fs::GetSaveDataSize(size, journal size, uid): the user account save data's current sizes.
#[no_mangle]
pub unsafe extern "C" fn get_save_data_size(size: *mut i64, journal: *mut i64, _uid: *const u8) -> i32 {
    write_pair(size, journal, user_save_size());
    0
}

/// GetSaveDataAvailableSize(id): the save data's data size (its extra data's, as LibHac reads it).
#[no_mangle]
pub unsafe extern "C" fn get_save_data_available_size(out: *mut i64, _id: u64) -> i32 {
    if !out.is_null() {
        *out = user_save_size().0;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn get_save_data_available_size_sp(out: *mut i64, _space: u32, id: u64) -> i32 {
    get_save_data_available_size(out, id)
}

#[no_mangle]
pub unsafe extern "C" fn get_save_data_flags(flags: *mut u32, _id: u64) -> i32 {
    if !flags.is_null() {
        *flags = 0;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn get_save_data_flags_sp(flags: *mut u32, _space: u32, _id: u64) -> i32 {
    if !flags.is_null() {
        *flags = 0;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn query_save_data_total_size(out: *mut i64, _size: i64, _journal: i64) -> i32 {
    if !out.is_null() {
        *out = 256 << 20;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn get_free_space_size(out: *mut i64, _path: *const c_char) -> i32 {
    if !out.is_null() {
        *out = 256 << 20;
    }
    0
}

/// nn::fs::ExtendSaveData(uid, size, journal size): the new sizes hold for the rest of the run (the console keeps them
/// in the save's extra data).
#[no_mangle]
pub unsafe extern "C" fn extend_save_data(_uid: *const (), size: i64, journal: i64) -> i32 {
    *EXTENDED_SAVE_SIZE.lock().unwrap() = Some((size, journal));
    0
}

#[no_mangle]
pub unsafe extern "C" fn rename_file(
    old_path: *const c_char,
    new_path: *const c_char,
) -> i32 {
    rename(old_path, new_path, false)
}

/// nn::fs::RenameDirectory(from, to).
pub unsafe extern "C" fn rename_directory(old_path: *const c_char, new_path: *const c_char) -> i32 {
    rename(old_path, new_path, true)
}

/// RenameFile / RenameDirectory as Horizon has them: the source must be an entry of that kind (else PathNotFound) and
/// the destination must not exist (PathAlreadyExists). The host's rename would replace an existing file instead.
unsafe fn rename(old_path: *const c_char, new_path: *const c_char, dir: bool) -> i32 {
    let (Some((from_guest, from)), Some((to_guest, to))) = (save_host_path(old_path), save_host_path(new_path))
    else {
        return RESULT_PATH_NOT_FOUND;
    };
    if let Err(r) = before_change(&from_guest, &from).and_then(|()| before_change(&to_guest, &to)) {
        return r;
    }
    rename_host(&from, &to, dir)
}

fn rename_host(from: &std::path::Path, to: &std::path::Path, dir: bool) -> i32 {
    if !std::fs::metadata(from).is_ok_and(|m| m.is_dir() == dir) {
        return RESULT_PATH_NOT_FOUND;
    }
    if std::fs::symlink_metadata(to).is_ok() {
        return RESULT_PATH_ALREADY_EXISTS;
    }
    if let Err(err) = std::fs::rename(from, to) {
        return errno_to_result(&err);
    }
    0
}

/// nn::fs::DeleteDirectory(path): an empty directory (DirectoryNotEmpty otherwise; PathNotFound for a file).
pub unsafe extern "C" fn delete_directory(path: *const c_char) -> i32 {
    let Some((guest, host)) = save_host_path(path) else {
        return RESULT_PATH_NOT_FOUND;
    };
    // The root stays (see delete_directory_recursively): an empty one is as good as deleted, a full one is not empty.
    if is_mount_root(&guest) {
        return match std::fs::read_dir(&host) {
            Ok(d) => {
                let root = std::path::Path::new(save_root());
                if d.flatten().all(|e| is_other_mount(root, &host, &e.file_name().to_string_lossy())) {
                    0
                } else {
                    RESULT_DIRECTORY_NOT_EMPTY
                }
            }
            Err(e) => errno_to_result(&e),
        };
    }
    if let Err(r) = before_change(&guest, &host) {
        return r;
    }
    let r = delete_directory_host(&host);
    if r == 0 {
        println!("[+] HLE: nn::fs::DeleteDirectory '{}'", guest);
    }
    r
}

fn delete_directory_host(host: &std::path::Path) -> i32 {
    if !std::fs::metadata(host).is_ok_and(|m| m.is_dir()) {
        return RESULT_PATH_NOT_FOUND;
    }
    match std::fs::remove_dir(host) {
        Ok(()) => 0,
        Err(err) => errno_to_result(&err),
    }
}

#[cfg(test)]
mod rename_delete_tests {
    use super::*;

    /// Horizon's rules: no replacing an existing destination, the source must be the right kind, DeleteDirectory only
    /// takes an empty directory.
    #[test]
    fn rename_and_delete_follow_horizon() {
        let d = std::env::temp_dir().join(format!("nxport-fs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("f"), b"1").unwrap();
        std::fs::write(d.join("g"), b"2").unwrap();
        assert_eq!(rename_host(&d.join("f"), &d.join("g"), false), RESULT_PATH_ALREADY_EXISTS);
        assert_eq!(std::fs::read(d.join("g")).unwrap(), b"2");
        assert_eq!(rename_host(&d.join("a"), &d.join("h"), false), RESULT_PATH_NOT_FOUND);
        assert_eq!(rename_host(&d.join("f"), &d.join("h"), true), RESULT_PATH_NOT_FOUND);
        assert_eq!(rename_host(&d.join("a"), &d.join("b"), true), 0);
        std::fs::write(d.join("b").join("x"), b"").unwrap();
        assert_eq!(delete_directory_host(&d.join("b")), RESULT_DIRECTORY_NOT_EMPTY);
        assert_eq!(delete_directory_host(&d.join("f")), RESULT_PATH_NOT_FOUND);
        std::fs::remove_file(d.join("b").join("x")).unwrap();
        assert_eq!(delete_directory_host(&d.join("b")), 0);
        assert!(!d.join("b").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}

pub(crate) unsafe extern "C" fn fs_is_save_data_existing(_uid: *const u8) -> bool {
    true // saves live in the save directory (horizon/fs); EnsureSaveData / MountSaveData create it
}

#[cfg(test)]
mod mount_root_tests {
    #[test]
    fn roots_are_recognised() {
        for (p, root) in [("save:/", true), ("save:", true), ("save://", true), ("save:/a", false), ("save:/a/", false)] {
            assert_eq!(super::is_mount_root(p), root, "{p}");
        }
    }
}

/// nn::fs::MountSdCard / MountSdCardForDebug: a writable mount (default name "sd").
pub(crate) unsafe extern "C" fn mount_sd_card(name: *const libc::c_char) -> u32 {
    let default_name = b"sd\0";
    let name_ptr = if name.is_null() {
        default_name.as_ptr() as *const libc::c_char
    } else {
        name
    };
    crate::horizon::fs::register_writable_mount("MountSdCard", name_ptr);
    0
}
