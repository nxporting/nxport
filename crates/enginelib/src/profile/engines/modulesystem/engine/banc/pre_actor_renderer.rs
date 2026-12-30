// PreActor drawing: how the game draws PreActors that have no actor (actor types with UsePreActorRenderer: houses, and
// what is far away): each PreActor's model slot, its instances in the two lists of what is drawn, and their uniform
// blocks. The game places one when it makes it, and again only where a whole group moves; place places one by itself.
// The binary does not name the classes involved.

use super::pre_actor::{floats, PreActor};
use crate::profile::libs::phive::static_compound::StaticCompoundSet;
use crate::guest::memory::{read_f32, read_u32, read_u64, write_u32};
use crate::profile::given::Given;

/// The model a PreActor is drawn with, once it is loaded: the game's own query of its model slot.
pub fn model(pre_actor: u64) -> Option<u64> {
    let a = AT.get()?;
    let slot = read_u64(pre_actor + l().pre_actor_slot).filter(|&s| s != 0)?;
    let base = crate::guest::loader::main_base();
    // SAFETY: the game's query of a live slot; it only reads.
    Some(unsafe { crate::guest::call(base + a.drawn_model, &[slot]) }).filter(|&m| m != 0)
}

/// A PreActor's model and instances, once its model is loaded.
fn drawn(pre_actor: u64) -> Option<(u64, Vec<u64>)> {
    let model = model(pre_actor)?;
    let instances = [l().pre_actor_instance_first, l().pre_actor_instance_second]
        .into_iter()
        .filter_map(|at| {
            let handle = read_u64(pre_actor + at).filter(|&h| h != 0 && read_u64(h) == Some(pre_actor))?;
            read_u64(handle + l().handle_instance).filter(|&i| i != 0)
        })
        .collect();
    Some((model, instances))
}

/// The PreActors a model drawn many times at once is drawn for: its instances' own.
pub fn copies_of(model: u64) -> Vec<u64> {
    let Some(block) = read_u64(model + l().model_instanced).filter(|&b| b != 0) else { return Vec::new() };
    let (Some(list), Some(count)) = (read_u64(block + l().instanced_list), read_u32(block + l().instanced_count).map(|v| v as u16 as u64)) else {
        return Vec::new();
    };
    (0..count)
        .filter_map(|k| read_u64(list + k * 8))
        .filter_map(|instance| read_u64(instance + l().instance_pre_actor).filter(|&p| p != 0))
        .collect()
}

/// Where the uniform blocks a PreActor's own instances are drawn with lie, in every buffer: a model drawn many times at
/// once binds each instance's own before drawing it (TotK 1.1.2 main+0x887400), so its draws of this PreActor are those that bind one.
pub fn uniform_blocks(pre_actor: u64) -> Vec<u64> {
    let Some((_, instances)) = drawn(pre_actor) else { return Vec::new() };
    let mut out = Vec::new();
    for instance in instances {
        let Some(block) = read_u64(instance + l().instance_block).filter(|&b| b != 0) else { continue };
        let Some(method) = crate::guest::memory::method(block, l().block_method_alignment) else { continue };
        // SAFETY: a live uniform block's own method.
        let align = unsafe { crate::guest::call(method, &[block]) }.max(1);
        let (Some(memory), Some(size), Some(slots), Some(buffers)) = (
            read_u64(block + l().block_memory),
            read_u32(block + l().block_slot_size),
            read_u32(block + l().block_slots).map(|v| v as u16 as u64),
            read_u32(block + l().block_buffers).map(|v| v as u8),
        ) else {
            continue;
        };
        let (Some(slot), Some(row)) = (read_u32(instance + l().instance_slot).map(|v| v as u8 as u64), read_u32(instance + l().instance_row).map(|v| v as u16 as u64)) else { continue };
        let stride = (size as u64).div_ceil(align) * align;
        let index = (slot & 3) + (slot >> 2 & 3) * row;
        let last = ((buffers & 0xf) as u64).saturating_sub(1).max((buffers >> 4) as u64);
        out.extend((0..=last).map(|buffer| memory + stride * (index + slots * buffer)));
    }
    out
}

