// hknpWorld: Havok's physics world. Its body manager keeps every body in one array, indexed by the low bits of a body
// id; a slot is in use while its body carries that id and is added to the world.

use crate::guest::memory::{load, read_u32, read_u64, readable};
use crate::profile::given::Given;
use crate::profile::libs::hknp_shape::HknpShape;
use crate::profile::libs::phive_rigid_body::PhiveRigidBody;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

// Hooks: the signal a world gives before each step (its one call, in the step) now goes through before_step, which gives it
// and then does what waits for the world to be still (HknpWorld::before_next_step).

/// What is done before a world's next step.
type Job = fn(HknpWorld);
static WAITING: Mutex<Vec<(u64, Job)>> = Mutex::new(Vec::new());
static GIVE_SIGNAL: AtomicUsize = AtomicUsize::new(0);

/// `call`: the step's call that gives the signal, `give`: what it calls (main + offsets).
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, call: usize, give: usize) {
    const BL: u32 = 0x9400_0000;
    let was = BL | ((give as i64 - call as i64) >> 2) as u32 & 0x03ff_ffff;
    GIVE_SIGNAL.store(base + give, Ordering::Relaxed);
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, call, &[was], vec![BL], 0, crate::hle!(before_step(_, _, _))) {
        println!("[!] hknpWorld: main+{call:#x}: {e}");
    }
}

/// On the thread that steps `world`, which nothing else uses then.
#[cfg(nx_runtime)]
unsafe extern "C" fn before_step(signal: u64, world: u64, step: u64) {
    crate::guest::call(GIVE_SIGNAL.load(Ordering::Relaxed), &[signal, world, step]);
    let jobs: Vec<Job> = {
        let mut waiting = WAITING.lock().unwrap();
        if waiting.is_empty() {
            return;
        }
        waiting.extract_if(.., |(w, _)| *w == world).map(|(_, job)| job).collect()
    };
    for job in jobs {
        job(HknpWorld(world));
    }
}

/// An hknpWorld.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HknpWorld(pub u64);

/// An hknpBody.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HknpBody(pub u64);

/// A body id's index bits.
const INDEX_BITS: u32 = 0xff_ffff;

/// The closest thing a ray met.
#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    /// How far along the ray it is (0 at its start, 1 at its end).
    pub fraction: f32,
    /// The body it is of (an id).
    pub body: u32,
}

impl HknpWorld {
    // Members.

    /// The body with id `id`, while it is in the world.
    pub fn body(&self, id: u32) -> Option<HknpBody> {
        let at = AT.get()?;
        let (array, count) = (read_u64(self.0 + at.bodies)?, read_u32(self.0 + at.body_count)?);
        let slot = id & INDEX_BITS;
        let b = HknpBody(array + u64::from(slot) * at.body_size);
        (slot < count && readable(b.0, at.body_size) && b.index() == id && b.added()).then_some(b)
    }

    /// The bodies in use. The array is checked mapped once; the bodies in it are then read as the game reads them.
    pub fn bodies(&self) -> Vec<HknpBody> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(array), Some(count)) = (read_u64(self.0 + at.bodies), read_u32(self.0 + at.body_count)) else { return Vec::new() };
        if count == 0 || !readable(array, u64::from(count) * at.body_size) {
            return Vec::new();
        }
        (0..count)
            .map(|i| (i, HknpBody(array + u64::from(i) * at.body_size)))
            .filter(|(i, b)| b.index() & INDEX_BITS == *i && b.added())
            .map(|(_, b)| b)
            .collect()
    }
}

impl HknpWorld {
    // Added methods.

    /// Has the thread that steps the world do `job` before the next step, once however often it is asked for until then:
    /// the world is stepped on threads of its own, also between two frames.
    pub fn before_next_step(&self, job: fn(HknpWorld)) {
        let mut waiting = WAITING.lock().unwrap();
        if !waiting.iter().any(|(w, j)| *w == self.0 && std::ptr::fn_addr_eq(*j, job)) {
            waiting.push((self.0, job));
        }
    }

    /// Whether no step of it is under way.
    pub fn is_idle(&self) -> bool {
        /// What the state is between two steps.
        const IDLE: u32 = 1;
        AT.get().and_then(|at| read_u32(self.0 + at.state?)) == Some(IDLE)
    }

    /// Takes up that the shape of `body`, a static body, changed in place: its bounds are made again and what rests in them
    /// is woken, then what the world keeps of its contacts goes. As the world does for a shape that tells it of a change,
    /// which a mesh does not. Before a step (before_next_step).
    pub fn static_shape_changed(&self, body: HknpBody) -> Option<()> {
        let at = AT.get()?.shape_changed.as_ref()?;
        let main = crate::guest::loader::main_base() as u64;
        // SAFETY: the world's own functions, with a body that is in it.
        unsafe {
            crate::guest::call((main + at.update_bounds) as usize, &[self.0, body.0, 0, 1, 0]);
            crate::guest::call((main + at.rebuild_caches) as usize, &[self.0, u64::from(body.index())]);
        }
        Some(())
    }

