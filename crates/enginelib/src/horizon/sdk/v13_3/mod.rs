// SDK 13.3 (Splatoon 3 1.0.0, SDK 13.3.6): what differs from the 8.2 layer.

use super::{Layer, SdkVersion};

pub(super) static LAYER: Layer = Layer {
    name: "v13_3",
    from: SdkVersion(13, 3, 0),
    tables: &[],
    // Without the 13.3 headers: the least Splatoon 3 1.0.0 main+0x35022a4 accepts (major 55, minor >= 12).
    nvn_api: Some((55, 12)),
    thread_tail_shift: None,
    nvn_procs: &[],
    audio_handle_state: None,
    command_costs: None,
    device_integers: None,
};
