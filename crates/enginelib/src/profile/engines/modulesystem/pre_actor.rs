// PreActor: one per entry of every loaded map file (Banc), with the entry's hash, transform and actor type. While the
// entry is spawned its PreActor points at the actor and the actor points back; while it is not, or its actor sleeps far
// away, the game draws the PreActor in its place (pre_actor_renderer). The binary does not show its namespace.
// Versions whose PlacementMgr keeps records have PreActors of an older form, the records: the same placement and the
// same method of the actor's that takes it again, no hash or flags, and no pointer back at the actor.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::guest::memory::{read_cstr, read_u64, write_f32};
use crate::profile::engines::modulesystem::editor::objects::{rotation_angles, rotation_matrix, Transform};
use crate::profile::given::Given;

/// A PreActor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PreActor(pub u64);

/// What the editor shows of a PreActor: its entry's hash, where it is placed, and where its actor is while that exists.
pub struct Snapshot {
    pub hash: u64,
    pub transform: Transform,
    pub position: Option<[f32; 3]>,
}

/// A PreActor in a list: its entry's hash, its actor type's name, and where it is (its actor, while that exists).
pub struct Spawned {
    pub pre_actor: u64,
    pub hash: u64,
    pub type_name: String,
    pub position: [f32; 3],
}

/// The hash of an unused PreActor.
const NO_HASH: u64 = u64::MAX;

impl PreActor {
    /// The PreActor a live actor was made for (one of PlacementMgr's, `slots`, that points back at it) and what the editor
    /// lists of the two, read as the game's own code reads them. Actors of other kinds keep other things at that place.
    /// # Safety
    /// `actor` is held by the game's actor registry.
    pub unsafe fn of_live_actor(actor: u64, slots: &crate::profile::engines::modulesystem::placement_mgr::Slots) -> Option<Spawned> {
        use crate::guest::memory::load;
        let (at, placement) = (AT.get()?, PLACEMENT_AT.get()?);
        let p = load::<u64>(actor + placement.actor_pre_actor);
        if !slots.holds(p) || load::<u64>(p + at.actor) != actor {
            return None;
        }
        let hash = load::<u64>(p + at.hash);
        let actor_type = load::<u64>(p + at.actor_type);
        if hash == NO_HASH || actor_type == 0 {
            return None;
        }
        let text = if at.type_name_held { load::<u64>(actor_type + at.type_name) } else { actor_type + at.type_name };
        let name = std::ffi::CStr::from_ptr(text as *const std::ffi::c_char);
        Some(Spawned {
            pre_actor: p,
            hash,
            type_name: name.to_string_lossy().into_owned(),
            position: crate::profile::engines::modulesystem::engine::actor::actor::Actor(actor).position().unwrap_or_default(),
        })
    }

    // Members.

    /// Its entry's hash; None while it is unused.
    pub fn hash(&self) -> Option<u64> {
        let Some(at) = AT.get() else {
            // The older form keeps none: its entity's in the map document.
            // SAFETY: the older form's PreActors are the PlacementMgr's records.
            return unsafe { crate::profile::engines::modulesystem::placement_mgr::entity(self.0) }.map(|e| e.hash);
        };
        read_u64(self.0 + at.hash).filter(|&h| h != NO_HASH)
    }

    /// hash, for a PreActor of a group array the caller found readable (no check per read).
    /// # Safety
    /// `self` lies in a PlacementMgr group array checked readable this frame, on the game's thread.
    pub unsafe fn hash_in_array(&self) -> Option<u64> {
        let Some(at) = AT.get() else { return self.hash() };
        Some(crate::guest::memory::load::<u64>(self.0 + at.hash)).filter(|&h| h != NO_HASH)
    }

    /// static_compound, for a PreActor of a group array the caller found readable.
    /// # Safety
    /// As `hash_in_array`.
    pub unsafe fn static_compound_in_array(&self) -> Option<u64> {
        Some(crate::guest::memory::load::<u64>(self.0 + AT.get()?.static_compound)).filter(|&h| h != u64::MAX)
    }

    /// Its entry in a static compound set (its collision when it has no actor): set id, entry.
    pub fn static_compound(&self) -> Option<u64> {
        read_u64(self.0 + AT.get()?.static_compound).filter(|&h| h != u64::MAX)
    }

    /// Where it is placed.
    pub fn transform(&self) -> Option<Transform> {
        let at = PLACEMENT_AT.get()?;
        Some(Transform {
            position: floats(self.0 + at.position)?,
            rotation: rotation_angles(floats(self.0 + at.rotation)?),
            scale: floats(self.0 + at.scale)?,
        })
    }

