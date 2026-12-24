// agl::utl::ParameterBase, IParameterObj and IParameterList, and agl::env::EnvObjMgr: the typed, named values of agl's
// parameter lists (the sead/agl games: TotK, BotW, Splatoon).
//
// A parameter is read through its ParameterBase virtuals, as agl::utl::ParameterBase::genMessageParameter reads it:
// getType() gives the type, ptr() the value's address, size() its size in bytes. Parameters are chained in an intrusive
// ParameterList (ParameterBase::next). The three accessors are leaf functions returning a constant or this + an offset,
// so their values are taken from the instructions their vtable slots point at.

use crate::guest::memory::{read_cstr, read_u32, read_u64, readable_exec, write_u32};
use crate::profile::given::{in_main, Given};

/// agl::utl::ParameterType, as returned by getType(). The value types the editor shows and edits are named; the others
/// (curves, large string buffers) are carried as Other(type).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParamType {
    Bool,
    F32,
    Int,
    Vec2,
    Vec3,
    Vec4,
    Color,
    String32,
    String64,
    Other(u8),
}

impl ParamType {
    fn from_enum(e: u8) -> ParamType {
        match e {
            0 => ParamType::Bool,
            1 => ParamType::F32,
            2 => ParamType::Int,
            3 => ParamType::Vec2,
            4 => ParamType::Vec3,
            5 => ParamType::Vec4,
            6 => ParamType::Color,
            7 => ParamType::String32,
            8 => ParamType::String64,
            x => ParamType::Other(x),
        }
    }
}

/// `movz w0, #imm16` (hw=0, Rd=0): 0x52800000 | (imm16<<5). Returns the immediate.
/// What one Parameter node is: its type, the byte offset of its value, and the value size. All taken from the node's
/// own vtable accessors. None if the node does not present the ParameterBase accessor shape (so a stray pointer is
/// rejected, not misread).
pub struct ParamShape {
    pub ty: ParamType,
    pub value_off: u64,
    pub size: u32,
}

/// A read parameter value.
#[derive(Debug, Clone)]
pub enum ParamValue {
    Bool(bool),
    F32(f32),
    Int(i32),
    Vec(Vec<f32>),
    Text(String),
    Other(u8),
}

/// One type folder of an EnvObjMgr: its name, the icon of its objects and its EnvObjs (each an IParameterObj) with
/// their names.
pub struct EnvFolder {
    pub name: String,
    pub obj_icon: Option<String>,
    pub objs: Vec<(String, u64)>,
}

/// The icon EnvObjMgr::initialize gives every type list.
pub const ENV_TYPE_LIST_ICON: &str = "FOLDER_BLUE";

/// An agl::utl::ParameterBase.
#[derive(Clone, Copy)]
pub struct ParameterBase(pub u64);

/// An agl::utl::IParameterObj.
#[derive(Clone, Copy)]
pub struct ParameterObj(pub u64);

/// An agl::utl::IParameterList.
#[derive(Clone, Copy)]
pub struct ParameterList(pub u64);

/// An agl::env::EnvObjMgr.
#[derive(Clone, Copy)]
pub struct EnvObjMgr(pub u64);

impl ParameterBase {
    // Members.

    /// Its type, the byte offset of its value and the value's size, from its vtable's accessors.
    pub fn shape(&self) -> Option<ParamShape> {
        let at = AT.get()?;
        let vtable = read_u64(self.0)?;
        let ty_e = const_return_imm(vfn(vtable, at.slot_get_type)?)? as u8;
        let value_off = add_imm_offset(vfn(vtable, at.slot_ptr)?)?;
        // size() may be a plain const; if it is not the simple shape, fall back to the type's natural size.
        let size = const_return_imm(vfn(vtable, at.slot_size)?).unwrap_or(0);
        Some(ParamShape { ty: ParamType::from_enum(ty_e), value_off, size })
    }

    /// The CRC32 of its name.
    pub fn name_hash(&self) -> Option<u32> {
        read_u64(self.0 + AT.get()?.name_hash).map(|v| v as u32)
    }

