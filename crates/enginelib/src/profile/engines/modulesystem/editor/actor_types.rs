// The actor types a new entry can be of: every row of the game's actor table, read on the game's thread the first time they
// are asked for, each with its group.

use std::sync::{Arc, Mutex};

use crate::profile::engines::modulesystem::engine::rsdb::actor_table;

/// An actor type and the group the palette lists it under.
pub struct Type {
    pub name: String,
    pub group: String,
}

enum Types {
    Unasked,
    Asked,
    Read(Arc<Vec<Type>>),
}

static TYPES: Mutex<Types> = Mutex::new(Types::Unasked);

/// The types, in name order, once the game has read its table (None until then; this asks for it).
pub fn get() -> Option<Arc<Vec<Type>>> {
    let mut types = TYPES.lock().unwrap();
    match &*types {
        Types::Read(types) => Some(types.clone()),
        Types::Asked => None,
        Types::Unasked => {
            *types = Types::Asked;
            crate::profile::game_thread::post(|| {
                let types = actor_table::names().into_iter().map(|name| Type { name: name.to_string(), group: group(name) }).collect();
                *TYPES.lock().unwrap() = Types::Read(Arc::new(types));
            });
            None
        }
    }
}

/// The group of a type: the Category its row in the actor table carries. A row without one (none in TotK 1.1.2's table, where
/// all 15,369 have it) falls back to the name's prefix up to the first underscore, which is Nintendo's own naming (Npc_,
/// Enemy_, Weapon_, Obj_, ...).
fn group(name: &str) -> String {
    if let Some(category) = actor_table::category(name) {
        return category.to_string();
    }
    match name.split_once('_') {
        Some((prefix, _)) => format!("{prefix}_"),
        None => "Other".to_string(),
    }
}
