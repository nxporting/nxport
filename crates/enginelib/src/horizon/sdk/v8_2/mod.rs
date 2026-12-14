// SDK 8.2 (Captain Toad: Treasure Tracker): what differs from the 7.3 layer.

use super::{Layer, SdkVersion};

pub(super) static LAYER: Layer = Layer {
    name: "v8_2",
    from: SdkVersion(8, 2, 0),
    tables: &[],
    // Captain Toad 1.4.1 main+0x5398a4 (sead::GameFrameworkNx::initializeGraphicsSystem) requires major 53, minor >= 312;
    // otherwise it returns without a graphics system and agl's NVNMgr reads it as null.
    nvn_api: Some((53, 312)),
    thread_tail_shift: None,
    nvn_procs: &[],
    audio_handle_state: None,
    command_costs: None,
    device_integers: None,
};
