// engine::actor::ActorBase: a live actor, as the editor reads and changes it: its state, its PreActor, and the two pause
// groups a pause stops it by.

use crate::guest::memory::{read_u32, read_u64, write_u32};
use crate::profile::given::{in_main, Given};

/// A live actor.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Actor(pub u64);

impl Actor {
    // Members.

    /// Its state (made, awake, ...).
    pub fn state(&self) -> Option<u32> {
        read_u32(self.0 + AT.get()?.state)
    }

    /// Made, and not yet started.
    pub fn is_made(&self) -> bool {
        AT.get().is_some_and(|at| self.state() == Some(at.state_made))
    }

    /// In one of its last states (being deleted), as the game's actor links see it.
    pub fn is_going(&self) -> bool {
        let Some(going) = super::actor_link::AT.get().map(|a| a.going.clone()) else { return false };
        self.state().is_some_and(|s| going.contains(&s))
    }

    pub fn is_awake(&self) -> bool {
        AT.get().is_some_and(|at| self.state() == Some(at.state_awake))
    }

    /// The PreActor it was made from.
    pub fn pre_actor(&self) -> Option<u64> {
        read_u64(self.0 + AT.get()?.pre_actor).filter(|&p| p != 0)
    }

    // Added methods.

    /// The map entry it was made from, as the editor names entries: its PreActor where the version has them, else its
    /// PlacementMgr record, by the same test as the list of placed actors (ActorMgr::placed). None for an actor the game
    /// spawned at run time.
    pub fn map_entry(&self) -> Option<u64> {
        use crate::profile::engines::modulesystem::engine::banc::{placement_mgr, placement_mgr::PlacementMgr, pre_actor::PreActor};
        // SAFETY: self is an actor of the game's registry, read on the game's thread.
        unsafe {
            match PlacementMgr::instance().map(|m| m.slots()) {
                Some(slots) => PreActor::of_live_actor(self.0, &slots)
                    .map(|s| s.pre_actor)
                    .or_else(|| crate::profile::engines::modulesystem::engine::banc::live_edits::added_with(self.0).map(|p| p.0)),
                None => placement_mgr::entity_of_actor(self.0).map(|e| e.record),
            }
        }
    }

    /// Whether it is an actor: the game's registry of actors also holds its systems' own processes (chemistry, physics),
    /// which have none of an actor's members. Asked of the object itself, by the class check its method table begins with.
    /// # Safety
    /// A live object of the registry, on one of the game's threads.
    pub unsafe fn is_actor(&self) -> bool {
        let Some(class) = AT.get().and_then(|a| a.class) else { return true };
        let info = crate::guest::memory::load::<u64>(crate::guest::loader::main_base() as u64 + class);
        let is_derived_from = crate::guest::memory::load::<u64>(crate::guest::memory::load(self.0));
        crate::guest::call(is_derived_from as usize, &[self.0, info]) != 0
    }

    /// Its type name (the actor's own, e.g. "NpcIdolNewsA").
    pub fn name(&self) -> Option<String> {
        let p = read_u64(self.0 + IDENTITY_AT.get()?.name).filter(|&p| p != 0)?;
        let len = crate::guest::memory::readable_len(p, 256) as usize;
        // SAFETY: a readable range of the game's memory.
        let bytes = unsafe { std::slice::from_raw_parts(p as *const u8, len) };
        let end = bytes.iter().position(|&b| b == 0)?;
        std::str::from_utf8(&bytes[..end]).ok().map(str::to_string)
    }

    /// Where it is now.
    pub fn position(&self) -> Option<[f32; 3]> {
        let at = self.0 + IDENTITY_AT.get()?.position;
        let f = |k: u64| crate::guest::memory::read_f32(at + 4 * k);
        Some([f(0)?, f(1)?, f(2)?])
    }

    /// Its rotation now, a 3x3 matrix by rows.
    pub fn rotation(&self) -> Option<[f32; 9]> {
        let at = self.0 + IDENTITY_AT.get()?.rotation;
        let mut m = [0.0; 9];
        for (k, v) in m.iter_mut().enumerate() {
            *v = crate::guest::memory::read_f32(at + 4 * k as u64)?;
        }
        Some(m)
    }

    /// Its pause groups (hashes of their names). A pause that stops either stops the actor; 0 is in none.
    pub fn pause_groups(&self) -> Option<[u32; 2]> {
        let at = AT.get()?;
        Some([read_u32(self.0 + at.pause_groups[0])?, read_u32(self.0 + at.pause_groups[1])?])
    }

    // Methods.

    /// Asks the game to take it out (requestDelete(reason)).
    pub fn request_delete(&self) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's own function, of a live actor, on the thread that runs its scripts.
        unsafe { crate::guest::call(in_main(at.request_delete) as usize, &[self.0, 0]) };
    }

    // Added methods.

    /// Puts it in other pause groups. The game sets them only when it makes the actor; nothing in it changes them later
    /// (its own per-actor pause mask only pauses parts of one actor).
    pub fn set_pause_groups(&self, groups: [u32; 2]) {
        let Some(at) = AT.get() else { return };
        for (o, g) in at.pause_groups.into_iter().zip(groups) {
            write_u32(self.0 + o, g);
        }
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub state: u64,
    pub state_made: u32,
    pub state_awake: u32,
    pub pre_actor: u64,
    pub pause_groups: [u64; 2],
    /// requestDelete(reason) (main + offset).
    pub request_delete: usize,
    /// Main's pointer to the class identity of an actor, which its class check is asked with; None where it is not known.
    pub class: Option<u64>,
}

pub static AT: Given<At> = Given::new();

/// Where a version keeps an actor's type name (a C string pointer) and its position (three floats).
pub struct IdentityAt {
    pub name: u64,
    pub position: u64,
    /// Its rotation now, a 3x3 matrix by rows (what the placement's rotation is taken into).
    pub rotation: u64,
}

pub static IDENTITY_AT: Given<IdentityAt> = Given::new();
