// The running program itself.

use std::convert::Infallible;

/// Starts this program again with the same arguments, then leaves (the guest has no clean shutdown). An error leaves it
/// running.
#[cfg(not(target_os = "ios"))]
pub fn restart() -> Result<Infallible, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn().map_err(|e| e.to_string())?;
    std::process::exit(0)
}

/// An app cannot start itself on iOS.
#[cfg(target_os = "ios")]
pub fn restart() -> Result<Infallible, String> {
    Err("the app has to be opened again by hand on this device".to_string())
}
