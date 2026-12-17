// iOS apps (.ipa): the engine for iOS, the game's code patched and signed ahead of time (iOS runs only signed code),
// the iOS shader cache, mods, and the settings the app starts with. Signed ad hoc; sideloading tools re-sign it.

use std::fs;
use std::path::{Path, PathBuf};

use nxport_enginelib::settings::profiles::{self, Platform};
use nxport_enginelib::settings::{self, Settings, SettingsPatch};

use crate::macho;

/// The file beside the pipeline archive naming the Xcode SDK it was compiled with (crate::pipeline_archive, macOS only;
/// copied into an .ipa from whatever host builds it).
pub const ARCHIVE_SDK_FILE: &str = "pipelines.metalar.sdk";

pub const GUEST_INSTALL_NAME: &str = "@rpath/NxportGuest.framework/NxportGuest";

const EXECUTABLE: &str = "nxport";

/// The settings the app runs `dump` with: the iOS profile, the game's iOS profile, the app's settings (`edits`), and
/// what the app's own environment sets (x18 trampolines, a phone's default handheld mode, no window at image build).
pub fn app_settings(dump: &Path, mods: Option<&Path>, edits: SettingsPatch) -> Settings {
    let mut layers = vec![profiles::platform(Platform::IOS)];
    let dump_id = nxport_enginelib::profile::identify(dump);
    if let Some(p) = dump_id.profile {
        layers.extend(nxport_enginelib::profile::layers(p, Platform::IOS));
    }
    layers.push(edits);
    let mut env = SettingsPatch::default();
    env.files.game_dir = Some(dump.to_path_buf());
    let has_matching_mods = mods.is_some_and(|m| {
        if !m.is_dir() {
            return false;
        }
        let Some(tid) = dump_id.title_id else { return true };
        let is_single = nxport_enginelib::mods::is_mod_dir(m);
        if is_single {
            mod_matches_tid(m, tid)
        } else {
            fs::read_dir(m).map_or(false, |rd| {
                rd.flatten().any(|e| e.path().is_dir() && mod_matches_tid(&e.path(), tid))
            })
        }
    });
    if let Some(m) = mods.filter(|_| has_matching_mods) {
        env.files.mods_dir = Some(m.to_path_buf());
    } else {
        env.files.no_mods = Some(true);
    }
    env.system.handheld = Some(true);
    env.display.headless = Some(true);
    env.guest.x18_trampolines = Some(true);
    env.files.no_miss_dump = Some(true);
    layers.push(env);
    settings::resolve(layers)
}

pub struct Options<'a> {
    pub dump: &'a Path,
    pub mods: Option<&'a Path>,
    /// The iOS shader cache (shaders build-ios); without it the app translates shaders as the game loads them.
    pub cache: Option<&'a Path>,
    pub out_dir: &'a Path,
    /// The settings the app starts with, above its iOS and game profiles.
    pub edits: SettingsPatch,
    /// Put the game's ExeFS/ and RomFS/ into the app; without it they go into the app's Documents/Game.
    pub bundle_game: bool,
    /// Request the increased memory limit and extended virtual addressing.
    pub entitlements: bool,
    pub bundle_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpaBuildPhase {
    PatchingCode,
    SigningGuestImage,
    AssemblingApp,
    AddingGameFiles,
    SigningApp,
    WritingIpa,
}

impl IpaBuildPhase {
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PatchingCode => "Patching the game's code for iOS",
            Self::SigningGuestImage => "Signing the code image",
            Self::AssemblingApp => "Assembling the app",
            Self::AddingGameFiles => "Adding the game files",
            Self::SigningApp => "Signing the app",
            Self::WritingIpa => "Writing the .ipa",
        }
    }

    #[inline]
    pub fn default_fraction(self) -> f32 {
        match self {
            Self::PatchingCode => 0.1,
            Self::SigningGuestImage => 0.3,
            Self::AssemblingApp => 0.5,
            Self::AddingGameFiles => 0.6,
            Self::SigningApp => 0.8,
            Self::WritingIpa => 0.9,
        }
    }
}

