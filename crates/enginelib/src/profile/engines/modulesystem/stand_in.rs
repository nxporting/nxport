// The models the game draws PreActors with that have no actor: houses, and what is far away. It places one when it makes
// it, and again only where a whole group of them moves; here one is placed again by itself, as it does those.

use std::sync::OnceLock;

use crate::editor::backend::rotation_matrix;
use crate::editor::{read_f32, read_u32, read_u64, readable, write_u32};

/// A PreActor's model slot, and its instance in each of the two lists of what is drawn.
const PRE_ACTOR_SLOT: u64 = 0x28;
const PRE_ACTOR_INSTANCES: [u64; 2] = [0x30, 0x38];
/// The group it moves with, if any.
const PRE_ACTOR_GROUP: u64 = 0xac;
const NO_GROUP: u32 = 0xffff;
/// A model slot: the model, once it is loaded.
const SLOT_MODEL: u64 = 0x8;
const SLOT_FLAGS: u64 = 0x3c;
const SLOT_LOADED: u32 = 1 << 17;
/// What a PreActor has of its instance: the PreActor, the instance.
const HANDLE_INSTANCE: u64 = 0x8;
/// An instance: its matrix (3x4, by rows), its scale, its flags: shown, and moved.
const INSTANCE_MATRIX: u64 = 0x30;
const INSTANCE_SCALE: u64 = 0x60;
const INSTANCE_FLAGS: u64 = 0x90;
const INSTANCE_SHOWN: u16 = 1 << 0;
const INSTANCE_MOVED: u16 = 1 << 1;
/// A model: where it is drawn many times at once, what that is drawn with; its unit, with a size; its flags; and the
/// method that places the one it is.
const MODEL_INSTANCED: u64 = 0x40;
const MODEL_UNIT: u64 = 0x58;
const UNIT_SIZE: u64 = 0xc;
const MODEL_FLAGS: u64 = 0x354;
const MODEL_METHOD_PLACE: u64 = 0x2a8;

/// What a slot's drawn model has: its flags (shown), and what it is drawn many times at once with, if it is.
const DRAWN_FLAGS: u64 = 0x8;
const DRAWN_SHOWN: u32 = 1 << 0;

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// Places one of a model drawn many times: (instance, unit, what it is drawn with, flag, float size)
    pub place_instanced: usize,
    /// A model slot's model, if it is drawn.
    pub drawn_model: usize,
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();

pub fn install(addrs: Addrs) {
    let _ = ADDRS.set(addrs);
}

/// A PreActor's model and instances.
fn drawn(pre_actor: u64) -> Option<(u64, Vec<u64>)> {
    let slot = read_u64(pre_actor + PRE_ACTOR_SLOT).filter(|&s| s != 0)?;
    if read_u32(slot + SLOT_FLAGS)? & SLOT_LOADED == 0 {
        return None;
    }
    let model = read_u64(read_u64(slot + SLOT_MODEL)?).filter(|&m| m != 0)?;
    let instances = PRE_ACTOR_INSTANCES
        .into_iter()
        .filter_map(|at| {
            let handle = read_u64(pre_actor + at).filter(|&h| h != 0 && read_u64(h) == Some(pre_actor))?;
            read_u64(handle + HANDLE_INSTANCE).filter(|&i| i != 0 && readable(i, INSTANCE_FLAGS + 2))
        })
        .collect();
    Some((model, instances))
}

/// An instance's uniform block (the object that binds it) and which of the block's slots is its own: a slot, and the row
/// the slot is counted in (slot = bits 0..2 + bits 2..4 x row).
const INSTANCE_BLOCK: u64 = 0x10;
const INSTANCE_SLOT: u64 = 0x92;
const INSTANCE_ROW: u64 = 0x7a;
/// A uniform block: its memory, the size of one slot, slots per buffer, its buffers (count in the low four bits, the one in
/// use in the high four), and its method giving the alignment of a slot.
const BLOCK_MEMORY: u64 = 0x78;
const BLOCK_SLOT_SIZE: u64 = 0x38;
const BLOCK_SLOTS: u64 = 0x40;
const BLOCK_BUFFERS: u64 = 0x42;
const BLOCK_METHOD_ALIGNMENT: u64 = 0x20;

