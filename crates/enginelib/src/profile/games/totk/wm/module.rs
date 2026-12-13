// wm::Module: the world manager, the module whose heap the game names "wm::Module" (a sead singleton). The binary does
// not name its weather methods; the scripts' weather node calls them.

use crate::guest::memory::read_u64;
use crate::profile::given::{in_main, Given};

/// The game's wm::Module.
#[derive(Clone, Copy)]
pub struct Module(u64);

impl Module {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        read_u64(in_main(at.instance)).and_then(read_u64).filter(|&w| w != 0).map(Self)
    }

    // Methods.

    /// Sets the weather (the game's weathers by index; 0 is a blue sky), at once or not.
    /// # Safety
    /// On the thread that runs the game's scripts.
    pub unsafe fn set_weather(&self, weather: u64, at_once: bool) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(in_main(at.set_weather) as usize, &[self.0, weather, at_once as u64]);
    }

    /// Leaves the weather to the game again, at once or not.
    /// # Safety
    /// As `set_weather`.
    pub unsafe fn reset_weather(&self, at_once: bool) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(in_main(at.reset_weather) as usize, &[self.0, at_once as u64]);
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Points at the static pointer to it.
    pub instance: usize,
    /// Its weather methods: (module, weather, at once), (module, at once).
    pub set_weather: usize,
    pub reset_weather: usize,
}

pub static AT: Given<At> = Given::new();
