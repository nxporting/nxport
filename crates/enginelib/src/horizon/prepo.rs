// nn::prepo as the game calls it: play reports are saved nowhere.

use super::nn::*;

pub(crate) unsafe extern "C" fn zero_u32() -> u32 {
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn save_result(_this: *mut u8) -> u32 {
    RESULT_SUCCESS
}

/// nn::prepo::Initialize: would open the prepo service (play reports are discarded, see `lookup`).
pub(crate) unsafe extern "C" fn initialize() {}
