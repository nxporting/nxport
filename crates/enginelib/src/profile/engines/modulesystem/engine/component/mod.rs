// An actor's components: the parts it is made of (its model, its bind to another, ...), in a table on the actor.

pub mod blackboard;
pub mod english_names;
pub mod model_bind;

use std::ffi::{c_char, CStr};

use crate::guest::memory::{read_u32, read_u64, readable_exec};
use crate::profile::given::{in_main, Given};

/// The components of `actor`, each once and with its slot, as the game goes through them: a component may stand in
/// several slots of the table, and a byte per slot says which is its own.
pub fn all(actor: u64) -> Option<Vec<(usize, u64)>> {
    let at = AT.get()?;
    let (count, first) = (read_u32(actor + at.count)? as usize, read_u64(actor + at.table).filter(|&t| t != 0)?);
    let (own_count, own) = (read_u32(actor + at.own_count)? as usize, read_u64(actor + at.own)?);
    let own_slot = |slot: usize| {
        let i = if slot < own_count { slot as u64 } else { 0 };
        // SAFETY: the game's byte for that slot (the first, for a slot past its count, as the game reads it).
        crate::guest::memory::readable(own + i, 1).then(|| unsafe { *((own + i) as *const u8) } as usize)
    };
    let there = |slot: usize| read_u64(first + 8 * slot as u64).filter(|&c| c != 0).map(|c| (slot, c));
    Some((0..count).filter_map(there).filter(|&(slot, _)| own_slot(slot) == Some(slot)).collect())
}

/// The component's class, as the place of its method table in main.
pub fn class(component: u64) -> Option<usize> {
    Some(read_u64(component)?.checked_sub(in_main(0))? as usize)
}

/// The name the component gives itself.
/// # Safety
/// A live component, on one of the game's threads.
pub unsafe fn name(component: u64) -> Option<String> {
    let method = read_u64(read_u64(component)? + AT.get()?.name).filter(|&f| readable_exec(f as usize))?;
    let text = crate::guest::call(method as usize, &[component]);
    // The method returns a string of the game's own (UTF-8).
    (text != 0).then(|| CStr::from_ptr(text as *const c_char).to_string_lossy().into_owned())
}

/// Where a version keeps an actor's components: how many slots, the table of them, how many bytes say which slot is a
/// component's own, and those; and the method of a component's class that names it (a byte offset in its method table).
pub struct At {
    pub count: u64,
    pub table: u64,
    pub own_count: u64,
    pub own: u64,
    pub name: u64,
}

pub static AT: Given<At> = Given::new();
pub mod component_view;
pub mod model_bind_view;