    /// Its value, read at ptr() as getType() says.
    pub fn value(&self) -> Option<ParamValue> {
        let s = self.shape()?;
        let a = self.0 + s.value_off;
        Some(match s.ty {
            ParamType::Bool => ParamValue::Bool(read_u32(a)? & 0xff != 0),
            ParamType::F32 => ParamValue::F32(f32::from_bits(read_u32(a)?)),
            ParamType::Int => ParamValue::Int(read_u32(a)? as i32),
            ParamType::Vec2 => ParamValue::Vec(vec_n(a, 2)?),
            ParamType::Vec3 => ParamValue::Vec(vec_n(a, 3)?),
            ParamType::Vec4 | ParamType::Color => ParamValue::Vec(vec_n(a, 4)?),
            ParamType::String32 | ParamType::String64 => {
                // sead::FixedSafeString<N>: the string's start pointer, then its u32 buffer size, then the inline buffer.
                let cap = (read_u32(a + 8)? as usize).min(if s.ty == ParamType::String32 { 32 } else { 64 });
                ParamValue::Text(read_cstr(read_u64(a)?, cap).unwrap_or_default())
            }
            ParamType::Other(e) => ParamValue::Other(e),
        })
    }

    /// Writes its value in place, where the game reads it, as getType() says; false if the type is not one written here
    /// (strings, curves, ...) or the value is not of that type. A bool is one byte: the word's other bytes are kept.
    pub fn set_value(&self, v: &ParamValue) -> bool {
        let Some(s) = self.shape() else { return false };
        let a = self.0 + s.value_off;
        match (s.ty, v) {
            (ParamType::Bool, ParamValue::Bool(b)) => read_u32(a).is_some_and(|w| write_u32(a, (w & !0xff) | *b as u32)),
            (ParamType::F32, ParamValue::F32(f)) => write_u32(a, f.to_bits()),
            (ParamType::Int, ParamValue::Int(i)) => write_u32(a, *i as u32),
            (ParamType::Vec2, ParamValue::Vec(c)) if c.len() == 2 => c.iter().enumerate().all(|(k, f)| write_u32(a + 4 * k as u64, f.to_bits())),
            (ParamType::Vec3, ParamValue::Vec(c)) if c.len() == 3 => c.iter().enumerate().all(|(k, f)| write_u32(a + 4 * k as u64, f.to_bits())),
            (ParamType::Vec4 | ParamType::Color, ParamValue::Vec(c)) if c.len() == 4 => {
                c.iter().enumerate().all(|(k, f)| write_u32(a + 4 * k as u64, f.to_bits()))
            }
            _ => false,
        }
    }

    // Added methods.

    /// A name hash as the name it is the hash of, if the game's rodata has the name.
    pub fn resolve_name(hash: u32) -> Option<String> {
        name_dict().get(&hash).cloned()
    }
}

impl ParameterObj {
    // Members.

    /// Its parameters, walked from its list's head and bounded by the list's own count.
    pub fn params(&self) -> Vec<ParameterBase> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(head), Some(count)) = (read_u64(self.0 + at.obj_param_head), read_u32(self.0 + at.obj_param_count)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut cur = head;
        while cur != 0 && out.len() < count.min(512) as usize && read_u64(cur).is_some() {
            out.push(ParameterBase(cur));
            cur = read_u64(cur + at.next).unwrap_or(0);
        }
        out
    }

    /// Its name; None where the game set none.
    pub fn name(&self) -> Option<String> {
        read_u64(self.0 + AT.get()?.obj_name).and_then(|p| read_cstr(p, 128))
    }
}

impl ParameterList {
    // Members.

    /// Its child lists, in the game's order.
    pub fn lists(&self) -> Vec<ParameterList> {
        let Some(at) = AT.get() else { return Vec::new() };
        chain(read_u64(self.0 + at.list_list_head).unwrap_or(0), at.list_next).into_iter().map(ParameterList).collect()
    }

    /// Its child objects, in the game's order.
    pub fn objs(&self) -> Vec<ParameterObj> {
        let Some(at) = AT.get() else { return Vec::new() };
        chain(read_u64(self.0 + at.list_obj_head).unwrap_or(0), at.obj_next).into_iter().map(ParameterObj).collect()
    }

    pub fn name(&self) -> Option<String> {
        read_u64(self.0 + AT.get()?.list_name).and_then(|p| read_cstr(p, 128))
    }
}

impl EnvObjMgr {
    // Members.

    /// Its own parameter list: one child list per EnvObj type, the type's objects as that list's children.
    fn list(&self) -> Option<ParameterList> {
        Some(ParameterList(self.0 + AT.get()?.env_mgr_list))
    }

    // Added methods.

