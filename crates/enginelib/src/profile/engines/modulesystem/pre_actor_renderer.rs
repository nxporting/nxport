// PreActor drawing: how the game draws PreActors that have no actor (actor types with UsePreActorRenderer: houses, and
// what is far away): each PreActor's model slot, its instances in the two lists of what is drawn, and their uniform
// blocks. The game places one when it makes it, and again only where a whole group moves; place places one by itself.
// The binary does not name the classes involved.

use crate::profile::engines::modulesystem::editor::objects::rotation_matrix;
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

/// Where the uniform blocks a PreActor's own instances are drawn with lie, in every buffer: a model drawn many times at
/// once binds each instance's own before drawing it (main+0x887400), so its draws of this PreActor are those that bind one.
pub fn uniform_blocks(pre_actor: u64) -> Vec<u64> {
    let Some((_, instances)) = drawn(pre_actor) else { return Vec::new() };
    instances.into_iter().flat_map(instance_blocks).collect()
}

/// The PreActor an instance was placed for, if any.
pub fn pre_actor_of(instance: u64) -> Option<u64> {
    read_u64(instance + l().instance_pre_actor).filter(|&p| p != 0)
}

/// Where one instance's own uniform block lies, in every buffer.
pub fn instance_blocks(instance: u64) -> Vec<u64> {
    let Some(block) = read_u64(instance + l().instance_block).filter(|&b| b != 0) else { return Vec::new() };
    let Some(method) = read_u64(block).and_then(|vt| read_u64(vt + l().block_method_alignment)).filter(|&m| crate::guest::memory::readable_exec(m as usize)) else { return Vec::new() };
    // SAFETY: a live uniform block's own method.
    let align = unsafe { crate::guest::call(method as usize, &[block]) }.max(1);
    let (Some(memory), Some(size), Some(slots), Some(buffers)) = (
        read_u64(block + l().block_memory),
        read_u32(block + l().block_slot_size),
        read_u32(block + l().block_slots).map(|v| v as u16 as u64),
        read_u32(block + l().block_buffers).map(|v| v as u8),
    ) else {
        return Vec::new();
    };
    let (Some(slot), Some(row)) = (read_u32(instance + l().instance_slot).map(|v| v as u8 as u64), read_u32(instance + l().instance_row).map(|v| v as u16 as u64)) else { return Vec::new() };
    let stride = (size as u64).div_ceil(align) * align;
    let index = (slot & 3) + (slot >> 2 & 3) * row;
    let last = ((buffers & 0xf) as u64).saturating_sub(1).max((buffers >> 4) as u64);
    (0..=last).map(|buffer| memory + stride * (index + slots * buffer)).collect()
}

/// The instances of a model drawn many times at once.
pub fn instances_of(model: u64) -> Vec<u64> {
    let Some(block) = read_u64(model + l().model_instanced).filter(|&b| b != 0) else { return Vec::new() };
    let (Some(list), Some(count)) = (read_u64(block + l().instanced_list), read_u32(block + l().instanced_count).map(|v| v as u16 as u64)) else {
        return Vec::new();
    };
    (0..count).filter_map(|k| read_u64(list + k * 8).filter(|&i| i != 0)).collect()
}

/// The spheres around the models a PreActor is drawn with, where it is: centre and radius each.
pub fn spheres(pre_actor: u64) -> Vec<([f32; 3], f32)> {
    if AT.get().is_none() {
        return Vec::new();
    }
    let Some(p) = crate::profile::engines::modulesystem::pre_actor::PreActor(pre_actor).read() else { return Vec::new() };
    let t = p.transform;
    let at = p.position.unwrap_or(t.position);
    let r = rotation_matrix(t.rotation);
    let of = |model: u64| {
        let unit = read_u64(model + l().model_unit).filter(|&u| u != 0)?;
        // SAFETY: a loaded model's unit.
        let [x, y, z, size] = unsafe { *((unit + l().unit_center) as *const [f32; 4]) };
        let c = [x * t.scale[0], y * t.scale[1], z * t.scale[2]];
        let center = [0, 1, 2].map(|k| at[k] + r[k * 3] * c[0] + r[k * 3 + 1] * c[1] + r[k * 3 + 2] * c[2]);
        let radius = size * t.scale.into_iter().fold(0.0, f32::max);
        (radius.is_finite() && radius > 0.0 && center.iter().all(|v| v.is_finite())).then_some((center, radius))
    };
    crate::profile::engines::modulesystem::editor::drawn_object::units(pre_actor).filter_map(of).collect()
}

