// What the running app is called.

use super::identify;
use std::sync::OnceLock;

/// The display title of the running application/game (e.g. "Kirby and the Forgotten Land", "Super Mario Bros. Wonder",
/// "The Legend of Zelda: Tears of the Kingdom").
pub fn app_title() -> &'static str {
    static TITLE: OnceLock<String> = OnceLock::new();
    if let Some(t) = TITLE.get() {
        return t.as_str();
    }
    if let Some(bundle_name) = bundle_display_name() {
        let _ = TITLE.set(bundle_name);
        return TITLE.get().unwrap().as_str();
    }
    if let Some(dir) = crate::settings::try_get().and_then(|s| s.files.game_dir.as_deref()) {
        let _ = TITLE.set(identify(dir).name);
        return TITLE.get().unwrap().as_str();
    }
    "Nintendo Switch"
}

fn bundle_display_name() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let macos = exe.parent()?;
    if macos.file_name()? != "MacOS" {
        return None;
    }
    let plist_path = macos.parent()?.join("Info.plist");
    if !plist_path.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(plist_path).ok()?;
    let extract = |key: &str| -> Option<String> {
        let pattern = format!("<key>{}</key>", key);
        let pos = text.find(&pattern)?;
        let rest = &text[pos + pattern.len()..];
        let start = rest.find("<string>")? + "<string>".len();
        let end = rest[start..].find("</string>")? + start;
        let val = rest[start..end].trim();
        let unescaped = val
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'");
        if !unescaped.is_empty() && unescaped != "nxport" && unescaped != "NxportGuest" {
            Some(unescaped)
        } else {
            None
        }
    };
    extract("CFBundleDisplayName").or_else(|| extract("CFBundleName"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_title_fallback_non_empty() {
        let title = app_title();
        assert!(!title.is_empty());
    }
}