/// A model's block of what it is drawn many times at once with: its instances (array and count); an instance's PreActor.
const INSTANCED_LIST: u64 = 0x10;
const INSTANCED_COUNT: u64 = 0x22;
const INSTANCE_PRE_ACTOR: u64 = 0x18;

/// The PreActors a model drawn many times at once is drawn for: its instances' own.
pub fn copies_of(model: u64) -> Vec<u64> {
    let Some(block) = read_u64(model + MODEL_INSTANCED).filter(|&b| b != 0 && readable(b, INSTANCED_COUNT + 2)) else { return Vec::new() };
    let (Some(list), Some(count)) = (read_u64(block + INSTANCED_LIST), read_u32(block + INSTANCED_COUNT).map(|v| v as u16 as u64)) else {
        return Vec::new();
    };
    (0..count)
        .filter_map(|k| read_u64(list + k * 8))
        .filter_map(|instance| read_u64(instance + INSTANCE_PRE_ACTOR).filter(|&p| p != 0))
        .collect()
}

/// Where the uniform blocks a PreActor's own instances are drawn with lie, in every buffer: a model drawn many times at
/// once binds each instance's own before drawing it (main+0x887400), so its draws of this PreActor are those that bind one.
pub fn uniform_blocks(pre_actor: u64) -> Vec<u64> {
    let Some((_, instances)) = drawn(pre_actor) else { return Vec::new() };
    let mut out = Vec::new();
    for instance in instances {
        let Some(block) = read_u64(instance + INSTANCE_BLOCK).filter(|&b| b != 0 && readable(b, BLOCK_MEMORY + 8)) else { continue };
        let Some(method) = read_u64(block).and_then(|vt| read_u64(vt + BLOCK_METHOD_ALIGNMENT)).filter(|&m| crate::editor::readable_exec(m as usize)) else { continue };
        // SAFETY: a live uniform block's own method.
        let align = unsafe { crate::guest::call(method as usize, &[block]) }.max(1);
        let (Some(memory), Some(size), Some(slots), Some(buffers)) = (
            read_u64(block + BLOCK_MEMORY),
            read_u32(block + BLOCK_SLOT_SIZE),
            read_u32(block + BLOCK_SLOTS).map(|v| v as u16 as u64),
            read_u32(block + BLOCK_BUFFERS).map(|v| v as u8),
        ) else {
            continue;
        };
        let (Some(slot), Some(row)) = (read_u32(instance + INSTANCE_SLOT).map(|v| v as u8 as u64), read_u32(instance + INSTANCE_ROW).map(|v| v as u16 as u64)) else { continue };
        let stride = (size as u64).div_ceil(align) * align;
        let index = (slot & 3) + (slot >> 2 & 3) * row;
        let last = ((buffers & 0xf) as u64).saturating_sub(1).max((buffers >> 4) as u64);
        out.extend((0..=last).map(|buffer| memory + stride * (index + slots * buffer)));
    }
    out
}

/// A model's bounding sphere, of its own space: what it is placed by has it.
const UNIT_CENTER: u64 = 0x0;