    /// setBodyShape: `body` gets another shape, which the world holds from then on and lets go of the one before. On the thread
    /// that steps the world, before a step.
    pub fn set_body_shape(&self, body: HknpBody, shape: HknpShape) -> Option<()> {
        /// In an id: that the rest is the body's index.
        const BY_INDEX: u64 = 1 << 63;
        let at = AT.get()?.shape_changed.as_ref()?;
        let main = crate::guest::loader::main_base() as u64;
        // SAFETY: the world's own function, with a body that is in it and a live shape.
        unsafe { crate::guest::call((main + at.set_shape) as usize, &[self.0, BY_INDEX | u64::from(body.index()), shape.0, 0]) };
        Some(())
    }

    /// castRay of the world's own virtual, as Phive casts a ray with nothing filtered out (the character controller's
    /// probe, main+0x2bb010): a closest-hit collector made as the game makes one, and a query from `from` to `to`.
    /// Some(None) where the ray meets nothing. On the game's thread, with the world still.
    pub fn cast_ray(&self, from: [f32; 3], to: [f32; 3]) -> Option<Option<RayHit>> {
        let at = AT.get()?.ray.as_ref()?;
        let main = crate::guest::loader::main_base() as u64;
        let class = read_u64(main + at.ray_collector).filter(|&c| c != 0)?;
        let init = read_u64(class + at.ray_collector_init).filter(|&f| f != 0)?;
        let cast = read_u64(read_u64(self.0)? + at.cast_ray).filter(|&f| f != 0)?;
        let consts = read_u64(main + at.ray_constants).filter(|&c| c != 0)?;
        let f = |o: u64| read_u32(consts + o).map(f32::from_bits);
        let one = [f(at.ray_unit)?, f(at.ray_unit + 4)?, f(at.ray_unit + 8)?, f(at.ray_unit + 12)?];
        #[repr(C, align(16))]
        #[derive(Clone, Copy)]
        struct Block([u32; 4]);
        // The caller's stack frame holds both: a collector and a query, zeroed where the game's own do not set a member.
        let blocks = |bytes: u64| vec![Block([0; 4]); bytes.div_ceil(16) as usize];
        let (mut collector, mut query) = (blocks(at.collector_size), blocks(at.query_size));
        let words = |v: &mut Vec<Block>| -> &mut [u32] {
            // SAFETY: Block is four u32s with no padding.
            unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u32, v.len() * 4) }
        };
        let (collector, query) = (words(&mut collector), words(&mut query));
        let (cp, qp) = (collector.as_mut_ptr() as u64, query.as_mut_ptr() as u64);
        // SAFETY: the collector's memory, written as the game's constructor does: its vtable, then its own reset.
        unsafe {
            *(cp as *mut u64) = class + at.ray_collector_vtable;
            crate::guest::call(init as usize, &[cp]);
        }
        let q = query;
        // The query as the caller makes it (no filter object, the filter words and ids it gives), and the ray: origin, its
        // way (end - origin, with the unit's first member in the last place), the way's inverse, which is the game's
        // stand-in for infinity where a component is zero.
        q[(at.query_data / 4) as usize] = at.query_data_value;
        q[(at.query_data_ids / 4) as usize] = at.query_ids_value;
        let way = [to[0] - from[0], to[1] - from[1], to[2] - from[2], one[0]];
        let inverse: [f32; 4] = std::array::from_fn(|k| if way[k] == 0.0 { f32::from_bits(at.ray_infinity) } else { one[k] / way[k] });
        for k in 0..3 {
            q[(at.query_ray / 4) as usize + k] = from[k].to_bits();
        }
        for k in 0..4 {
            q[(at.query_ray / 4) as usize + 4 + k] = way[k].to_bits();
            q[(at.query_ray / 4) as usize + 8 + k] = inverse[k].to_bits();
        }
        // SAFETY: the world's own castRay, with a query and collector in the layout it reads.
        unsafe { crate::guest::call(cast as usize, &[self.0, qp, cp]) };
        let count = collector[(at.collector_hits / 4) as usize];
        if count == 0 {
            return Some(None);
        }
        let r = at.collector_result as usize / 4;
        let word = |o: u64| collector[r + (o / 4) as usize];
        let v = |o: u64| [0, 1, 2].map(|k| f32::from_bits(word(o + 4 * k)));
        Some(Some(RayHit {
            point: v(at.result_point),
            normal: v(at.result_normal),
            fraction: f32::from_bits(word(at.result_fraction)),
            body: word(at.result_body),
        }))
    }
}

/// hknpMotionType::Enum.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum MotionType {
    Static,
    Keyframed,
    Dynamic,
}

