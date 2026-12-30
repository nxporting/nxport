// The system's file panels over the running game: `take` has the choice, under the key asked with. Platforms without one here answer false, and the caller lets the path be typed.

/// Whether this platform has them.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

/// Asks for a file to read.
#[cfg(target_os = "macos")]
pub fn open(key: &str) -> bool {
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    let key = key.to_string();
    crate::host::ui::viewports::on_main(move |mtm| {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseDirectories(false);
        panel.setCanChooseFiles(true);
        panel.setAllowsMultipleSelection(false);
        if panel.runModal() == NSModalResponseOK {
            if let Some(path) = panel.URL().and_then(|u| u.path()) {
                crate::settings::edit::put_path(key, path.to_string().into());
            }
        }
    });
    true
}

/// Asks for a file to write, `name` proposed.
#[cfg(target_os = "macos")]
pub fn save(key: &str, name: &str) -> bool {
    use objc2_app_kit::{NSModalResponseOK, NSSavePanel};
    use objc2_foundation::NSString;
    let (key, name) = (key.to_string(), name.to_string());
    crate::host::ui::viewports::on_main(move |mtm| {
        let panel = NSSavePanel::savePanel(mtm);
        panel.setNameFieldStringValue(&NSString::from_str(&name));
        if panel.runModal() == NSModalResponseOK {
            if let Some(path) = panel.URL().and_then(|u| u.path()) {
                crate::settings::edit::put_path(key, path.to_string().into());
            }
        }
    });
    true
}

#[cfg(not(target_os = "macos"))]
pub fn open(_key: &str) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn save(_key: &str, _name: &str) -> bool {
    false
}

/// The choice for what was asked with `key`, once.
#[cfg(any(target_os = "macos", windows))]
pub fn take(key: &str) -> Option<std::path::PathBuf> {
    crate::settings::edit::take_path(key)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn take(_key: &str) -> Option<std::path::PathBuf> {
    None
}
