// The actor types a new entry can be of: every row of the game's actor table, read on the game's thread the first time they
// are asked for.

use std::sync::{Arc, Mutex};

use crate::profile::engines::modulesystem::engine::rsdb::actor_table;

enum Types {
    Unasked,
    Asked,
    Read(Arc<Vec<String>>),
}

static TYPES: Mutex<Types> = Mutex::new(Types::Unasked);

/// The types' names, in order, once the game has read its table (None until then; this asks for it).
pub fn get() -> Option<Arc<Vec<String>>> {
    let mut types = TYPES.lock().unwrap();
    match &*types {
        Types::Read(names) => Some(names.clone()),
        Types::Asked => None,
        Types::Unasked => {
            *types = Types::Asked;
            crate::profile::game_thread::post(|| {
                let names = actor_table::names().into_iter().map(str::to_string).collect();
                *TYPES.lock().unwrap() = Types::Read(Arc::new(names));
            });
            None
        }
    }
}
