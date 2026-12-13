// engine::actor::ActorBase: a live actor, as the editor reads and changes it: its state, its PreActor, and the two pause
// groups a pause stops it by.

use crate::guest::memory::{read_u32, read_u64, write_u32};
use crate::profile::given::Given;

/// A live actor.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Actor(pub u64);

impl Actor {
    /// Its state (made, awake, ...).
    pub fn state(&self) -> Option<u32> {
        read_u32(self.0 + AT.get()?.state)
    }

    /// Made, and not yet started.
    pub fn is_made(&self) -> bool {
        AT.get().is_some_and(|at| self.state() == Some(at.state_made))
    }

    pub fn is_awake(&self) -> bool {
        AT.get().is_some_and(|at| self.state() == Some(at.state_awake))
    }

    /// The PreActor it was made from.
    pub fn pre_actor(&self) -> Option<u64> {
        read_u64(self.0 + AT.get()?.pre_actor).filter(|&p| p != 0)
    }

    /// Its pause groups (hashes of their names). A pause that stops either stops the actor; 0 is in none.
    pub fn pause_groups(&self) -> Option<[u32; 2]> {
        let at = AT.get()?;
        Some([read_u32(self.0 + at.pause_groups[0])?, read_u32(self.0 + at.pause_groups[1])?])
    }

    /// Asks the game to take it out (requestDelete(reason)).
    pub fn request_delete(&self) {
        let Some(at) = AT.get() else { return };
        let base = crate::guest::exec::crash_handler::get_guest_base();
        // SAFETY: the game's own function, of a live actor, on the thread that runs its scripts.
        unsafe { crate::guest::call(base + at.request_delete, &[self.0, 0]) };
    }

    /// Puts it in other pause groups. The game sets them only when it makes the actor; nothing in it changes them later
    /// (work/re: its own per-actor pause mask only pauses parts of one actor).
    pub fn set_pause_groups(&self, groups: [u32; 2]) {
        let Some(at) = AT.get() else { return };
        for (o, g) in at.pause_groups.into_iter().zip(groups) {
            write_u32(self.0 + o, g);
        }
    }
}

// Modified: none.

/// Where a version of the game keeps its members.
pub struct At {
    pub state: u64,
    pub state_made: u32,
    pub state_awake: u32,
    pub pre_actor: u64,
    pub pause_groups: [u64; 2],
    /// requestDelete(reason) (main + offset).
    pub request_delete: usize,
}

pub static AT: Given<At> = Given::new();
