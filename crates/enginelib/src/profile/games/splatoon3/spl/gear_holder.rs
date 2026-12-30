// The gear holder: the component a player or an NPC player wears its gear by (hair, weapons, head, clothes, shoes,
// bottom, eyebrows, accessories). It keeps a slot per kind with the gear id and variation asked for and the request whose
// actor it made; asking for gear (by kind, id and variation) makes the piece's actor for the wearer's own model, and
// letting a slot go deletes its actor. The editor shows the slots and changes them through those two calls, as the
// player's gear change does. Splatoon 3 1.0.0.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::engines::modulesystem::engine::component::component_view::{Field, Value, View, Viewer};
use crate::profile::engines::modulesystem::engine::actor::actor_link::ActorLink;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it.
pub struct At {
    /// The actor's component table and its size; the holder's slot in it (offset) and vtable (main + offset).
    pub components: u64,
    pub component_count: u64,
    pub component: u64,
    pub vtable: usize,
    /// The slots: where they start, their number and size; a slot's request, gear id and variation; a request's link to
    /// the actor it made.
    pub slots: u64,
    pub slot_count: u64,
    pub slot_size: u64,
    pub slot_request: u64,
    pub slot_gear: u64,
    pub slot_variation: u64,
    pub request_actor: u64,
    /// The requests: their count and array (pointers); a request's kind, gear id, variation, "the one wanted for its
    /// kind" and "dead" bytes.
    pub request_count: u64,
    pub requests: u64,
    pub request_kind: u64,
    pub request_gear: u64,
    pub request_variation: u64,
    pub request_wanted: u64,
    pub request_dead: u64,
    /// ask(holder, kind, gear, variation, mode) and let_go(holder, kind, 0) (main + offset); the mode the player's gear
    /// change asks with, and NPC players' set-ups.
    pub ask: usize,
    pub let_go: usize,
    pub mode_player: u64,
    pub mode_other: u64,
    /// The players' info (a static holding a pointer, main + offset): their count and entries (pointers); an entry's link
    /// to its player actor.
    pub players: usize,
    pub player_count: u64,
    pub player_entries: u64,
    pub entry_actor: u64,
    /// The slots by kind, by the game's names where known; those the editor asks for.
    pub kinds: &'static [(u64, &'static str)],
    pub asked: &'static [u64],
}

pub static AT: Given<At> = Given::new();

pub static VIEWERS: [Viewer; 1] = [Viewer { view, set }];

/// The holder of `actor`, if it wears gear.
pub fn of(actor: u64) -> Option<u64> {
    let a = AT.get()?;
    if read_u32(actor + a.component_count)? as u64 <= a.component / 8 {
        return None;
    }
    let h = read_u64(read_u64(actor + a.components)? + a.component).filter(|&h| h != 0)?;
    (read_u64(h)? == in_main(a.vtable) as u64).then_some(h)
}

/// A slot: the gear id and variation it wears (-1: none, as after letting it go, which keeps the ids) and the actor made
/// for it.
pub fn slot(holder: u64, kind: u64) -> Option<(i32, i32, Option<u64>)> {
    let a = AT.get()?;
    let s = holder + a.slots + kind * a.slot_size;
    let request = read_u64(s + a.slot_request)?;
    if request == 0 {
        return Some((-1, -1, None));
    }
    let item = ActorLink(request + a.request_actor).actor();
    Some((read_u32(s + a.slot_gear)? as i32, read_u32(s + a.slot_variation)? as i32, item))
}

/// Whether `actor` is one of the players (the players' info links to it).
fn is_player(actor: u64) -> bool {
    let Some(a) = AT.get() else { return false };
    let Some(info) = read_u64(in_main(a.players)).filter(|&p| p != 0) else { return false };
    let count = read_u32(info + a.player_count).unwrap_or(0) as u64;
    let Some(entries) = read_u64(info + a.player_entries) else { return false };
    (0..count).filter_map(|k| read_u64(entries + 8 * k)).any(|e| e != 0 && ActorLink(e + a.entry_actor).actor() == Some(actor))
}