/// The spheres around the models a PreActor is drawn with, where it is: centre and radius each.
pub fn spheres(pre_actor: u64) -> Vec<([f32; 3], f32)> {
    let Some((m, scale)) = placed(pre_actor) else { return Vec::new() };
    let at = PreActor(pre_actor).actor_position().unwrap_or([m[3], m[7], m[11]]);
    let of = |model: u64| {
        let unit = read_u64(model + l().model_unit).filter(|&u| u != 0)?;
        // SAFETY: a loaded model's unit.
        let [x, y, z, size] = unsafe { *((unit + l().unit_center) as *const [f32; 4]) };
        let c = [x * scale[0], y * scale[1], z * scale[2]];
        let center = [0, 1, 2].map(|k| at[k] + m[k * 4] * c[0] + m[k * 4 + 1] * c[1] + m[k * 4 + 2] * c[2]);
        let radius = size * scale.into_iter().fold(0.0, f32::max);
        (radius.is_finite() && radius > 0.0 && center.iter().all(|v| v.is_finite())).then_some((center, radius))
    };
    crate::profile::engines::modulesystem::engine::model::drawn_object::units(pre_actor).filter_map(of).collect()
}

/// Every PreActor drawn from `unit`'s slot with it as its model (a type's model is shared by all its PreActors).
pub fn drawn_with(unit: u64) -> Vec<u64> {
    use crate::guest::memory::load;
    if AT.get().is_none() {
        return Vec::new();
    }
    let Some(slot) = read_u64(unit + l().unit_slot).filter(|&s| s != 0) else { return Vec::new() };
    let Some(mgr) = crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr::instance() else { return Vec::new() };
    // SAFETY: PlacementMgr's own arrays, read on its game thread.
    mgr.slots()
        .pre_actors()
        .filter(|&p| unsafe { load::<u64>(p + l().pre_actor_slot) } == slot)
        .filter(|&p| crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor(p).hash().is_some() && model(p) == Some(unit))
        .collect()
}

/// The matrix (3x4, by rows) and the scale the PreActor is drawn with. On the game's main thread.
fn placed(pre_actor: u64) -> Option<([f32; 12], [f32; 3])> {
    let a = AT.get()?;
    let p = PreActor(pre_actor);
    let (_, _, scale) = p.matrices()?;
    let type_scale: [f32; 3] = floats(p.actor_type()? + a.type_scale)?;
    let groups = StaticCompoundSet::owner().and_then(|o| read_u64(o + a.moving_groups)).unwrap_or(0);
    let mut matrix = [0f32; 12];
    let call = crate::guest::loader::main_base() + a.placed_matrix;
    // SAFETY: the game's own function on a live PreActor; it writes the matrix only.
    unsafe { crate::guest::call(call, &[matrix.as_mut_ptr() as u64, pre_actor, groups]) };
    Some((matrix, std::array::from_fn(|k| scale[k] * type_scale[k])))
}

/// Draws the PreActor where it is placed now, as the game does when it makes it. On the game's main thread.
pub fn place(pre_actor: u64) {
    let (Some((model, instances)), Some((matrix, scale))) = (drawn(pre_actor), placed(pre_actor)) else { return };
    let Some(instanced) = read_u64(model + l().model_instanced) else { return };
    for instance in instances {
        // SAFETY: a live instance, checked to be this PreActor's, and its model's own method, between two frames.
        unsafe {
            *((instance + l().instance_matrix) as *mut [f32; 12]) = matrix;
            *((instance + l().instance_scale) as *mut [f32; 3]) = scale;
            *((instance + l().instance_flags) as *mut u16) |= l().instance_moved;
            if instanced == 0 {
                if let Some(place) = crate::guest::memory::method(model, l().model_method_place) {
                    crate::guest::call(place, &[model, matrix.as_ptr() as u64, instance + l().instance_scale]);
                }
            } else if let (Some(a), Some(unit)) = (AT.get(), read_u64(model + l().model_unit)) {
                let Some(size) = read_f32(unit + l().unit_size) else { continue };
                let flag = read_u32(model + l().model_flags).unwrap_or(0) >> 7 & 1;
                let base = crate::guest::loader::main_base();
                let args = [instance, unit, instanced + l().model_instanced, flag as u64];
                crate::guest::call_with_f32s(base + a.place_instanced, &args, &[size]);
            }
        }
    }
}