impl std::fmt::Display for IpaBuildPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Builds the .ipa into `out_dir`; returns its path. `log` gets an event per step.
pub fn build(o: &Options, log: &dyn Fn(IpaBuildPhase)) -> Result<PathBuf, String> {
    let id = nxport_enginelib::profile::identify(o.dump);
    let tid = id.title_id.ok_or("no program id in ExeFS/main.npdm")?;
    let name = id.name.clone();
    let bundle_id = o.bundle_id.clone().unwrap_or_else(|| nxport_enginelib::profile::bundle_id(tid, id.profile));
    let engine = ios_artifact("nxport").ok_or("the engine for iOS is missing (ios/nxport next to this program)")?;

    log(IpaBuildPhase::PatchingCode);
    let s = app_settings(o.dump, o.mods, o.edits.clone());
    #[cfg(target_os = "macos")]
    let image = nxport_enginelib::guest_image(s.clone())?;
    // guest_image elsewhere is what the lifter takes, without the rewrites native code needs.
    #[cfg(windows)]
    let image = nxport_enginelib::guest_image_for_native(s.clone())?;

    let work = o.out_dir.join(format!(".{}.ipa.work", sanitize(&name)));
    let _ = fs::remove_dir_all(&work);
    let app = work.join("Payload").join(format!("{EXECUTABLE}.app"));
    let fw = app.join("Frameworks/NxportGuest.framework");
    mkdir(&fw)?;
    mkdir(&app.join("shader_cache"))?;

    log(IpaBuildPhase::SigningGuestImage);
    macho::write_guest_dylib(&image, &fw.join("NxportGuest"), macho::Platform::IOS, GUEST_INSTALL_NAME)?;
    write(&fw.join("Info.plist"), &framework_plist(&bundle_id))?;

    log(IpaBuildPhase::AssemblingApp);
    copy(&engine, &app.join(EXECUTABLE))?;
    set_executable(&app.join(EXECUTABLE))?;
    let mut packaged_any_mods = false;
    if let Some(m) = o.mods {
        if m.is_dir() {
            let dest_mods = app.join("mods");
            let is_single = nxport_enginelib::mods::is_mod_dir(m);
            if is_single {
                if mod_matches_tid(m, tid) {
                    packaged_any_mods = true;
                    crate::mod_check::report(m, tid, o.dump);
                    copy_tree(m, &dest_mods)?;
                } else {
                    println!("  [!] Skipping mod '{}': target program does not match {tid:016X}", m.display());
                }
            } else if let Ok(rd) = fs::read_dir(m) {
                for entry in rd.flatten() {
                    let path = entry.path();
                    if path.is_dir() && mod_matches_tid(&path, tid) {
                        packaged_any_mods = true;
                        crate::mod_check::report(&path, tid, o.dump);
                        copy_tree(&path, &dest_mods.join(entry.file_name()))?;
                    } else if path.is_dir() {
                        println!("  [!] Skipping mod '{}': target program does not match {tid:016X}", entry.file_name().to_string_lossy());
                    }
                }
            }
        }
    }
    if o.bundle_game {
        log(IpaBuildPhase::AddingGameFiles);
        mkdir(&app.join("Game"))?;
        copy_tree(&o.dump.join("ExeFS"), &app.join("Game/ExeFS"))?;
        copy_tree(&o.dump.join("RomFS"), &app.join("Game/RomFS"))?;
    }
    for e in o.cache.map(fs::read_dir).transpose().map_err(|e| format!("shader cache: {e}"))?.into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n == "index.txt"
            || n == "failures.txt"
            || n == "pipelines.txt"
            || (n.starts_with("shaders_") && n.ends_with(".metallib"))
            || (n.starts_with("pipelines") && n.ends_with(".metalar"))
            || n == ARCHIVE_SDK_FILE
            || n == "source.pack"
        {
            copy(&e.path(), &app.join("shader_cache").join(&n))?;
        } else if n == "source" && e.path().is_dir() {
            // The shaders as Metal source (shaders build --msl-out): built without Apple's compiler.
            copy_tree(&e.path(), &app.join("shader_cache/source"))?;
        }
    }
    let font_src = o.edits.files.shared_fonts.as_deref()
        .map(PathBuf::from)
        .or_else(|| {
            let d = o.dump.join("fonts");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            let d = o.dump.join("RomFS/fonts");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            let d = o.dump.join("romfs/fonts");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/nxport/fonts")).filter(|d| d.is_dir())
        })
        .or_else(|| {
            std::env::current_exe().ok().and_then(|exe| {
                let macos = exe.parent()?;
                (macos.file_name()? == "MacOS").then(|| macos.parent().map(|c| c.join("Resources/fonts"))).flatten()
            }).filter(|d| d.is_dir())
        })
        .or_else(|| {
            let d = PathBuf::from("Resources/fonts");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            let d = PathBuf::from("fonts");
            d.is_dir().then_some(d)
        });

    if let Some(src) = font_src {
        if src.is_dir() {
            println!("  Including shared fonts from {}", src.display());
            copy_tree(&src, &app.join("fonts"))?;
        }
    }
    let sys_data_src = o.edits.files.system_data_dir.as_deref()
        .map(PathBuf::from)
        .or_else(|| {
            let d = o.dump.join("system_data");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            let d = o.dump.join("RomFS/system_data");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            let d = o.dump.join("romfs/system_data");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/nxport/system_data")).filter(|d| d.is_dir())
        })
        .or_else(|| {
            std::env::current_exe().ok().and_then(|exe| {
                let macos = exe.parent()?;
                (macos.file_name()? == "MacOS").then(|| macos.parent().map(|c| c.join("Resources/system_data"))).flatten()
            }).filter(|d| d.is_dir())
        })
        .or_else(|| {
            let d = PathBuf::from("Resources/system_data");
            d.is_dir().then_some(d)
        })
        .or_else(|| {
            let d = PathBuf::from("system_data");
            d.is_dir().then_some(d)
        });

    if let Some(src) = sys_data_src {
        if src.is_dir() {
            println!("  Including system data from {}", src.display());
            copy_tree(&src, &app.join("system_data"))?;
        }
    }
    if let Ok(entries) = fs::read_dir(o.dump) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.len() == 16 && u64::from_str_radix(name, 16).is_ok() {
                        let _ = copy_tree(&p, &app.join("system_data").join(name));
                    }
                }
            }
        }
    }
    let mut edits = o.edits.clone();
    // The app reads this file, not the platform profile the image was made with: it must leave out what the image did.
    edits.files.no_plugin_mods = Some(true);
    if !packaged_any_mods {
        edits.files.no_mods = Some(true);
    }
    if app.join("fonts").is_dir() {
        edits.files.shared_fonts = Some(PathBuf::from("fonts"));
    }
    if app.join("system_data").is_dir() {
        edits.files.system_data_dir = Some(PathBuf::from("system_data"));
    }
    settings::save_preset(&app.join("settings.toml"), &edits)?;
    let icons = icons(o.dump, tid, &app)?;
    write(&app.join("Info.plist"), &app_plist(&name, &bundle_id, icons))?;
    mkdir(&app.join("Settings.bundle/en.lproj"))?;
    write(&app.join("Settings.bundle/en.lproj/Root.strings"), "")?;
    // The Settings app's page: the switches every game has, then the running game's own (host/ios_env.rs reads them).
    let game_settings = if id.profile.is_some_and(|p| p.is_totk()) { include_str!("ipa_files/SettingsTotK.plist") } else { "" };
    let page = include_str!("ipa_files/Settings.plist").replace("<!-- game -->", game_settings.trim_start());
    write(&app.join("Settings.bundle/Root.plist"), &settings_page_defaults(&page, &s))?;

    log(IpaBuildPhase::SigningApp);
    macho::sign(&fw, None)?;
    if o.entitlements {
        let ent = work.join("entitlements.plist");
        write(&ent, ENTITLEMENTS)?;
        write(&app.join("Entitlements.plist"), ENTITLEMENTS)?;
        write(&app.join("archived-expanded-entitlements.xcent"), ENTITLEMENTS)?;
        macho::sign(&app, Some(&ent))?;
    } else {
        macho::sign(&app, None)?;
    }

    log(IpaBuildPhase::WritingIpa);
    let ipa = o.out_dir.join(format!("{}.ipa", sanitize(&name)));
    zip_payload(&work.join("Payload"), &ipa)?;
    let _ = fs::remove_dir_all(&work);
    Ok(ipa)
}