    /// Where it is placed, the rotation as the game keeps it (3x3, by rows).
    pub fn matrices(&self) -> Option<([f32; 3], [f32; 9], [f32; 3])> {
        let at = PLACEMENT_AT.get()?;
        Some((floats(self.0 + at.position)?, floats(self.0 + at.rotation)?, floats(self.0 + at.scale)?))
    }

    /// Its actor, while that exists (and points back at it). On the game's thread.
    pub fn actor(&self) -> Option<u64> {
        let link = PLACEMENT_AT.get()?.actor_pre_actor;
        let Some(at) = AT.get() else {
            // The older form does not point at its actor: the live actor that points at it.
            let mgr = crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr::instance()?;
            // SAFETY: the registry's actors, on the game's thread.
            return unsafe { mgr.pointing_at(link, self.0) };
        };
        let actor = read_u64(self.0 + at.actor).filter(|&a| is_pointer(a))?;
        (read_u64(actor + link)? == self.0).then_some(actor)
    }

    /// Where its actor is now, while that exists.
    pub fn actor_position(&self) -> Option<[f32; 3]> {
        crate::profile::engines::modulesystem::engine::actor::actor::Actor(self.actor()?).position()
    }

    /// Its actor type's name.
    pub fn type_name(&self) -> Option<String> {
        read_cstr(self.type_name_ptr()?, 64)
    }

    /// Where its actor type's name is (what the game passes as the type's SafeString).
    pub fn type_name_ptr(&self) -> Option<u64> {
        let at = AT.get()?;
        let t = read_u64(self.0 + at.actor_type).filter(|&t| t != 0)?;
        if at.type_name_held { read_u64(t + at.type_name).filter(|&p| p != 0) } else { Some(t + at.type_name) }
    }

    /// Whether the game holds it: one of no map file's group is in the list of those in use until it lets go of it.
    pub fn in_use(&self) -> bool {
        AT.get().is_some_and(|at| read_u64(self.0 + at.in_use).is_some_and(|l| l != 0))
    }

    /// Whether it has, or had, an actor.
    pub fn ever_had_actor(&self) -> bool {
        AT.get().is_some_and(|at| read_u64(self.0 + at.actor) != Some(0))
    }

    fn flags(&self) -> Option<&AtomicU32> {
        // SAFETY: a live PreActor's flags, which the game changes atomically.
        Some(unsafe { &*((self.0 + AT.get()?.flags) as *const AtomicU32) })
    }

    /// Its entry's hash, where it is placed and where its actor is; None while it is unused.
    pub fn read(&self) -> Option<Snapshot> {
        Some(Snapshot { hash: self.hash()?, transform: self.transform()?, position: self.actor_position() })
    }

    /// It in a list; None while it is unused.
    pub fn spawned(&self) -> Option<Spawned> {
        let s = self.read()?;
        Some(Spawned { pre_actor: self.0, hash: s.hash, type_name: self.type_name()?, position: s.position.unwrap_or(s.transform.position) })
    }

    /// Where it is placed, the rotation as the game keeps it (3x3, by rows), while it is the entry `hash` and spawned.
    pub fn placement(&self, hash: u64) -> Option<([f32; 3], [f32; 9], [f32; 3])> {
        // (The record form keeps no hash of its own: its actor's link to it is the check.)
        if AT.get().is_some() {
            (self.hash()? == hash).then_some(())?;
        }
        self.actor()?;
        self.matrices()
    }

    // Added methods.

    /// Moves its collision in its static compound set as its placement moved from `old` to `new` (position, rotation by
    /// rows): each instance turned and carried about the placement. A change of scale is not applied.
    fn move_static_compound(&self, old: ([f32; 3], [f32; 9]), new: ([f32; 3], [f32; 9])) {
        use crate::profile::libs::phive::static_compound::StaticCompoundSet;
        let Some((set, entry)) = self.static_compound().and_then(StaticCompoundSet::of) else { return };
        for (shape, id) in set.entry_instances(entry) {
            let Some(t) = shape.instance_transform(id) else { continue };
            shape.update_instance(id, &carried(&t, old, new));
        }
    }

    /// Moves its collision in its static compound set from where a placement `old` had it to where `new` has it (position, rotation by
    /// rows): for a set loaded after the placement was moved, whose instances are where the file has them.
    pub fn carry_static_compound_from(&self, old: ([f32; 3], [f32; 9]), new: ([f32; 3], [f32; 9])) {
        self.move_static_compound(old, new);
    }

    /// Has the game take its actor out (Actor::requestDelete), if it has one.
    pub fn delete_actor(&self) {
        if let Some(actor) = self.actor() {
            crate::profile::engines::modulesystem::engine::actor::actor::Actor(actor).request_delete();
        }
    }