// hknpBody::FlagsEnum, the same in the reflection data of TotK 1.1.2 and Splatoon 3 1.0.0.
const IS_STATIC: u32 = 0x1;
const IS_DYNAMIC: u32 = 0x2;
const IS_KEYFRAMED: u32 = 0x4;
const IS_ACTIVE: u32 = 0x8;

// A body is read where HknpWorld::bodies found it, in the world's mapped body array.
impl HknpBody {
    // Members.

    /// Its id.
    pub fn index(&self) -> u32 {
        AT.get().map_or(INDEX_BITS, |at| unsafe { load(self.0 + at.index) })
    }

    /// Whether it is in the world.
    pub fn added(&self) -> bool {
        AT.get().is_some_and(|at| unsafe { load::<u32>(self.0 + at.flags) } & at.flags_added != 0)
    }

    /// How it moves, by its flags. None for a body in no world.
    pub fn motion_type(&self) -> Option<MotionType> {
        let flags: u32 = unsafe { load(self.0 + AT.get()?.flags) };
        if flags & IS_KEYFRAMED != 0 {
            Some(MotionType::Keyframed)
        } else if flags & IS_STATIC != 0 {
            Some(MotionType::Static)
        } else {
            (flags & IS_DYNAMIC != 0).then_some(MotionType::Dynamic)
        }
    }

    /// Whether the simulation moves it now: not one that is static or at rest.
    pub fn active(&self) -> bool {
        AT.get().is_some_and(|at| unsafe { load::<u32>(self.0 + at.flags) } & IS_ACTIVE != 0)
    }

    /// Its transform: rotation (row-major 3x3) and translation.
    pub fn transform(&self) -> Option<([f32; 9], [f32; 3])> {
        let at = AT.get()?;
        // hkTransform: three rotation columns, then the translation (each four floats).
        let m: [[f32; 4]; 4] = unsafe { load(self.0 + at.transform) };
        Some((std::array::from_fn(|i| m[i % 3][i / 3]), [m[3][0], m[3][1], m[3][2]]))
    }

    pub fn shape(&self) -> Option<HknpShape> {
        Some(unsafe { load::<u64>(self.0 + AT.get()?.shape) }).filter(|&s| s != 0).map(HknpShape)
    }

    /// What its user data points to: Phive's rigid body.
    pub fn rigid_body(&self) -> Option<PhiveRigidBody> {
        Some(unsafe { load::<u64>(self.0 + AT.get()?.user_data) }).filter(|&p| p != 0).map(PhiveRigidBody)
    }
}

/// Where a version keeps its members.
pub struct At {
    /// The world's body array and its count; a body's size.
    pub bodies: u64,
    pub body_count: u64,
    pub body_size: u64,
    /// A body's transform, id, flags (and the bits of being in the world), shape and user data.
    pub transform: u64,
    pub index: u64,
    pub flags: u64,
    pub flags_added: u32,
    pub shape: u64,
    pub user_data: u64,
    /// Taking up a static body's changed shape, where the version has it.
    /// In the world: how far its step is.
    pub state: Option<u64>,
    pub shape_changed: Option<ShapeChangedAt>,
    /// Casting a ray, where the version has it.
    pub ray: Option<RayAt>,
}

pub static AT: Given<At> = Given::new();

/// Where a version keeps what takes up a static body's changed shape (main + offset).
pub struct ShapeChangedAt {
    /// (world, body, transform or null, 1, 0): a body's bounds and its place in the broad phase.
    pub update_bounds: u64,
    /// (world, body id): what is kept of a body's contacts.
    pub rebuild_caches: u64,
    /// setBodyShape (world, body id, shape, 0).
    pub set_shape: u64,
}

/// Where a version keeps what a ray cast uses (main + offset), and the layout of its query and collector.
pub struct RayAt {
    /// castRay's slot in the world's vtable.
    pub cast_ray: u64,
    /// The closest-hit collector class (a global pointer to it): its vtable and its reset in it; the table of constants
    /// the game reads when it makes a query (a global pointer to it) and the unit vector in it.
    pub ray_collector: u64,
    pub ray_collector_vtable: u64,
    pub ray_collector_init: u64,
    pub ray_constants: u64,
    pub ray_unit: u64,
    /// A query's ray (origin, way, inverse way), its filter data word and its ids word (a u16) and the value that word has.
    pub query_ray: u64,
    pub query_data: u64,
    pub query_data_value: u32,
    pub query_data_ids: u64,
    pub query_ids_value: u32,
    /// The sizes of the caller's collector and query (bytes), and the float the game puts for a ray's inverse way where a
    /// component of the way is zero.
    pub collector_size: u64,
    pub query_size: u64,
    pub ray_infinity: u32,
    /// A collector's hit count and its result's place; the result's members.
    pub collector_hits: u64,
    pub collector_result: u64,
    pub result_point: u64,
    pub result_normal: u64,
    pub result_fraction: u64,
    pub result_body: u64,
}
