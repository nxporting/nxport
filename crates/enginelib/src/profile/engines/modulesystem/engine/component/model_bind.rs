// engine::component::ModelBind: an actor held by another (ModelBindParam): bound to the other's actor, model or bone,
// placed by an offset in what it is bound to (world = bound-to * offset) each time the actor's transform is updated.
// Whoever binds it gives the offset (the param's DefaultOffset / DefaultRotation, or its own); a new bind starts from the
// param's defaults again.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::{in_main, Given};

/// Where a version keeps it: the actor's component table and its size (where known), the component's slot, its vtable
/// (main + offset), the handle of what it is bound to (none: !0) and its offset matrix (3x4 by rows).
pub struct At {
    pub components: u64,
    pub component_count: Option<u64>,
    pub slot: u64,
    pub vtable: usize,
    pub bound_to: u64,
    pub offset: u64,
}

pub static AT: Given<At> = Given::new();

/// The ModelBind of `actor` while it is bound: its component.
pub fn bound(actor: u64) -> Option<u64> {
    let a = AT.get()?;
    if let Some(count) = a.component_count {
        if read_u32(actor + count)? as u64 <= a.slot {
            return None;
        }
    }
    let c = read_u64(read_u64(actor + a.components)? + a.slot * 8).filter(|&c| c != 0)?;
    (read_u64(c)? == in_main(a.vtable) as u64 && read_u32(c + a.bound_to)? != !0).then_some(c)
}

/// Where its offset matrix is.
pub fn offset(component: u64) -> Option<u64> {
    Some(component + AT.get()?.offset)
}