/// An iOS artifact: the one build.rs built next to the iOS engine from this program's own source, else ios/<name> next
/// to this program (a release).
fn ios_artifact(name: &str) -> Option<PathBuf> {
    let built = Path::new(env!("NXPORT_ENGINE_IOS")).with_file_name(name);
    #[cfg(windows)]
    if let Some(p) = crate::apple_engine::built_engine(crate::apple_engine::Os::Ios).map(|e| e.with_file_name(name)).filter(|p| p.is_file()) {
        return Some(p);
    }
    let mut candidates = vec![
        built,
        PathBuf::from("target/engines/aarch64-apple-ios/release").join(name),
        PathBuf::from("target/aarch64-apple-ios/release").join(name),
        PathBuf::from("target/ios").join(name),
        PathBuf::from("target/ios/work/Payload/Kirby.app/Frameworks").join(name),
        PathBuf::from("target/work/Payload/TotK.app/Frameworks").join(name),
    ];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("ios").join(name));
            candidates.push(parent.join(name));
        }
    }
    // Built for iOS (or its simulator): the macOS engine of the same name sits beside the builder too.
    candidates.into_iter().find(|p| p.is_file() && matches!(crate::macho::build_platform(p), Some(2 | 7)))
}

/// The .ipa `build` writes for game `name` in `out_dir`.
pub fn path_for(out_dir: &Path, name: &str) -> PathBuf {
    out_dir.join(format!("{}.ipa", sanitize(name)))
}

