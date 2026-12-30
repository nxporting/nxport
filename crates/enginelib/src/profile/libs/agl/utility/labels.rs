// The labels and widget metadata ("Min=0,Max=8") the original editor showed for agl parameters. Retail builds keep
// only a parameter's name hash, but the constructor calls still pass the name, label and meta literals, so they are
// read back from a main module's code: the running game's first, then the main module of another game's dump the user
// names (Files > editor labels), then our own English labels and ranges.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use crate::profile::libs::sead::codec::hash_crc32::calc_hash;
use crate::guest::nso::Nso;

/// How the editor presents one parameter.
#[derive(Default)]
pub struct ParamText {
    pub label: Option<String>,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

/// The label and range of the parameter whose name hashes to `hash`, from the first source that has them.
pub fn lookup(hash: u32) -> ParamText {
    let mut out = ParamText::default();
    for table in [running_game(), other_game()] {
        if let Some((label, meta)) = table.get(&hash) {
            out.label.get_or_insert_with(|| label.clone());
            let (min, max) = parse_range(meta);
            out.min = out.min.or(min);
            out.max = out.max.or(max);
        }
    }
    if let Some(&(_, label, min, max)) = FALLBACK.iter().find(|(name, ..)| calc_hash(name.as_bytes()) == hash) {
        out.label.get_or_insert_with(|| label.to_string());
        out.min = out.min.or(min);
        out.max = out.max.or(max);
    }
    out
}

fn running_game() -> &'static HashMap<u32, (String, String)> {
    static T: OnceLock<HashMap<u32, (String, String)>> = OnceLock::new();
    T.get_or_init(|| from_main(&crate::game::exefs_file("main")))
}

fn other_game() -> &'static HashMap<u32, (String, String)> {
    static T: OnceLock<HashMap<u32, (String, String)>> = OnceLock::new();
    T.get_or_init(|| {
        crate::settings::get()
            .files
            .editor_labels_dir
            .as_ref()
            .map(|d| from_main(&d.join("ExeFS").join("main")))
            .unwrap_or_default()
    })
}

/// "Min=0, Max=8" -> (0, 8); keys the game formats at run time ("%5.1f") do not parse and are left out.
fn parse_range(meta: &str) -> (Option<f32>, Option<f32>) {
    let (mut min, mut max) = (None, None);
    for kv in meta.split(',') {
        let Some((k, v)) = kv.split_once('=') else { continue };
        let v = v.trim().parse::<f32>().ok();
        match k.trim().to_ascii_lowercase().as_str() {
            "min" => min = v,
            "max" => max = v,
            _ => {}
        }
    }
    (min, max)
}

