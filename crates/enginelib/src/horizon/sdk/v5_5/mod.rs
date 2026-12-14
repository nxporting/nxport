// SDK 5.5 (Cuphead): what differs from the 4.4 layer.

use super::{Layer, SdkVersion};

pub(super) static LAYER: Layer = Layer {
    name: "v5_5",
    from: SdkVersion(5, 5, 0),
    tables: &[],
    // Cuphead 1.3.7 main+0x193c848 requires major 53, minor >= 209 (it traps otherwise).
    nvn_api: Some((53, 209)),
    thread_tail_shift: None,
    nvn_procs: &[],
    audio_handle_state: None,
    command_costs: None,
    device_integers: None,
};
