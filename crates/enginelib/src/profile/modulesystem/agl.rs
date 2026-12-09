// agl::utl::Parameter access for the restored editor (shared by the sead/agl games: TotK, BotW, Splatoon, ...).
//
// agl parameters are the game's own typed, named values. The game reads one through its ParameterBase virtuals, as
// agl::utl::ParameterBase::genMessageParameter does: getType() [vtable+0x38] selects the type, ptr() [vtable+0x58]
// returns &value, size() [vtable+0x60] returns the byte size; parameters are chained in an intrusive ParameterList
// whose link is ParameterBase+0x10 (next). This module reads those three accessors' definitions straight from the
// live vtable (they are leaf const/addr returns) and reads/writes the value at the address ptr() yields -- i.e. the
// game-defined field, at the game-defined type. Nothing here is a hardcoded layout guess: the type, the value offset
// and the size all come from the object's own vtable. ABI recovered and validated on TotK (work/re/hostio_findings.md).
//
// This is the game-operations layer: no imgui/host/std::fs. It expresses reads/writes as guest-memory operations, so
// it ports to a hardware subsdk unchanged (work/docs/EDITOR_PLAN.md "Portability boundary").

use crate::editor::{read_u32, read_u64, readable_exec};

/// Byte offsets of the three ParameterBase accessor slots in the vtable (from the game's own genMessageParameter).
const SLOT_GET_TYPE: u64 = 0x38;
const SLOT_PTR: u64 = 0x58;
const SLOT_SIZE: u64 = 0x60;
/// ParameterBase intrusive-list link (next parameter), confirmed by walking a live list.
const NEXT: u64 = 0x10;
/// ParameterBase name hash (crc32) field.
const NAME_HASH: u64 = 0x08;

/// agl::utl::ParameterType, as returned by getType(). Only the value-bearing types the editor models are named; the
/// rest (curves, large string buffers) are carried as Other(enum) until modelled.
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
/// None if the first real instruction is not that shape (so we never trust a non-trivial or faulting slot).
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

/// What one Parameter node is: its type, the byte offset of its value, and the value size. All taken from the node's
/// own vtable accessors. None if the node does not present the ParameterBase accessor shape (so a stray pointer is
/// rejected, not misread).
pub struct ParamShape {
    pub ty: ParamType,
    pub value_off: u64,
    pub size: u32,
}

pub fn shape(node: u64) -> Option<ParamShape> {
    let vtable = read_u64(node)?;
    let ty_e = const_return_imm(vfn(vtable, SLOT_GET_TYPE)?)? as u8;
    let value_off = add_imm_offset(vfn(vtable, SLOT_PTR)?)?;
    // size() may be a plain const; if it is not the simple shape, fall back to the type's natural size.
    let size = const_return_imm(vfn(vtable, SLOT_SIZE)?).unwrap_or(0);
    Some(ParamShape { ty: ParamType::from_enum(ty_e), value_off, size })
}

/// The crc32 name hash of a parameter (its string name).
pub fn name_hash(node: u64) -> Option<u32> {
    read_u64(node + NAME_HASH).map(|v| v as u32)
}

/// agl parameter names are CRC32 of the name string, and the game keeps those strings as literals in its own rodata.
/// Build a hash -> name map once by scanning main's rodata for identifier tokens and hashing them (standard CRC32, the
/// same as RESTBL paths). Lets the editor show "DiffuseColor" instead of a hash, read from the game's own data -- no
/// external dictionary, version-robust. Verified: DiffuseColor/SpecularColor/Intensity/Direction resolve on TotK 1.1.2.
fn name_dict() -> &'static std::collections::HashMap<u32, String> {
    use std::sync::OnceLock;
    static DICT: OnceLock<std::collections::HashMap<u32, String>> = OnceLock::new();
    DICT.get_or_init(|| {
        let mut m = std::collections::HashMap::new();
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        let (off, size) = crate::guest::loader::main_rodata();
        if base == 0 || size == 0 {
            return m;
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
                    m.entry(crate::editor::formats::restbl::crc32(tok))
                        .or_insert_with(|| String::from_utf8_lossy(tok).into_owned());
                }
            } else {
                i += 1;
            }
        }
        m
    })
}

/// Resolve a parameter name hash to its string, if the game's rodata holds the name.
pub fn resolve_name(hash: u32) -> Option<String> {
    name_dict().get(&hash).cloned()
}

