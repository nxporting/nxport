// An actor link: how one thing keeps hold of an actor (a component's bound-to, a holder's item): the actor's handle slot
// and the handle id it had; the link holds while the slot still has that id and the actor is not going away.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;

/// A link, at its address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ActorLink(pub u64);

impl ActorLink {
    /// The actor it holds, read as the game's link getters read it: none when the id is gone, or the actor is in one
    /// of its last states.
    pub fn actor(&self) -> Option<u64> {
        let at = AT.get()?;
        let id = read_u32(self.0 + at.id).filter(|&i| i != !0)?;
        let slot = read_u64(self.0 + at.slot).filter(|&s| s != 0)?;
        if read_u32(slot + at.slot_id)? != id {
            return None;
        }
        let actor = read_u64(slot + at.slot_actor).filter(|&a| a != 0)?;
        let state = read_u32(actor + at.actor_state)?;
        (!at.going.contains(&state)).then_some(actor)
    }
}

/// Where a version keeps it: the link's handle slot and id; a slot's actor and the id it has now; an actor's state and
/// the states of one going away.
pub struct At {
    pub slot: u64,
    pub id: u64,
    pub slot_actor: u64,
    pub slot_id: u64,
    pub actor_state: u64,
    pub going: std::ops::RangeInclusive<u32>,
}

pub static AT: Given<At> = Given::new();