    /// Its tree. Names are the game's own where it set them; otherwise the type name from the game's EnvObj type-info
    /// table and, for objects, type name + index, which is how the game names them ("%s%d"). Object icons are the type's
    /// entry of the icon-name table.
    pub fn tree(&self) -> Vec<EnvFolder> {
        let (Some(at), Some(list)) = (AT.get(), self.list()) else { return Vec::new() };
        let (type_info, icon_names) = (in_main(at.env_type_info), in_main(at.env_icon_names));
        list.lists()
            .into_iter()
            .map(|types| {
                let info = read_u32(types.0 + at.env_type_list_index).map(|t| type_info + t as u64 * at.env_type_info_stride);
                let type_name = info.and_then(read_u64).and_then(|p| read_cstr(p, 64)).unwrap_or_default();
                let obj_icon = info
                    .and_then(|i| read_u32(i + at.env_type_info_icon))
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
}

/// agl parameter names are CRC32 of the name string, and the game keeps those strings as literals in its own rodata.
/// Build a hash -> name map once by scanning main's rodata for identifier tokens and hashing them (standard CRC32, the
/// same as RESTBL paths), so a parameter shows as "DiffuseColor" rather than its hash. A hash two different tokens
/// give is left out (shown as the hash): which of them the parameter is cannot be told.
fn name_dict() -> &'static std::collections::HashMap<u32, String> {
    use std::sync::OnceLock;
    static DICT: OnceLock<std::collections::HashMap<u32, String>> = OnceLock::new();
    DICT.get_or_init(|| {
        let mut m: std::collections::HashMap<u32, Option<String>> = std::collections::HashMap::new();
        let base = crate::guest::loader::main_base() as u64;
        let (off, size) = crate::guest::loader::main_rodata();
        if base == 0 || size == 0 {
            return Default::default();
        }
        // rodata is a mapped, readable segment of the loaded image for its whole life.
        let bytes = unsafe { std::slice::from_raw_parts((base + off as u64) as *const u8, size) };
        let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let mut i = 0usize;
        while i < bytes.len() {
            if ident(bytes[i]) {
                let start = i;
                while i < bytes.len() && ident(bytes[i]) {
                    i += 1;
                }
                let tok = &bytes[start..i];
                if (2..=63).contains(&tok.len()) {
                    let name = String::from_utf8_lossy(tok);
                    match m.entry(crate::profile::libs::sead_hash_crc32::calc_hash(tok)) {
                        std::collections::hash_map::Entry::Vacant(e) => {
                            e.insert(Some(name.into_owned()));
                        }
                        std::collections::hash_map::Entry::Occupied(mut e) => {
                            if e.get().as_deref() != Some(&*name) {
                                e.insert(None);
                            }
                        }
                    }
                }
            } else {
                i += 1;
            }
        }
        m.into_iter().filter_map(|(h, n)| Some((h, n?))).collect()
    })
}

fn vec_n(a: u64, n: usize) -> Option<Vec<f32>> {
    (0..n as u64).map(|i| read_u32(a + i * 4).map(f32::from_bits)).collect()
}

/// Bound on list walks, so a corrupt link cannot loop forever.
const LIST_MAX: usize = 4096;

fn chain(head: u64, next: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur = head;
    while cur != 0 && out.len() < LIST_MAX {
        out.push(cur);
        cur = read_u64(cur + next).unwrap_or(0);
    }
    out
}

fn decode_movz_w0(word: u32) -> Option<u32> {
    (word & 0xFFE0_001F == 0x5280_0000).then(|| (word >> 5) & 0xFFFF)
}

/// `add x0, x0, #imm12` (64-bit, shift 0, Rd=Rn=0): 0x91000000 | (imm12<<10). Returns the immediate.
fn decode_add_x0_imm(word: u32) -> Option<u64> {
    (word & 0xFFC0_03FF == 0x9100_0000).then(|| ((word >> 10) & 0xFFF) as u64)
}

const INSN_NOP: u32 = 0xD503_201F;
/// `mov w0, wzr`: how a getType() returning 0 (Bool) is compiled.
const INSN_MOV_W0_WZR: u32 = 0x2A1F_03E0;

/// Decode a leaf accessor whose body is `movz w0, #imm; ret` (optionally with leading nops) and return the immediate.
/// None if the first real instruction is not that shape.
fn const_return_imm(fn_addr: u64) -> Option<u32> {
    if !readable_exec(fn_addr as usize) {
        return None;
    }
    for i in 0..6u64 {
        let w = read_u32(fn_addr + i * 4)?;
        if w == INSN_NOP {
            continue;
        }
        if w == INSN_MOV_W0_WZR {
            return Some(0);
        }
        return decode_movz_w0(w); // first real insn must be the const load
    }
    None
}

/// Decode a leaf `add x0, x0, #imm12; ret` (ptr()) and return the value offset. None if not that shape.
fn add_imm_offset(fn_addr: u64) -> Option<u64> {
    if !readable_exec(fn_addr as usize) {
        return None;
    }
    decode_add_x0_imm(read_u32(fn_addr)?)
}

/// Read vtable slot `slot` (a function pointer) from an object's vtable.
fn vfn(vtable: u64, slot: u64) -> Option<u64> {
    read_u64(vtable + slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Encodings from TotK's Parameter vtables: getType `movz w0,#7;ret` and ptr `add x0,x0,#0x18;ret`.
    #[test]
    fn movz_w0_decodes_type_enum() {
        assert_eq!(decode_movz_w0(0x5280_00E0), Some(7)); // movz w0, #7
        assert_eq!(decode_movz_w0(0x5280_0040), Some(2)); // movz w0, #2
        assert_eq!(decode_movz_w0(0x5280_0280), Some(0x14)); // movz w0, #0x14
        // not a movz w0: ret, add, movz into w1
        assert_eq!(decode_movz_w0(0xD65F_03C0), None);
        assert_eq!(decode_movz_w0(0x9100_6000), None);
        assert_eq!(decode_movz_w0(0x5280_00E1), None); // movz w1
    }

    #[test]
    fn add_x0_imm_decodes_value_offset() {
        assert_eq!(decode_add_x0_imm(0x9100_6000), Some(0x18)); // add x0, x0, #0x18
        assert_eq!(decode_add_x0_imm(0x9100_2000), Some(8)); // add x0, x0, #8
        // not an add x0,x0,#imm: ret, movz, add into x1
        assert_eq!(decode_add_x0_imm(0xD65F_03C0), None);
        assert_eq!(decode_add_x0_imm(0x5280_00E0), None);
        assert_eq!(decode_add_x0_imm(0x9100_6001), None); // add x1, x0, #0x18 (Rd=1)
    }

    #[test]
    fn param_type_from_enum_matches_abi() {
        assert_eq!(ParamType::from_enum(0), ParamType::Bool);
        assert_eq!(ParamType::from_enum(1), ParamType::F32);
        assert_eq!(ParamType::from_enum(4), ParamType::Vec3);
        assert_eq!(ParamType::from_enum(7), ParamType::String32);
        assert_eq!(ParamType::from_enum(0x14), ParamType::Other(0x14));
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Byte offsets of the three ParameterBase accessor slots in the vtable (from the game's own genMessageParameter).
    pub slot_get_type: u64,
    pub slot_ptr: u64,
    pub slot_size: u64,
    /// ParameterBase's intrusive-list link (the next parameter).
    pub next: u64,
    /// ParameterBase name hash (crc32) field.
    pub name_hash: u64,
    /// agl::utl::IParameterObj: its ParameterList head (+8) and the list's size (+0x18).
    pub obj_param_head: u64,
    pub obj_param_count: u64,
    /// agl::utl::IParameterObj: the next object of its parent list (+0x20) and its name (+0x28, may be null).
    pub obj_next: u64,
    pub obj_name: u64,
    /// agl::utl::IParameterList: child objects (head +8), child lists (head +0x18), next sibling list (+0x30), name (+0x40).
    pub list_obj_head: u64,
    pub list_list_head: u64,
    pub list_next: u64,
    pub list_name: u64,
    /// agl::env::EnvObjMgr: its own IParameterList (one child list per EnvObj type, the type's objects as that list's
    /// children: the tree the game's editor showed), and the type index each type list keeps.
    pub env_mgr_list: u64,
    pub env_type_list_index: u64,
    /// The game's EnvObj type-info table: stride, and the index into the editor's icon-name table.
    pub env_type_info_stride: u64,
    pub env_type_info_icon: u64,
    /// The game's EnvObj type-info table, and the icon-name table its entries index (main + offset).
    pub env_type_info: usize,
    pub env_icon_names: usize,
}

pub static AT: Given<At> = Given::new();