fn name(kind: u64) -> String {
    AT.get().and_then(|a| a.kinds.iter().find(|k| k.0 == kind)).map_or_else(|| format!("Slot{kind}"), |k| k.1.to_string())
}

fn view(actor: u64) -> Option<View> {
    let a = AT.get()?;
    let holder = of(actor)?;
    let (mut fields, mut holds) = (Vec::new(), Vec::new());
    for kind in 0..a.slot_count {
        let Some((gear, variation, item)) = slot(holder, kind) else { continue };
        let named = a.kinds.iter().any(|k| k.0 == kind);
        if !named && gear == -1 && item.is_none() {
            continue;
        }
        let edit = if a.asked.contains(&kind) { Ok(()) } else { Err("changed along with more of the wearer's state than its holder".to_string()) };
        fields.push(Field { name: name(kind), value: Value::Ints(vec![gear as i64, variation as i64]), edit });
        fields.push(Field { name: format!("{} item", name(kind)), value: Value::Actor(item), edit: Err("made by the holder".to_string()) });
        holds.extend(item);
    }
    Some(View { component: "GearHolder", fields, holds, held_by: None })
}

fn set(actor: u64, field: &str, to: &Value) -> Result<(), String> {
    let a = AT.get().ok_or("not known")?;
    let holder = of(actor).ok_or("it wears no gear")?;
    let kind = (0..a.slot_count).find(|&k| name(k) == field).ok_or("no such slot")?;
    let Value::Ints(v) = to else { return Err("a slot takes a gear id and a variation".to_string()) };
    let [gear, variation] = v[..] else { return Err("a slot takes a gear id and a variation".to_string()) };
    let now = slot(holder, kind).ok_or("the slot cannot be read")?;
    if (now.0 as i64, now.1 as i64) == (gear, variation) {
        return Ok(());
    }
    let mode = if is_player(actor) { a.mode_player } else { a.mode_other };
    // SAFETY: the holder's own functions, of a live holder, on the game's main thread between actor updates.
    unsafe {
        // As the player's gear change does: the slot let go first (its piece, and requests still pending for the kind),
        // then a request for the same gear it still has made the one wanted, else a new one asked for.
        crate::guest::call(in_main(a.let_go) as usize, &[holder, kind, 0]);
        if gear != -1 && want_again(holder, kind, gear, variation) {
            return Ok(());
        }
        if gear != -1 && crate::guest::call(in_main(a.ask) as usize, &[holder, kind, gear as u32 as u64, variation as u32 as u64, mode]) & 1 == 0 {
            return Err("the holder would not ask for it".to_string());
        }
    }
    Ok(())
}

/// The holder's live requests.
fn requests(holder: u64) -> Vec<u64> {
    let Some(a) = AT.get() else { return Vec::new() };
    let count = read_u32(holder + a.request_count).unwrap_or(0) as u64;
    let Some(array) = read_u64(holder + a.requests) else { return Vec::new() };
    (0..count).filter_map(|k| read_u64(array + 8 * k)).filter(|&r| r != 0 && byte(r + a.request_dead) == Some(0)).collect()
}

fn byte(at: u64) -> Option<u8> {
    read_u32(at).map(|w| w as u8)
}

fn set_byte(at: u64, v: u8) {
    if let Some(w) = read_u32(at) {
        crate::guest::memory::write_u32(at, (w & !0xff) | v as u32);
    }
}

/// Makes a live request of the holder for this gear the one wanted for its kind (the others of the kind not), if it has
/// one, as the player's gear change does before asking anew.
fn want_again(holder: u64, kind: u64, gear: i64, variation: i64) -> bool {
    let Some(a) = AT.get() else { return false };
    let of_kind: Vec<u64> = requests(holder).into_iter().filter(|&r| read_u32(r + a.request_kind) == Some(kind as u32)).collect();
    let same = |r: u64| read_u32(r + a.request_gear).map(|g| g as i32 as i64) == Some(gear) && read_u32(r + a.request_variation).map(|v| v as i32 as i64) == Some(variation);
    let Some(&found) = of_kind.iter().find(|&&r| same(r)) else { return false };
    for &r in &of_kind {
        set_byte(r + a.request_wanted, 0);
    }
    set_byte(found + a.request_wanted, 1);
    true
}
