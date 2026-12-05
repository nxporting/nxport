// nn::pctl (parental controls) as the game calls it: no restrictions are set, so everything a game asks about is allowed.
// The SDK's own versions open the pctl service, whose IPC is not emulated (Among Us aborted on Play Local, which asks
// TryBeginFreeCommunication). Return conventions read from the SDK (18.3.1): the bool functions return true when allowed.

/// IsRestrictionEnabled: no parental controls are set.
pub(crate) unsafe extern "C" fn restriction_enabled() -> bool {
    false
}

/// TryBeginFreeCommunication / CheckFreeCommunicationPermission (show_ui): allowed.
pub(crate) unsafe extern "C" fn free_communication_allowed(_show_ui: bool) -> bool {
    true
}

/// IsFreeCommunicationAvailable: allowed.
pub(crate) unsafe extern "C" fn free_communication_available() -> bool {
    true
}

/// Initialize / EndFreeCommunication: nothing to set up or end.
pub(crate) unsafe extern "C" fn nothing() {}
