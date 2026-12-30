// agl::env::EnvObjMgr: the environment objects of a scene (lights, fogs, ...), a parameter list for each type of them. An
// env set is a parameter archive applied to it.

use crate::guest::memory::{read_cstr, read_u32, read_u64, write_u32};
use crate::profile::given::{in_main, Given};
use crate::profile::libs::agl::utility::parameter::{ParamValue, ParameterList};

/// One type folder of an EnvObjMgr: its name, the icon of its objects and its EnvObjs (each an IParameterObj) with
/// their names.
pub struct EnvFolder {
    pub name: String,
    pub obj_icon: Option<String>,
    pub objs: Vec<(String, u64)>,
}

/// The icon EnvObjMgr::initialize gives every type list.
pub const ENV_TYPE_LIST_ICON: &str = "FOLDER_BLUE";

/// An agl::env::EnvObjMgr.
#[derive(Clone, Copy)]
pub struct EnvObjMgr(pub u64);

impl EnvObjMgr {
    // Members.

    /// Its own parameter list: one child list per EnvObj type, the type's objects as that list's children.
    pub fn list(&self) -> Option<ParameterList> {
        Some(ParameterList(self.0 + AT.get()?.list))
    }

    // Added methods.

    /// Its tree. Names are the game's own where it set them; otherwise the type name from the game's EnvObj type-info
    /// table and, for objects, type name + index, which is how the game names them ("%s%d"). Object icons are the type's
    /// entry of the icon-name table.
    pub fn tree(&self) -> Vec<EnvFolder> {
        let (Some(at), Some(list)) = (AT.get(), self.list()) else { return Vec::new() };
        let (type_info, icon_names) = (in_main(at.type_info), in_main(at.icon_names));
        list.lists()
            .into_iter()
            .map(|types| {
                let info = read_u32(types.0 + at.type_list_index).map(|t| type_info + t as u64 * at.type_info_stride);
                let type_name = info.and_then(read_u64).and_then(|p| read_cstr(p, 64)).unwrap_or_default();
                let obj_icon = info
                    .and_then(|i| read_u32(i + at.type_info_icon))
                    .and_then(|k| read_u64(icon_names + k as u64 * 8))
                    .and_then(|p| read_cstr(p, 32));
                let objs = types
                    .objs()
                    .into_iter()
                    .enumerate()
                    .map(|(i, o)| (o.name().unwrap_or_else(|| format!("{type_name}{i}")), o.0))
                    .collect();
                EnvFolder { name: types.name().unwrap_or(type_name), obj_icon, objs }
            })
            .collect()
    }

    /// Writes a parameter of one of its env objects into the env-set archive it was last given, where the game keeps
    /// it (the object found as the game finds it: in the type list `type_hash`, by its "name" string), then applies the
    /// archive again as a switch to it does. False if no archive is known or the parameter is not in it (an object the
    /// set does not describe), or the value is not of the parameter's type. On the game's thread.
    #[cfg(nx_runtime)]
    pub fn set_in_resource(&self, type_hash: u32, obj_name: &str, param_hash: u32, value: &ParamValue) -> bool {
        let Some(arc) = APPLIED.lock().unwrap().iter().find(|e| e.0 == self.0).map(|e| e.1) else { return false };
        let Some(size) = read_u32(arc + 0xc).filter(|&n| (0x30..1 << 26).contains(&n)) else { return false };
        let bytes: Option<Vec<u8>> = (0..size as u64).step_by(4).map(|o| read_u32(arc + o)).collect::<Option<Vec<u32>>>().map(|w| w.iter().flat_map(|x| x.to_le_bytes()).collect());
        let Some(bytes) = bytes else { return false };
        let Some(place) = crate::profile::libs::agl::utility::res_parameter::locate_by(&bytes, &[type_hash], crate::profile::libs::sead::codec::hash_crc32::calc_hash(b"name"), obj_name, param_hash) else {
            return false;
        };
        let at = arc + place.offset as u64;
        let floats = |c: &[f32]| c.iter().enumerate().all(|(k, f)| write_u32(at + 4 * k as u64, f.to_bits()));
        let written = match (place.type_id, value) {
            (0, ParamValue::Bool(b)) => write_u32(at, *b as u32),
            (1, ParamValue::F32(f)) => write_u32(at, f.to_bits()),
            (2, ParamValue::Int(i)) => write_u32(at, *i as u32),
            (3..=6, ParamValue::Vec(c)) if c.len() == [2, 3, 4, 4][place.type_id as usize - 3] => floats(c),
            _ => false,
        };
        if written {
            // SAFETY: the game's own apply, with the archive it was given, as at a switch (all groups: -1).
            unsafe { crate::guest::call_with_f32s(APPLY_FN.load(std::sync::atomic::Ordering::Relaxed), &[self.0, arc, arc, u32::MAX as u64], &[1.0]) };
        }
        written
    }
}

/// Where a version keeps its members (and main + offset, the tables).
pub struct At {
    /// Its own IParameterList (one child list per EnvObj type, the type's objects as that list's
    /// children: the tree the game's editor showed), and the type index each type list keeps.
    pub list: u64,
    pub type_list_index: u64,
    /// The game's EnvObj type-info table: stride, and the index into the editor's icon-name table.
    pub type_info_stride: u64,
    pub type_info_icon: u64,
    /// The game's EnvObj type-info table, and the icon-name table its entries index (main + offset).
    pub type_info: usize,
    pub icon_names: usize,
}

pub static AT: Given<At> = Given::new();

/// agl::env::EnvObjMgr::applyResource_(mgr, ResParameterArchive a, b, float t, int group): main+`function`; `site` the
/// `bl` that applies a newly switched env set (a == b, t 1): the archive each manager was last given.
pub struct EnvApply {
    pub function: usize,
    pub site: usize,
}

static APPLY_FN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Each EnvObjMgr's archive (its loaded AAMP bytes), as last applied.
static APPLIED: std::sync::Mutex<Vec<(u64, u64)>> = std::sync::Mutex::new(Vec::new());

/// Hooks the env-set apply so the editor knows each manager's archive.
/// # Safety
/// `base` the running game's main.
#[cfg(nx_runtime)]
pub unsafe fn install_env_apply(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, e: EnvApply) {
    APPLY_FN.store(base + e.function, std::sync::atomic::Ordering::Relaxed);
    let bl = 0x9400_0000 | (((e.function as i64 - e.site as i64) >> 2) as u32 & 0x03ff_ffff);
    let hook = crate::hle!(env_applied(_, _, _, _, _));
    if let Err(err) = crate::guest::hook::replace_with_call(base, mem_space, e.site, &[bl], vec![0x9400_0000], 0, hook) {
        println!("[!] agl::env::EnvObjMgr::applyResource_ call: main+{:#x}: {err}", e.site);
    }
}

/// The env-set apply: the archive noted for its manager, then the game's own.
#[cfg(nx_runtime)]
unsafe extern "C" fn env_applied(mgr: u64, a: u64, b: u64, group: u32, t: f32) {
    {
        let mut applied = APPLIED.lock().unwrap();
        applied.retain(|e| e.0 != mgr);
        applied.push((mgr, a));
    }
    crate::guest::call_with_f32s(APPLY_FN.load(std::sync::atomic::Ordering::Relaxed), &[mgr, a, b, group as u64], &[t]);
}