/// Whose model a model drawn for one PreActor is: of the PreActors drawn from the slot it is drawn from, the one it is the
/// model of. Looks through PlacementMgr's PreActors as the game reads them. On the game's thread.
pub fn drawn_for(unit: u64) -> Option<u64> {
    use crate::guest::memory::load;
    AT.get()?;
    let slot = read_u64(unit + l().unit_slot).filter(|&s| s != 0)?;
    let slots = crate::profile::engines::modulesystem::placement_mgr::PlacementMgr::instance()?.slots();
    // SAFETY: PlacementMgr's own arrays, read on its game thread.
    let drawn: Vec<u64> = slots
        .pre_actors()
        .filter(|&p| unsafe { load::<u64>(p + l().pre_actor_slot) } == slot)
        .filter(|&p| crate::profile::engines::modulesystem::pre_actor::PreActor(p).hash().is_some() && model(p) == Some(unit))
        .collect();
    match drawn[..] {
        [one] => Some(one),
        _ => None,
    }
}

/// Draws the PreActor where it is placed now. On the game's main thread.
pub fn place(pre_actor: u64) {
    if AT.get().is_none() || read_u32(pre_actor + l().pre_actor_group).is_none_or(|g| g & 0xffff != l().no_group) {
        return;
    }
    let Some(p) = crate::profile::engines::modulesystem::pre_actor::PreActor(pre_actor).read() else { return };
    let (r, [x, y, z]) = (rotation_matrix(p.transform.rotation), p.transform.position);
    let matrix = [r[0], r[1], r[2], x, r[3], r[4], r[5], y, r[6], r[7], r[8], z];
    // The models the scene draws it with when it is a landmark: placed as the game places a model of its own.
    for model in crate::profile::engines::modulesystem::editor::drawn_object::proxy_models(pre_actor) {
        let method = read_u64(model).and_then(|v| read_u64(v + l().model_method_place));
        if let Some(method) = method.filter(|&m| crate::guest::memory::readable_exec(m as usize)) {
            let scale = p.transform.scale;
            // SAFETY: a live model's own method, between two frames.
            unsafe { crate::guest::call(method as usize, &[model, matrix.as_ptr() as u64, scale.as_ptr() as u64]) };
        }
    }
    let Some((model, instances)) = drawn(pre_actor) else { return };
    let Some(instanced) = read_u64(model + l().model_instanced) else { return };
    for instance in instances {
        // SAFETY: a live instance, checked to be this PreActor's, and its model's own method, between two frames.
        unsafe {
            *((instance + l().instance_matrix) as *mut [f32; 12]) = matrix;
            *((instance + l().instance_scale) as *mut [f32; 3]) = p.transform.scale;
            *((instance + l().instance_flags) as *mut u16) |= l().instance_moved;
            if instanced == 0 {
                let method = read_u64(model).and_then(|v| read_u64(v + l().model_method_place));
                if let Some(method) = method.filter(|&m| crate::guest::memory::readable_exec(m as usize)) {
                    let args = [model, matrix.as_ptr() as u64, instance + l().instance_scale];
                    crate::guest::call(method as usize, &args);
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
    /// The group it moves with, if any.
    pub pre_actor_group: u64,
    pub no_group: u32,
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
    /// Places one of a model drawn many times: (instance, unit, what it is drawn with, flag, float size)
    pub place_instanced: usize,
    /// A model slot's model, once it is loaded and may be drawn (0 before).
    pub drawn_model: usize,}

pub static AT: Given<At> = Given::new();

fn l() -> &'static At {
    AT.get().expect("pre_actor_renderer: not given")
}