/// Whether the game draws the PreActor's model now (any of its instances is shown).
pub fn shown(pre_actor: u64) -> bool {
    drawn(pre_actor).is_some_and(|(_, instances)| {
        instances.iter().any(|&i| read_u32(i + l().instance_flags).is_some_and(|f| f as u16 & l().instance_shown != 0))
    })
}

/// Draws the PreActor's model, or no more, before the game comes round to it. On the game's main thread.
pub fn show(pre_actor: u64, on: bool) {
    let Some((model, instances)) = drawn(pre_actor) else { return };
    // SAFETY: as in place.
    unsafe {
        for instance in instances {
            let flags = (instance + l().instance_flags) as *mut u16;
            *flags = if on { *flags | l().instance_shown } else { *flags & !l().instance_shown };
        }
        // One drawn many times at once is hidden by its instance alone.
        if let Some(f) = read_u32(model + l().drawn_flags).filter(|_| on || read_u64(model + l().model_instanced) == Some(0)) {
            write_u32(model + l().drawn_flags, if on { f | l().drawn_shown } else { f & !l().drawn_shown });
        }
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// A PreActor's model slot, and its instance in each of the two lists of what is drawn.
    pub pre_actor_slot: u64,
    pub pre_actor_instance_first: u64,
    pub pre_actor_instance_second: u64,
    /// An actor type's own scale, which the placement's is multiplied by.
    pub type_scale: u64,
    /// The groups that carry PreActors as they move, in what owns the static compound sets.
    pub moving_groups: u64,
    /// What a PreActor has of its instance: the PreActor, the instance.
    pub handle_instance: u64,
    /// An instance: its matrix (3x4, by rows), its scale, its flags: shown, and moved.
    pub instance_matrix: u64,
    pub instance_scale: u64,
    pub instance_flags: u64,
    pub instance_shown: u16,
    pub instance_moved: u16,
    /// A model: where it is drawn many times at once, what that is drawn with; its unit, with a size; its flags; and the
    /// method that places the one it is.
    pub model_instanced: u64,
    pub model_unit: u64,
    pub unit_size: u64,
    pub model_flags: u64,
    pub model_method_place: u64,
    /// A model drawn for one PreActor: its slot.
    pub unit_slot: u64,
    /// What a slot's drawn model has: its flags (shown), and what it is drawn many times at once with, if it is.
    pub drawn_flags: u64,
    pub drawn_shown: u32,
    /// An instance's uniform block (the object that binds it) and which of the block's slots is its own: a slot, and the row
    /// the slot is counted in (slot = bits 0..2 + bits 2..4 x row).
    pub instance_block: u64,
    pub instance_slot: u64,
    pub instance_row: u64,
    /// A uniform block: its memory, the size of one slot, slots per buffer, its buffers (count in the low four bits, the one in
    /// use in the high four), and its method giving the alignment of a slot.
    pub block_memory: u64,
    pub block_slot_size: u64,
    pub block_slots: u64,
    pub block_buffers: u64,
    pub block_method_alignment: u64,
    /// A model's block of what it is drawn many times at once with: its instances (array and count); an instance's PreActor.
    pub instanced_list: u64,
    pub instanced_count: u64,
    pub instance_pre_actor: u64,
    /// A model's bounding sphere, of its own space: what it is placed by has it.
    pub unit_center: u64,
    /// Where a PreActor is drawn, carried by the group it moves with: (matrix out, PreActor, groups)
    pub placed_matrix: usize,
    /// Places one of a model drawn many times: (instance, unit, what it is drawn with, flag, float size)
    pub place_instanced: usize,
    /// A model slot's model, once it is loaded and may be drawn (0 before).
    pub drawn_model: usize,
}

pub static AT: Given<At> = Given::new();

fn l() -> &'static At {
    AT.get().expect("pre_actor_renderer: not given")
}