    /// Whether it is marked taken out of the world.
    pub fn is_taken_out(&self) -> bool {
        let (Some(at), Some(f)) = (AT.get(), self.flags()) else { return false };
        f.load(Ordering::SeqCst) & at.flag_taken_out != 0
    }

    /// Marks it taken out of the world.
    pub fn set_taken_out(&self) {
        if let (Some(at), Some(f)) = (AT.get(), self.flags()) {
            f.fetch_or(at.flag_taken_out, Ordering::SeqCst);
        }
    }

    /// Marks it taken out no more; returns whether nothing else keeps it hidden (it is then to be shown).
    pub fn clear_taken_out(&self) -> bool {
        let (Some(at), Some(f)) = (AT.get(), self.flags()) else { return false };
        f.fetch_and(!at.flag_taken_out, Ordering::SeqCst) & at.flags_hidden == at.flag_taken_out
    }

    /// Whether this version leaves out bodies that a map section's static compound has.
    pub fn leaves_out_bodies() -> bool {
        AT.get().is_some_and(|at| at.own_bodies.is_some())
    }

    /// Has the game make its actor's bodies that it leaves out where a map section's static compound has them (StaticBody).
    /// To be asked before the actor is made.
    /// # Safety
    /// A live PreActor whose actor is not being made on another thread.
    pub unsafe fn make_own_bodies(&self) {
        if let Some((offset, bit)) = AT.get().and_then(|at| at.own_bodies) {
            let word = &*((self.0 + offset) as *const std::sync::atomic::AtomicU32);
            word.fetch_or(bit, Ordering::SeqCst);
        }
    }

    /// Has the game make an actor for it also where its type is only drawn (its collision being a map section's static
    /// compound's), as the game's map loader does for every entry of a scene that asks for it.
    /// # Safety
    /// It is being filled in.
    pub unsafe fn make_actor(&self) {
        if let (Some(bit), Some(f)) = (AT.get().and_then(|at| at.flag_only_drawn), self.flags()) {
            f.fetch_and(!bit, Ordering::SeqCst);
        }
    }

    /// Fills a new PreActor in as a copy of `from`'s entry: its SRTHash, its parameters and physics in the map file, its
    /// group, its entry's Name, and the flags the loader gives it of its entry.
    /// # Safety
    /// Both are PreActors; this one is being filled in.
    pub unsafe fn copy_entry_from(&self, from: PreActor) {
        let Some(at) = AT.get() else { return };
        for (o, size) in at.copied {
            std::ptr::copy_nonoverlapping((from.0 + o) as *const u8, (self.0 + o) as *mut u8, size);
        }
        let (Some(mine), Some(theirs)) = (self.flags(), from.flags()) else { return };
        mine.fetch_or(theirs.load(Ordering::SeqCst) & at.flag_of_entry, Ordering::SeqCst);
    }

    /// Writes where it is placed and its entry's hash, as the loader does.
    /// # Safety
    /// It is being filled in.
    pub unsafe fn write_placement(&self, position: [f32; 3], rotation: [f32; 9], scale: [f32; 3], hash: u64) {
        let (Some(at), Some(placement)) = (AT.get(), PLACEMENT_AT.get()) else { return };
        *((self.0 + placement.position) as *mut [f32; 3]) = position;
        *((self.0 + placement.rotation) as *mut [f32; 9]) = rotation;
        *((self.0 + placement.scale) as *mut [f32; 3]) = scale;
        *((self.0 + at.hash) as *mut u64) = hash;
    }

    /// Places it somewhere else, its actor with it if that exists. On the game's main thread.
    pub fn set_transform(&self, t: &Transform) {
        let Some(at) = PLACEMENT_AT.get() else { return };
        let old = self.matrices();
        let m = rotation_matrix(t.rotation);
        let parts = [(at.position, &t.position[..]), (at.rotation, &m[..]), (at.scale, &t.scale[..])];
        for (o, values) in parts {
            for (i, &v) in values.iter().enumerate() {
                if !write_f32(self.0 + o + i as u64 * 4, v) {
                    return;
                }
            }
        }
        if let Some((position, rotation, _)) = old {
            self.move_static_compound((position, rotation), (t.position, m));
        }
        use crate::profile::engines::modulesystem::pre_actor_renderer as renderer;
        let Some(actor) = self.actor() else { return renderer::place(self.0) };
        // A far or sleeping actor is drawn by its PreActor's model, which follows only the PreActor.
        if renderer::shown(self.0) {
            renderer::place(self.0);
        }
        let method = read_u64(actor).and_then(|vtable| read_u64(vtable + at.actor_method_replace * 8));
        let Some(method) = method.filter(|&m| crate::guest::memory::readable_exec(m as usize)) else { return };
        // Both its transform and its parameters: with the transform alone, some actors stop updating (the game leaves them
        // out of its per-frame work) and their model and collision stay behind.
        // SAFETY: a live actor's own method, on the thread that runs actors.
        unsafe { crate::guest::call(method as usize, &[actor, 1, 1]) };
    }
}