/// name hash -> (label, meta) of every agl Parameter constructor call in a main module's code.
fn from_main(path: &Path) -> HashMap<u32, (String, String)> {
    let started = std::time::Instant::now();
    let nso = match Nso::read(path) {
        Ok(nso) => nso,
        Err(e) => {
            println!("[editor] parameter labels: {e}");
            return HashMap::new();
        }
    };
    let mut counts: HashMap<u32, HashMap<(String, String), u32>> = HashMap::new();
    for (name, label, meta) in constructor_calls(&nso) {
        *counts.entry(calc_hash(name.as_bytes())).or_default().entry((label, meta)).or_default() += 1;
    }
    // A parameter constructed in several places keeps its most common label (and a meta, where any call has one).
    println!("[editor] parameter labels: {} from {} ({} ms)", counts.len(), path.display(), started.elapsed().as_millis());
    counts
        .into_iter()
        .map(|(hash, uses)| {
            let meta = uses.keys().find(|(_, m)| !m.is_empty()).map(|(_, m)| m.clone()).unwrap_or_default();
            let ((label, _), _) = uses.into_iter().max_by_key(|(_, n)| *n).unwrap();
            (hash, (label, meta))
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Reg {
    /// An address formed with adrp / add.
    Addr(u64),
    /// The address of a stack slot (base register 29 or 31, offset).
    Slot(u8, i64),
}

/// The (name, label, meta) a call passes when it constructs a Parameter. Each call (bl) is preceded by building its
/// sead::SafeString arguments on the stack: string addresses formed with adrp / add, stored to stack slots (a bare
/// pointer, or {vtable, pointer} in older sead), and the argument registers set to those slots. Two calling shapes
/// carry them: an inlined Parameter constructor (x2 name, x3 label, x4 meta) and ParameterBase::initializeListNode
/// (x1 name, x2 label, x3 meta).
fn constructor_calls(nso: &Nso) -> Vec<(String, String, String)> {
    const WINDOW: usize = 40;
    let text = &nso.text.data;
    let text_va = nso.text.mem_off as u64;
    let words: Vec<u32> = text.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
    let string_at = |va: u64| -> Option<String> {
        let seg = [&nso.ro, &nso.data]
            .into_iter()
            .find(|s| va >= s.mem_off as u64 && va < (s.mem_off + s.data.len()) as u64)?;
        let bytes = &seg.data[(va - seg.mem_off as u64) as usize..];
        let end = bytes.iter().take(200).position(|&b| b == 0)?;
        let s = std::str::from_utf8(&bytes[..end]).ok()?;
        (!s.is_empty() && s.chars().all(|c| c >= ' ')).then(|| s.to_string())
    };
    let identifier = |s: &str| {
        let mut c = s.chars();
        c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
            && c.all(|ch| ch.is_ascii_alphanumeric() || "_[].".contains(ch))
    };
    let mut out = Vec::new();
    for k in WINDOW..words.len() {
        if words[k] & 0xFC00_0000 != 0x9400_0000 {
            continue;
        }
        let mut regs: [Option<Reg>; 32] = [None; 32];
        let mut slots: HashMap<(u8, i64), u64> = HashMap::new();
        for j in k - WINDOW..k {
            let y = words[j];
            let pc = text_va + j as u64 * 4;
            let rd = (y & 31) as usize;
            let rn = ((y >> 5) & 31) as u8;
            let stack = rn == 29 || rn == 31;
            if y & 0x9F00_0000 == 0x9000_0000 {
                // adrp
                let mut imm = (((y >> 29) & 3) | (((y >> 5) & 0x7FFFF) << 2)) as i64;
                if imm & (1 << 20) != 0 {
                    imm -= 1 << 21;
                }
                regs[rd] = Some(Reg::Addr(((pc & !0xFFF) as i64 + (imm << 12)) as u64));
            } else if y & 0xFF80_0000 == 0x9100_0000 {
                // add xd, xn, #imm
                let imm = ((y >> 10) & 0xFFF) as i64;
                regs[rd] = if stack {
                    Some(Reg::Slot(rn, imm))
                } else if let Some(Reg::Addr(a)) = regs[rn as usize] {
                    Some(Reg::Addr(a + imm as u64))
                } else {
                    None
                };
            } else if y & 0xFF80_0000 == 0xD100_0000 && stack {
                // sub xd, sp/fp, #imm
                regs[rd] = Some(Reg::Slot(rn, -(((y >> 10) & 0xFFF) as i64)));
            } else if y & 0xFFC0_0000 == 0xF900_0000 {
                // str xt, [xn, #imm*8]
                if let (true, Some(Reg::Addr(a))) = (stack, regs[rd]) {
                    slots.insert((rn, ((y >> 10) & 0xFFF) as i64 * 8), a);
                }
            } else if y & 0xFFE0_0C00 == 0xF800_0000 {
                // stur xt, [xn, #simm9]
                let mut off = ((y >> 12) & 0x1FF) as i64;
                if off & 0x100 != 0 {
                    off -= 0x200;
                }
                if let (true, Some(Reg::Addr(a))) = (stack, regs[rd]) {
                    slots.insert((rn, off), a);
                }
            } else if y & 0xFFC0_0000 == 0xA900_0000 {
                // stp xt, xt2, [xn, #imm*8]
                let mut off = ((y >> 15) & 0x7F) as i64;
                if off & 0x40 != 0 {
                    off -= 0x80;
                }
                for (r, o) in [(rd, off * 8), (((y >> 10) & 31) as usize, off * 8 + 8)] {
                    if let (true, Some(Reg::Addr(a))) = (stack, regs[r]) {
                        slots.insert((rn, o), a);
                    }
                }
            } else if y & 0x7C00_0000 == 0x1400_0000 || y & 0xFFFF_FC1F == 0xD63F_0000 {
                // b / bl / blr: the callee may change every caller-saved register
                regs[..19].fill(None);
            } else if !((y & 0x0A00_0000) == 0x0800_0000 && (y >> 22) & 1 == 0) {
                // anything but a store overwrites its destination register
                regs[rd] = None;
            }
        }
        // A SafeString argument: the string pointer in its slot, or 8 bytes in (after a vtable).
        let arg = |r: usize| -> Option<String> {
            let Some(Reg::Slot(base, off)) = regs[r] else { return None };
            [0, 8].into_iter().find_map(|o| slots.get(&(base, off + o)).and_then(|&a| string_at(a)))
        };
        for (n, l, m) in [(2, 3, 4), (1, 2, 3)] {
            if let (Some(name), Some(label)) = (arg(n), arg(l)) {
                if identifier(&name) {
                    out.push((name, label, arg(m).unwrap_or_default()));
                    break;
                }
            }
        }
    }
    out
}

/// Our own labels (and, where the game's editor gave one, its range) for the agl environment parameters.
const FALLBACK: &[(&str, &str, Option<f32>, Option<f32>)] = &[
    ("enable", "Enabled", None, None),
    ("name", "Name", None, None),
    ("group", "Group", None, None),
    ("DiffuseColor", "Diffuse color", None, None),
    ("SpecularColor", "Specular color", None, None),
    ("Intensity", "Intensity", Some(0.0), Some(8.0)),
    ("Direction", "Direction", None, None),
    ("SkyColor", "Sky color", None, None),
    ("GroundColor", "Ground color", None, None),
    ("Color", "Color", None, None),
    ("ColorOffset", "Color offset", None, None),
    ("Position", "Position", None, None),
    ("Up", "Up vector", None, None),
    ("ProjectionMode", "Projection mode", None, None),
    ("Near", "Near plane", None, None),
    ("Far", "Far plane", None, None),
    ("Fovy", "Vertical field of view", None, None),
    ("Aspect", "Aspect ratio", None, None),
    ("Top", "Top (orthographic)", None, None),
    ("Bottom", "Bottom (orthographic)", None, None),
    ("Left", "Left (orthographic)", None, None),
    ("Right", "Right (orthographic)", None, None),
    ("DistDamp", "Distance falloff", None, None),
    ("Angle", "Cone angle", Some(0.01), Some(3.14)),
    ("AngleDamp", "Angle falloff", Some(0.0), Some(5.0)),
    ("Length", "Length", None, None),
    ("Radius", "Radius", None, None),
    ("RadiusOffset", "Radius offset", None, None),
    ("InnerRadius", "Inner radius", None, None),
    ("IsEnableSpecular", "Specular enabled", None, None),
    ("IsSpecColIsDiffCol", "Specular color follows diffuse", None, None),
    ("IsEnableTexture", "Texture enabled", None, None),
    ("ModelName", "Model name", None, None),
    ("BonePrefix", "Bone prefix", None, None),
    ("LightType", "Light type", None, None),
    ("AnmType", "Animation type", None, None),
    ("Specular", "Specular", None, None),
    ("IndvSpecCol", "Separate specular color", None, None),
    ("CycleA", "Flicker cycle A", None, None),
    ("CycleB", "Flicker cycle B", None, None),
    ("CycleAR", "Flicker cycle A (random)", None, None),
    ("CycleBR", "Flicker cycle B (random)", None, None),
    ("DampParam", "Falloff", None, None),
    ("Offset", "Offset", None, None),
    ("IsOffsetWorld", "Offset in world space", None, None),
    ("IsFollowDir", "Follows direction", None, None),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_parse_as_the_game_writes_them() {
        assert_eq!(parse_range("Min=0,Max=8"), (Some(0.0), Some(8.0)));
        assert_eq!(parse_range("Min = 1.0, Max = 4.0"), (Some(1.0), Some(4.0)));
        assert_eq!(parse_range("Min=1"), (Some(1.0), None));
        assert_eq!(parse_range("Min=%5.1f,Max=%5.1f,Menu=True"), (None, None));
        assert_eq!(parse_range(""), (None, None));
    }
}
