// What the people of the game are called, which it says in the player's language: their actor types' names say where they
// live.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::guest::memory::readable;

/// The actor types asked about, and what the game said once it has.
static NAMES: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

const NPC: &str = "Npc_";
/// The longest name read.
const MAX: u64 = 64;

/// A text of the game's, UTF-16.
#[repr(C)]
struct Message {
    text: u64,
    length: u32,
    id: i64,
}

pub fn install(addrs: At) {
    AT.give(addrs);
}

/// What actor type `name` is called, once the game has said (it is asked on its main thread).
pub fn known_as(name: &str) -> Option<String> {
    let a = AT.get()?;
    if !name.starts_with(NPC) {
        return None;
    }
    let mut names = NAMES.lock().unwrap();
    let names = names.get_or_insert_with(HashMap::new);
    if let Some(known) = names.get(name) {
        return known.clone();
    }
    names.insert(name.to_string(), None);
    let name = name.to_string();
    crate::profile::game_thread::post(move || {
        let known = ask(a, &name);
        if let Some(names) = NAMES.lock().unwrap().as_mut() {
            names.insert(name, known);
        }
    });
    None
}

fn ask(a: &At, name: &str) -> Option<String> {
    let text = std::ffi::CString::new(name).ok()?;
    let string = [text.as_ptr() as u64, name.len() as u64 + 1];
    let mut message = Message { text: 0, length: 0, id: -1 };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    // SAFETY: the game's function, with what it takes, on its main thread.
    let found = unsafe { crate::guest::call(base + a.name_of, &[&raw mut message as u64, string.as_ptr() as u64]) };
    let length = (message.length as u64).min(MAX);
    if found & 1 == 0 || length == 0 || !readable(message.text, length * 2) {
        return None;
    }
    // SAFETY: checked to be readable.
    let units = unsafe { std::slice::from_raw_parts(message.text as *const u16, length as usize) };
    // Up to what is not text (a tag, the end).
    let name = String::from_utf16_lossy(units.split(|&u| u < 0x20).next()?);
    (!name.trim().is_empty()).then(|| name.trim().to_string())
}

/// Where a version of the game keeps what this reads (offsets) and its functions (main + offset), given by its profile.
pub struct At {
    /// The name of an NPC's actor type: (message out, const SafeString& type) -> whether there is one
    pub name_of: usize,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