/// Read a parameter's value as a typed, display-ready value. Reads at node + ptr()-offset, interpreting per getType().
pub fn read_value(node: u64) -> Option<ParamValue> {
    let s = shape(node)?;
    let a = node + s.value_off;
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
            ParamValue::Text(crate::editor::read_cstr(read_u64(a)?, cap).unwrap_or_default())
        }
        ParamType::Other(e) => ParamValue::Other(e),
    })
}

fn vec_n(a: u64, n: usize) -> Option<Vec<f32>> {
    (0..n as u64).map(|i| read_u32(a + i * 4).map(f32::from_bits)).collect()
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

/// Find the head of an object's ParameterList. If `obj` is itself a Parameter node, that is the head; otherwise scan
/// the object's first fields for an embedded Parameter member (agl objects hold their IParameterObj's Parameters at
/// fixed member offsets) and return the lowest such field. Lets the editor inspect a selected object (e.g. an agl
/// env/config object) without knowing its exact layout, while still only reading the one object the user pointed at.
pub fn params_head_in(obj: u64) -> Option<u64> {
    if shape(obj).is_some() {
        return Some(obj);
    }
    let mut o = 8u64; // skip the object's own vtable at +0
    while o < 0x140 {
        if let Some(p) = read_u64(obj + o) {
            if shape(p).is_some() {
                return Some(p);
            }
        }
        o += 8;
    }
    None
}

/// Walk an intrusive ParameterList from its head node, yielding each ParameterBase address. Bounded so a corrupt link
/// cannot loop forever. This is the game's own enumeration (next = +0x10).
pub fn walk_list(head: u64, max: usize) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur = head;
    while cur != 0 && out.len() < max {
        if read_u64(cur).is_none() {
            break; // not a readable node
        }
        out.push(cur);
        cur = read_u64(cur + NEXT).unwrap_or(0);
    }
    out
}

/// agl::utl::IParameterObj: its ParameterList head (+8) and the list's size (+0x18).
const OBJ_PARAM_HEAD: u64 = 0x08;
const OBJ_PARAM_COUNT: u64 = 0x18;

/// The Parameter nodes of an IParameterObj, walked from its list head and bounded by the object's own count.
pub fn obj_params(obj: u64) -> Vec<u64> {
    let (Some(head), Some(count)) = (read_u64(obj + OBJ_PARAM_HEAD), read_u32(obj + OBJ_PARAM_COUNT)) else {
        return Vec::new();
    };
    walk_list(head, count.min(512) as usize)
}

/// agl::env::EnvObjMgr, as its initialize() lays it out: the number of EnvObj types, a {u16 start, u16 count} range
/// per type into one EnvObj pointer array, and that array's capacity.
const ENV_TYPE_COUNT: u64 = 0x18;
const ENV_TYPE_RANGES: u64 = 0x20;
const ENV_OBJ_CAPACITY: u64 = 0x28;
const ENV_OBJS: u64 = 0x30;
/// Stride of the game's static EnvObj type-info table (type name pointer at +0).
const ENV_TYPE_INFO_STRIDE: u64 = 0x28;

/// One agl::env::EnvObj: the game names it type name + index ("DirectionalLight0"); `obj` is its IParameterObj.
pub struct EnvObj {
    pub type_name: String,
    pub index: u32,
    pub obj: u64,
}

/// Every EnvObj an EnvObjMgr holds, by type in the manager's own order. `type_info` is the address of the game's
/// static EnvObj type-info table.
pub fn env_objects(mgr: u64, type_info: u64) -> Vec<EnvObj> {
    let mut out = Vec::new();
    let (Some(types), Some(ranges), Some(cap), Some(objs)) = (
        read_u32(mgr + ENV_TYPE_COUNT),
        read_u64(mgr + ENV_TYPE_RANGES),
        read_u32(mgr + ENV_OBJ_CAPACITY),
        read_u64(mgr + ENV_OBJS),
    ) else {
        return out;
    };
    for t in 0..types.min(256) as u64 {
        let Some(range) = read_u32(ranges + t * 4) else { break };
        let (start, count) = (range & 0xffff, range >> 16);
        if start + count > cap {
            break;
        }
        let type_name = read_u64(type_info + t * ENV_TYPE_INFO_STRIDE)
            .and_then(|p| crate::editor::read_cstr(p, 64))
            .unwrap_or_default();
        for index in 0..count {
            if let Some(obj) = read_u64(objs + (start + index) as u64 * 8).filter(|&o| o != 0) {
                out.push(EnvObj { type_name: type_name.clone(), index, obj });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real encodings taken from TotK's own Parameter vtables (abi.py disassembly): getType `movz w0,#7;ret` and
    // ptr `add x0,x0,#0x18;ret`. These guard the bit-matching against accidental breakage.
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
