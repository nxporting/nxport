// The EquipmentUser component: what a player wears and carries. It keeps an array of actor links, one per slot, to the
// actors that make up the gear (weapons, shield, bow, armour, accessories, the hand); a slot with no gear has an empty
// link. The editor shows the slots and the actors they hold. TotK 1.1.2.

use crate::guest::memory::read_u64;
use crate::profile::engines::modulesystem::engine::component::component_view::{Field, Value, View, Viewer};
use crate::profile::engines::modulesystem::engine::actor::actor_link::ActorLink;
use crate::profile::given::in_main;

/// Where the version keeps it: the actor's component table and the component's place in it (offset), its vtable (main +
/// offset), and the links: where they start, their number and size.
pub struct At {
    pub components: u64,
    pub component: u64,
    pub vtable: usize,
    pub links: u64,
    pub link_count: u64,
    pub link_size: u64,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

pub static VIEWERS: [Viewer; 1] = [Viewer { view, set }];

/// The component of `actor`, if it has one.
pub fn of(actor: u64) -> Option<u64> {
    let a = AT.get()?;
    let c = read_u64(read_u64(actor + a.components)? + a.component).filter(|&c| c != 0)?;
    (read_u64(c)? == in_main(a.vtable) as u64).then_some(c)
}

/// The actors in its slots, by slot.
pub fn gear(component: u64) -> Vec<(u64, u64)> {
    let Some(a) = AT.get() else { return Vec::new() };
    (0..a.link_count).filter_map(|k| Some((k, ActorLink(component + a.links + k * a.link_size).actor()?))).collect()
}

fn view(actor: u64) -> Option<View> {
    let held = gear(of(actor)?);
    let fields = held
        .iter()
        .map(|&(slot, g)| Field { name: format!("Slot{slot}"), value: Value::Actor(Some(g)), edit: Err("made and kept by the game's equipment".to_string()) })
        .collect();
    Some(View { component: "EquipmentUser", fields, holds: held.into_iter().map(|h| h.1).collect(), held_by: None })
}

fn set(_actor: u64, _field: &str, _to: &Value) -> Result<(), String> {
    Err("changed through the game's equipment".to_string())
}
