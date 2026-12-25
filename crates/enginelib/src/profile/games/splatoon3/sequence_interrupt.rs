// A scene's sequence interrupts: named sequences (game__SequenceComponentParam InterruptSeqs) a scene runs over its
// current one when asked, each under its pause type. DebugReset (SplDebugReset, under GameReset) puts every placed actor
// back where its map has it, as restarting a versus replay does. Splatoon 3 1.0.0.

use std::ffi::CStr;

use crate::profile::given::{in_main, Given};

/// Where a version keeps it (main + offset).
pub struct At {
    /// The current scene (no arguments; on the scene's thread).
    pub current_scene: usize,
    /// Asks a scene for an interrupt by name: (scene, &name, &delegate) -> whether it was queued.
    pub request: usize,
    /// The GOT slot of the empty delegate's vtable (its object starts at + 0x10), destroyed through slot 3.
    pub delegate_vtable: usize,
}

pub static AT: Given<At> = Given::new();

/// Asks the current scene for the interrupt `name`, as the replay pause menu asks for DebugReset. False if the scene has
/// no such interrupt or cannot run one now (another is running, a scene change is under way). On the game's thread.
pub fn request(name: &'static CStr) -> bool {
    let Some(a) = AT.get() else { return false };
    let Some(vtable) = crate::guest::memory::read_u64(in_main(a.delegate_vtable)).filter(|&v| v != 0) else { return false };
    // SAFETY: the game's calls as its menu makes them, on its thread, with a name and delegate that outlive them.
    unsafe {
        let scene = crate::guest::call(in_main(a.current_scene) as usize, &[]);
        if scene == 0 {
            return false;
        }
        let text = name.as_ptr() as u64;
        let mut delegate = [vtable + 0x10, 0, 0, 0];
        let done = crate::guest::call(in_main(a.request) as usize, &[scene, &raw const text as u64, delegate.as_mut_ptr() as u64]) & 1 != 0;
        let destroy = crate::guest::memory::read_u64(delegate[0] + 0x18).unwrap_or(0);
        if destroy != 0 {
            crate::guest::call(destroy as usize, &[delegate.as_mut_ptr() as u64]);
        }
        done
    }
}

/// The developers' reset: every placed actor back as placed.
pub fn debug_reset() -> bool {
    request(c"DebugReset")
}
