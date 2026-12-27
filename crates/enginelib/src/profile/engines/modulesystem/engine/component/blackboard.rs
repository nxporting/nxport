// engine::component::Blackboard: an actor's named parameters (BlackboardParamTable keys: the Dynamic values of its map
// entry, or the defaults the actor type declares). The binary does not name the class.

use std::ffi::CStr;

use crate::guest::memory::{load, read_u64};
use crate::profile::given::Given;

/// A blackboard's table of parameters.
#[derive(Clone, Copy)]
pub struct Blackboard(pub u64);

impl Blackboard {
    // Members.

    /// The blackboard of the live actor `actor`: the component the actor's table starts with.
    pub fn of(actor: u64) -> Option<Self> {
        let at = AT.get()?;
        let first = read_u64(read_u64(actor + at.components)?)?;
        read_u64(first + at.table).filter(|&t| t != 0).map(Self)
    }

    /// Its s32 parameter `name`, if it has one: the game's own lookup.
    /// # Safety
    /// A live actor's, on one of the game's threads.
    pub unsafe fn s32(&self, name: &CStr) -> Option<i32> {
        let at = AT.get()?;
        let base = crate::guest::loader::main_base();
        let key = crate::guest::call(base + at.hash, &[name.as_ptr() as u64, 0]) as u32;
        let value = crate::guest::call(base + at.find_s32, &[self.0, u64::from(key)]);
        (value != 0).then(|| load::<i32>(value))
    }
}

/// Where a version keeps it: the actor's component table, the blackboard's table in its component; and the game's hash of a
/// name (char*, seed) and lookup (table, hash) -> s32*, null where it has none.
pub struct At {
    pub components: u64,
    pub table: u64,
    pub hash: usize,
    pub find_s32: usize,
}

pub static AT: Given<At> = Given::new();
