// Back to as placed: the game's own reset of the world to its maps (its developers' reset), where a version gives one.

/// The version's reset: asks for it on the game's thread; whether it was taken.
pub static RESET: crate::profile::given::Given<fn() -> bool> = crate::profile::given::Given::new();

/// Whether the game has one.
pub fn available() -> bool {
    RESET.get().is_some()
}

/// Puts the world back as placed.
pub fn reset() {
    crate::profile::game_thread::post(|| {
        if RESET.get().is_some_and(|reset| !reset()) {
            println!("[!] Editor: the game cannot reset now");
        }
    });
}