fn sanitize(name: &str) -> String {
    name.replace([':', '/'], " -")
}

fn mkdir(p: &Path) -> Result<(), String> {
    fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn write(p: &Path, s: &str) -> Result<(), String> {
    fs::write(p, s).map_err(|e| format!("{}: {e}", p.display()))
}

/// A copy-on-write clone (APFS), else a copy.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let _ = fs::remove_file(to);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
        if unsafe { libc::clonefile(c(from).as_ptr(), c(to).as_ptr(), 0) } == 0 {
            return Ok(());
        }
    }
    fs::copy(from, to).map(|_| ()).map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    mkdir(to)?;
    for e in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let (src, n) = (e.path(), e.file_name());
        if n == ".DS_Store" {
            continue;
        }
        if src.is_dir() {
            copy_tree(&src, &to.join(&n))?;
        } else {
            copy(&src, &to.join(&n))?;
        }
    }
    Ok(())
}

fn set_executable(p: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {e}", p.display()))
    }
    // No modes here: zip_mode gives Mach-O files theirs.
    #[cfg(not(unix))]
    {
        let _ = p;
        Ok(())
    }
}

/// App icons from the game's logo in the dump; the plist entries, or none without one.
fn icons(dump: &Path, title_id: u64, app: &Path) -> Result<String, String> {
    let Some(src) = crate::app_icon::source(dump, title_id) else { return Ok(String::new()) };
    for (file, px) in [("AppIcon60x60@2x.png", 120), ("AppIcon60x60@3x.png", 180), ("AppIcon76x76@2x~ipad.png", 152), ("AppIcon83.5x83.5@2x~ipad.png", 167)] {
        crate::app_icon::scaled_png(&src, px, &app.join(file))?;
    }
    Ok("<key>CFBundleIcons</key><dict><key>CFBundlePrimaryIcon</key><dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array></dict></dict>\
<key>CFBundleIcons~ipad</key><dict><key>CFBundlePrimaryIcon</key><dict><key>CFBundleIconFiles</key><array><string>AppIcon60x60</string><string>AppIcon76x76</string><string>AppIcon83.5x83.5</string></array></dict></dict>".into())
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

const PLIST_HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
"#;

fn framework_plist(bundle_id: &str) -> String {
    format!(
        "{PLIST_HEAD}<key>CFBundleExecutable</key><string>NxportGuest</string>
<key>CFBundleIdentifier</key><string>{}.guest</string>
<key>CFBundleName</key><string>NxportGuest</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
<key>MinimumOSVersion</key><string>16.0</string>
</dict></plist>
",
        xml(bundle_id)
    )
}

/// The Settings page with each choice's default set to what the app is built with. iOS keeps no value for a choice the
/// player never changed, and the engine then takes the app's own setting (host/ios_env.rs), so a default that differs
/// would show one thing and do another.
fn settings_page_defaults(page: &str, s: &settings::Settings) -> String {
    let flag = |on: bool| if on { "<true/>".to_string() } else { "<false/>".to_string() };
    let fps = if s.system.fps == settings::FpsMode::Stock30 {
        "30".to_string()
    } else {
        // The page's choices: 60, 90 or 120 (none: 60).
        [60u32, 90, 120].into_iter().find(|&f| f == s.display.frame_limit).unwrap_or(60).to_string()
    };
    let defaults = [
        ("vsync", flag(!s.display.no_vsync)),
        ("async_shaders", flag(s.graphics.async_pipelines)),
        ("perf_overlay", flag(s.display.perf_overlay)),
        ("shader_indicator", flag(s.display.shader_indicator)),
        ("low_latency", flag(s.display.low_latency)),
        ("vibration", flag(!s.input.no_rumble)),
        ("frame_limit", format!("<string>{fps}</string>")),
        ("totk_dynamic_fps", flag(s.totk.enhancements.dynamic_fps)),
        ("totk_dynamic_aspect", flag(s.totk.enhancements.dynamic_aspect_ratio)),
    ];
    let mut out = page.to_string();
    for (key, value) in defaults {
        let re = regex::Regex::new(&format!(
            r"(<key>Key</key>\s*<string>{key}</string>\s*<key>DefaultValue</key>\s*)(<true/>|<false/>|<string>[^<]*</string>)"
        ))
        .unwrap();
        out = re.replace(&out, |c: &regex::Captures| format!("{}{value}", &c[1])).into_owned();
    }
    out
}

fn app_plist(name: &str, bundle_id: &str, icons: String) -> String {
    format!(
        "{PLIST_HEAD}<key>CFBundleExecutable</key><string>{EXECUTABLE}</string>
<key>CFBundleIdentifier</key><string>{id}</string>
<key>CFBundleName</key><string>{name}</string>
<key>CFBundleDisplayName</key><string>{name}</string>
{icons}
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
<key>MinimumOSVersion</key><string>16.0</string>
<key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
<key>UIRequiredDeviceCapabilities</key><array><string>arm64</string><string>metal</string></array>
<key>UILaunchScreen</key><dict/>
<key>UIStatusBarHidden</key><true/>
<key>UIRequiresFullScreen</key><true/>
<key>UIFileSharingEnabled</key><true/>
<key>LSSupportsOpeningDocumentsInPlace</key><true/>
<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>
<key>GCSupportsControllerUserInteraction</key><true/>
<key>LSApplicationCategoryType</key><string>public.app-category.games</string>
<key>GCSupportsGameMode</key><true/>
<key>LSSupportsGameMode</key><true/>
<key>GCSupportedGameControllers</key><array><dict><key>ProfileName</key><string>ExtendedGamepad</string></dict></array>
</dict></plist>
",
        id = xml(bundle_id),
        name = xml(name),
    )
}

// Game Mode (iOS 18+) applies to apps in the games category that opt in (LSSupportsGameMode above).
const ENTITLEMENTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>com.apple.developer.kernel.increased-memory-limit</key><true/>
<key>com.apple.developer.kernel.extended-virtual-addressing</key><true/>
</dict></plist>
"#;

/// The .ipa: Payload/ zipped; game files stored as they are (already compressed, and large), the rest deflated.
/// Payload/ as the .ipa: the game files stored, the rest compressed, with their modes (bundle_zip).
fn zip_payload(payload: &Path, ipa: &Path) -> Result<(), String> {
    crate::bundle_zip::write(payload, ipa, &|rel| rel.contains(".app/Game/"))
}

fn mod_matches_tid(p: &Path, tid: u64) -> bool {
    !nxport_enginelib::game::is_other_title_dir(p, tid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_page_shows_what_the_app_does() {
        let page = format!("{}{}", include_str!("ipa_files/Settings.plist"), include_str!("ipa_files/SettingsTotK.plist"));
        let default_of = |page: &str, key: &str| {
            let re = regex::Regex::new(&format!(r"<string>{key}</string>\s*<key>DefaultValue</key>\s*(<true/>|<false/>|<string>[^<]*</string>)")).unwrap();
            re.captures(page).map(|c| c[1].to_string()).unwrap_or_default()
        };
        let mut s = Settings::default();
        s.system.fps = settings::FpsMode::Stock30;
        s.graphics.async_pipelines = false;
        s.totk.enhancements.dynamic_fps = false;
        let out = settings_page_defaults(&page, &s);
        assert_eq!(default_of(&out, "frame_limit"), "<string>30</string>");
        assert_eq!(default_of(&out, "async_shaders"), "<false/>");
        assert_eq!(default_of(&out, "vsync"), "<true/>");
        assert_eq!(default_of(&out, "totk_dynamic_fps"), "<false/>");
        s.system.fps = settings::FpsMode::Unlocked;
        s.display.frame_limit = 120;
        s.graphics.async_pipelines = true;
        let out = settings_page_defaults(&page, &s);
        assert_eq!(default_of(&out, "frame_limit"), "<string>120</string>");
        assert_eq!(default_of(&out, "async_shaders"), "<true/>");
    }
}
