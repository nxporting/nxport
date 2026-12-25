// Shared by the nn:: services (one module each in horizon/): the success result and no-op entry points several SDK tables
// bind.

pub(crate) const RESULT_SUCCESS: u32 = 0;

pub(crate) unsafe extern "C" fn noop_void() {}

/// An entry point that does nothing and succeeds.
pub(crate) unsafe extern "C" fn noop_success() -> u32 {
    RESULT_SUCCESS
}

/// An entry point that does nothing and returns 0 (a zero count, enum or reason).
pub(crate) unsafe extern "C" fn noop_zero() -> u64 {
    0
}

