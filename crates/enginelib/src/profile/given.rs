// What a game's profile gives the class files of a shared engine or library: where this version of the game keeps a
// class (its instance, its functions, its members' offsets). Each class file holds one, `AT`, at its end; the version's
// files give it at startup, before anything asks.

use std::sync::OnceLock;

pub struct Given<T>(OnceLock<T>);

impl<T> Given<T> {
    pub const fn new() -> Self {
        Self(OnceLock::new())
    }

    /// Gives this version's (once); returns whether it was the first.
    pub fn give(&self, at: T) -> bool {
        self.0.set(at).is_ok()
    }

    /// This version's, once given.
    pub fn get(&self) -> Option<&T> {
        self.0.get()
    }
}

/// Where `offset` is in the game's main module.
#[cfg(nx_native)]
pub fn in_main(offset: usize) -> u64 {
    crate::guest::exec::crash_handler::get_guest_base() as u64 + offset as u64
}
