// wm::Module: the world manager, the module whose heap the game names "wm::Module" (a sead singleton). Its weather
// methods are those the scripts' weather node calls; the binary does not name them.

use crate::guest::memory::read_u64;
use crate::profile::given::Given;

/// The game's wm::Module.
#[derive(Clone, Copy)]
pub struct Module(u64);

impl Module {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        read_u64(base() + at.instance as u64).and_then(read_u64).filter(|&w| w != 0).map(Self)
    }

    /// Sets the weather (the game's weathers by index; 0 is a blue sky), at once or not.
    /// # Safety
    /// On the thread that runs the game's scripts.
    pub unsafe fn set_weather(&self, weather: u64, at_once: bool) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(base() as usize + at.set_weather, &[self.0, weather, at_once as u64]);
    }

    /// Leaves the weather to the game again, at once or not.
    /// # Safety
    /// As `set_weather`.
    pub unsafe fn reset_weather(&self, at_once: bool) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(base() as usize + at.reset_weather, &[self.0, at_once as u64]);
    }
}

fn base() -> u64 {
    crate::guest::exec::crash_handler::get_guest_base() as u64
}

/// Where a version of the game keeps it (main + offset of the pointer to its static) and its weather methods:
/// (module, weather, at once), (module, at once).
pub struct At {
    pub instance: usize,
    pub set_weather: usize,
    pub reset_weather: usize,
}

pub static AT: Given<At> = Given::new();