/// The spheres around the models a PreActor is drawn with, where it is: centre and radius each.
pub fn spheres(pre_actor: u64) -> Vec<([f32; 3], f32)> {
    let Some(p) = super::pre_actor::read(pre_actor) else { return Vec::new() };
    let t = p.transform;
    let at = p.position.unwrap_or(t.position);
    let r = rotation_matrix(t.rotation);
    let of = |model: u64| {
        let unit = read_u64(model + MODEL_UNIT).filter(|&u| u != 0 && readable(u, UNIT_SIZE + 4))?;
        // SAFETY: checked to be readable.
        let [x, y, z, size] = unsafe { *((unit + UNIT_CENTER) as *const [f32; 4]) };
        let c = [x * t.scale[0], y * t.scale[1], z * t.scale[2]];
        let center = [0, 1, 2].map(|k| at[k] + r[k * 3] * c[0] + r[k * 3 + 1] * c[1] + r[k * 3 + 2] * c[2]);
        let radius = size * t.scale.into_iter().fold(0.0, f32::max);
        (radius.is_finite() && radius > 0.0 && center.iter().all(|v| v.is_finite())).then_some((center, radius))
    };
    super::drawn_object::units(pre_actor).filter_map(of).collect()
}

/// Draws the PreActor where it is placed now. On the game's main thread.
pub fn place(pre_actor: u64) {
    if read_u32(pre_actor + PRE_ACTOR_GROUP).is_none_or(|g| g & 0xffff != NO_GROUP) {
        return;
    }
    let (Some((model, instances)), Some(p)) = (drawn(pre_actor), super::pre_actor::read(pre_actor)) else { return };
    let (r, [x, y, z]) = (rotation_matrix(p.transform.rotation), p.transform.position);
    let matrix = [r[0], r[1], r[2], x, r[3], r[4], r[5], y, r[6], r[7], r[8], z];
    let Some(instanced) = read_u64(model + MODEL_INSTANCED) else { return };
    for instance in instances {
        // SAFETY: a live instance, checked to be this PreActor's, and its model's own method, between two frames.
        unsafe {
            *((instance + INSTANCE_MATRIX) as *mut [f32; 12]) = matrix;
            *((instance + INSTANCE_SCALE) as *mut [f32; 3]) = p.transform.scale;
            *((instance + INSTANCE_FLAGS) as *mut u16) |= INSTANCE_MOVED;
            if instanced == 0 {
                let method = read_u64(model).and_then(|v| read_u64(v + MODEL_METHOD_PLACE));
                if let Some(method) = method.filter(|&m| crate::editor::readable_exec(m as usize)) {
                    let args = [model, matrix.as_ptr() as u64, instance + INSTANCE_SCALE];
                    crate::guest::call(method as usize, &args);
                }
            } else if let (Some(a), Some(unit)) = (ADDRS.get(), read_u64(model + MODEL_UNIT)) {
                let Some(size) = read_f32(unit + UNIT_SIZE) else { continue };
                let flag = read_u32(model + MODEL_FLAGS).unwrap_or(0) >> 7 & 1;
                let base = crate::guest::exec::crash_handler::get_guest_base();
                let args = [instance, unit, instanced + MODEL_INSTANCED, flag as u64];
                crate::guest::call_with_f32s(base + a.place_instanced, &args, &[size]);
            }
        }
    }
}

/// Draws the PreActor's model, or no more, before the game comes round to it. On the game's main thread.
pub fn show(pre_actor: u64, on: bool) {
    let (Some(a), Some((_, instances))) = (ADDRS.get(), drawn(pre_actor)) else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let Some(slot) = read_u64(pre_actor + PRE_ACTOR_SLOT) else { return };
    // SAFETY: as in place.
    unsafe {
        let model = crate::guest::call(base + a.drawn_model, &[slot]);
        if model == 0 {
            return;
        }
        for instance in instances {
            let flags = (instance + INSTANCE_FLAGS) as *mut u16;
            *flags = if on { *flags | INSTANCE_SHOWN } else { *flags & !INSTANCE_SHOWN };
        }
        // One drawn many times at once is hidden by its instance alone.
        if let Some(f) = read_u32(model + DRAWN_FLAGS).filter(|_| on || read_u64(model + MODEL_INSTANCED) == Some(0)) {
            write_u32(model + DRAWN_FLAGS, if on { f | DRAWN_SHOWN } else { f & !DRAWN_SHOWN });
        }
    }
}