/// An instance of an entry's collision carried with the entry as its placement moved from `old` to `new` (position,
/// rotation by rows): turned and carried about the placement. Its scale is kept.
pub(crate) fn carried(
    t: &crate::profile::libs::hknp::compound_shape::InstanceTransform,
    old: ([f32; 3], [f32; 9]),
    new: ([f32; 3], [f32; 9]),
) -> crate::profile::libs::hknp::compound_shape::InstanceTransform {
    // The turn: new * old^T.
    let d: [f32; 9] = std::array::from_fn(|i| (0..3).map(|k| new.1[(i / 3) * 3 + k] * old.1[(i % 3) * 3 + k]).sum());
    let o = [0, 1, 2].map(|k| t.translation[k] - old.0[k]);
    crate::profile::libs::hknp::compound_shape::InstanceTransform {
        rotation: quaternion_product(quaternion(&d), t.rotation),
        translation: [0, 1, 2].map(|r| (0..3).map(|k| d[r * 3 + k] * o[k]).sum::<f32>() + new.0[r]),
        scale: t.scale,
    }
}

/// The quaternion (x, y, z, w) of a rotation matrix by rows.
pub(crate) fn quaternion(m: &[f32; 9]) -> [f32; 4] {
    let trace = m[0] + m[4] + m[8];
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m[7] - m[5]) / s, (m[2] - m[6]) / s, (m[3] - m[1]) / s, 0.25 * s]
    } else if m[0] > m[4] && m[0] > m[8] {
        let s = (1.0 + m[0] - m[4] - m[8]).sqrt() * 2.0;
        [0.25 * s, (m[1] + m[3]) / s, (m[2] + m[6]) / s, (m[7] - m[5]) / s]
    } else if m[4] > m[8] {
        let s = (1.0 + m[4] - m[0] - m[8]).sqrt() * 2.0;
        [(m[1] + m[3]) / s, 0.25 * s, (m[5] + m[7]) / s, (m[2] - m[6]) / s]
    } else {
        let s = (1.0 + m[8] - m[0] - m[4]).sqrt() * 2.0;
        [(m[2] + m[6]) / s, (m[5] + m[7]) / s, 0.25 * s, (m[3] - m[1]) / s]
    }
}

/// a * b for quaternions (x, y, z, w).
fn quaternion_product(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// Whether an actor pointer is one: what it was is marked by the lowest bits once it has gone for good.
fn is_pointer(actor: u64) -> bool {
    actor != 0 && actor & 7 == 0
}

fn floats<const N: usize>(addr: u64) -> Option<[f32; N]> {
    // A PreActor or actor may be freed meanwhile (its map file unloaded on another thread).
    if !crate::profile::readable(addr as usize, N * 4) {
        return None;
    }
    // SAFETY: readable just now.
    Some(unsafe { (addr as *const [f32; N]).read_unaligned() })
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub size: u64,
    pub actor_type: u64,
    pub actor: u64,
    pub hash: u64,
    /// An actor type's name: its characters there, or with `type_name_held` a pointer to them there (the SafeString's).
    pub type_name: u64,
    pub type_name_held: bool,
    /// Its flags: taken out; any reason it is not shown for; the ones the loader gives it of its entry.
    pub flags: u64,
    pub flag_taken_out: u32,
    pub flags_hidden: u32,
    pub flag_of_entry: u32,
    /// Where one of no map file's group is in the list of those in use; nothing once the game has let go of it.
    pub in_use: u64,
    /// What a copy of its entry takes from it: (offset, bytes).
    pub copied: [(u64, usize); 5],
    /// Its static compound handle.
    pub static_compound: u64,
    /// The word and the bit that has its actor make the bodies a static compound has otherwise, where known.
    pub own_bodies: Option<(u64, u32)>,
    /// The flag of one the game makes no actor for: its type is only drawn.
    pub flag_only_drawn: Option<u32>,
}

pub static AT: Given<At> = Given::new();

/// Where every form of it keeps its placement, and its actor's pointer at it and method that takes the placement again
/// (vtable index; arguments: the placement, the parameters).
pub struct PlacementAt {
    pub position: u64,
    /// Its rotation, a 3x3 matrix by rows.
    pub rotation: u64,
    pub scale: u64,
    pub actor_pre_actor: u64,
    pub actor_method_replace: u64,
}

pub static PLACEMENT_AT: Given<PlacementAt> = Given::new();
