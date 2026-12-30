// Multi-game and multi-version registry. Identifies the running game title via ExeFS/main.npdm
// and matches the version via the main NSO module Build ID.

// games/: one profile per game (and per version below it); engines/: what games of one engine family share;
// libs/: libraries games link across engines; frame_step: the real-time step games' frame-time hooks share.
// A file with capitals has the name of the games' own source file (aglDevTools) or, where only that is known, of their class
// (ActorMgr); the others are ours.
mod app_title;
mod bundled_mods;
mod data_dir;
pub mod engines;
pub mod frame_step;
pub mod game;
pub mod game_thread;
pub mod games;
pub mod given;
pub mod libs;

use games::{botw, jamboree, kirby, mk8d, silver_pines, smo, splatoon3, totk, wonder};
use game::Other;
pub use app_title::app_title;
pub use bundled_mods::{bundled, write_bundled_mods, BundledMod};
pub use data_dir::{data_dir, data_subdir};
pub use game::{
    debug_camera, debug_scenes, debug_switches, load_debug_scene, options as menu_options, presented_aspect, real_time, rendered_aspect, renders_screen_shape,
    reports_scene_size, scene_size, screen_aspect_changed, set_debug_camera, stretches_game_step, texture_initialized, walk_stage, Game, MenuOption, Switch,
};
use std::sync::OnceLock;

/// A version's code hooks: they patch the guest's arm64 code in place, before it is made executable (or lifted).
#[cfg(nx_runtime)]
pub type InstallHooks = unsafe fn(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace);
#[cfg(not(nx_runtime))]
pub type InstallHooks = unsafe fn(base: usize, mem_space: &mut std::convert::Infallible);

#[derive(Copy, Clone, Debug)]
pub struct VersionProfile {
    pub version_string: &'static str,
    pub build_id_prefix: &'static str,
    pub install_hooks: Option<InstallHooks>,
    pub heap_instance_offset: Option<usize>,
    pub allocator_pool_offset: Option<usize>,
    /// --log-draw-items: a token for the game object whose draw is being recorded on this thread (0: none found).
    pub draw_item: Option<unsafe fn() -> u32>,
    /// --log-pacing: the inputs of the game's own frame-pacing decision, logged as it sets the present interval
    /// (`interval`, and the guest's frame pointer at that call).
    pub pacing_log: Option<unsafe fn(interval: i32, fp: usize)>,
    /// --log-nvn-coverage: the main offsets of the functions that issue NVN calls with how far the game's renderer
    /// port covers each (0 untouched, 1 port entry, 2 called by one), sorted; and whether a port is applied (a call
    /// from an untouched function is then a trap). None while the meter is off.
    pub nvn_coverage: Option<fn() -> Option<(&'static [(u32, u8)], &'static [u8], bool)>>,
}

#[derive(Copy, Clone, Debug)]
pub struct GameProfile {
    /// What nxport does differently in this game.
    pub game: &'static dyn Game,
    pub name: &'static str,
    /// Short lowercase name for identifiers (the app's bundle ID).
    pub short_name: &'static str,
    pub title_id: u64,
    pub lower_left_window_origin: bool,
    pub compute_has_preamble: bool,
    pub versions: &'static [VersionProfile],
    /// RomFS directories that hold shader programs (archives, effects, layouts); empty: all of RomFS.
    pub shader_dirs: &'static [&'static str],
    /// Settings for this game on every platform, and on one platform (layers above the platform's profile).
    pub options: Option<fn() -> crate::settings::SettingsPatch>,
    pub platform_options:
        Option<fn(crate::settings::profiles::Platform) -> crate::settings::SettingsPatch>,
    /// The builder presets (name, preset file) the game's preset list starts with.
    pub presets: &'static [(&'static str, &'static str)],
    /// Patches of this game's code modules, run on each as it loads (patch_module): fixes for known mods' own bugs,
    /// and changes to the game that an nxport feature needs (TotK: the right stick past full deflection).
    pub module_patches: &'static [ModulePatch],
    /// Runs on the game's main thread, at most every MAIN_THREAD_TICK, from its system calls (it makes some every
    /// frame: waits for its other threads): where a profile calls the game's own code to change something while it
    /// runs.
    pub main_thread_tick: Option<fn()>,
    /// Mods the profile carries (src/profile/<game>/mods/, patches only: build.rs), listed and turned on or off like the
    /// player's (written to the game's data directory's bundled_mods/ at start: horizon::fs::mod_roots).
    pub mods: &'static [BundledMod],
}

const MAIN_THREAD_TICK: std::time::Duration = std::time::Duration::from_millis(10);

/// The active game's main_thread_tick, from a wait (horizon/os) on the game's main thread.
pub fn main_thread_tick(_from: &'static str) {
    if !crate::horizon::os::on_guest_main() {
        return;
    }
    thread_local! {
        static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
        // The game code a tick calls waits too: no tick inside a tick.
        static IN_TICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let now = std::time::Instant::now();
    if IN_TICK.with(|t| t.get()) || LAST.with(|l| l.get().is_some_and(|t| now - t < MAIN_THREAD_TICK)) {
        return;
    }
    LAST.with(|l| l.set(Some(now)));
    IN_TICK.with(|t| t.set(true));
    if let Some(f) = active().main_thread_tick {
        f();
    }
    engines::unity::tick();
    IN_TICK.with(|t| t.set(false));
}

/// A patch of a module's code: given its name and its text as loaded (before it is relocated, lifted or run), it changes
/// the text where it recognises the code it is for, and returns whether it did. Code it does not recognise is left
/// alone, so every patch can see every module.
pub type ModulePatch = fn(name: &str, text: &mut [u8]) -> bool;

/// Runs the active game's module patches on a module's text (guest/loader.rs for main, guest/module_loader.rs).
pub fn patch_module(name: &str, text: &mut [u8]) {
    for patch in active().module_patches {
        patch(name, text);
    }
}

/// The default bundle ID of an app built from a game: com.nxport.<short name>, or com.nxport.t<title id> without a
/// profile.
pub fn bundle_id(title_id: u64, profile: Option<&GameProfile>) -> String {
    match profile.filter(|p| !p.short_name.is_empty()) {
        Some(p) => format!("com.nxport.{}", p.short_name),
        None => format!("com.nxport.t{title_id:016x}"),
    }
}

impl GameProfile {
    pub fn match_version(&self, build_id: &str) -> Option<&'static VersionProfile> {
        let clean_id = build_id.to_lowercase();
        self.versions
            .iter()
            .find(|v| clean_id.starts_with(v.build_id_prefix))
    }
}

pub static PROFILES: &[GameProfile] = &[
    totk::PROFILE,
    kirby::PROFILE,
    wonder::PROFILE,
    smo::PROFILE,
    botw::PROFILE,
    silver_pines::PROFILE,
    jamboree::PROFILE,
    splatoon3::PROFILE,
    mk8d::PROFILE,
];

/// What a game dump is: its program id, profile and version (by the main module's build id), if known.
pub struct Identified {
    pub title_id: Option<u64>,
    pub profile: Option<&'static GameProfile>,
    pub version: Option<&'static VersionProfile>,
    /// The profile's name, else the title in the dump's control data, else the program id.
    pub name: String,
}

pub fn identify(dump: &std::path::Path) -> Identified {
    let title_id = crate::game::title_id_of(dump);
    let profile = title_id.and_then(for_title);
    let build_id = main_build_id_of(dump);
    let version = profile
        .zip(build_id)
        .and_then(|(p, id)| p.match_version(&id));
    let name = profile
        .map(|p| p.name.to_string())
        .or_else(|| crate::game::control_of(dump).and_then(|c| c.title))
        .unwrap_or_else(|| title_id.map_or_else(|| "Nintendo Switch".to_string(), |t| format!("Switch title {t:016X}")));
    Identified {
        title_id,
        profile,
        version,
        name,
    }
}

/// The build id of the main module in `dump`, which names the game's version.
pub fn main_build_id_of(dump: &std::path::Path) -> Option<String> {
    crate::guest::nso::nso_build_id(&dump.join("ExeFS/main").display().to_string())
}

/// The profile of a title id, if there is one.
pub fn for_title(tid: u64) -> Option<&'static GameProfile> {
    PROFILES.iter().find(|p| p.title_id == tid)
}

/// A game's own settings sections (the options its profile defines).
#[cfg(any(target_os = "macos", windows))]
pub fn option_sections<'a>(
    p: &GameProfile,
    s: &'a mut crate::settings::Settings,
) -> Vec<(&'static str, &'a mut dyn crate::settings::edit::Section)> {
    p.game.option_sections(s)
}

/// Clears the options of games other than `p` from `patch` (settings files for one game carry no other's).
pub fn keep_own_options(p: Option<&GameProfile>, patch: &mut crate::settings::SettingsPatch) {
    let is = |title_id| p.is_some_and(|p| p.title_id == title_id);
    if !is(totk::TITLE_ID) {
        patch.totk = totk::OptionsPatch::default();
    }
    if !is(botw::TITLE_ID) {
        patch.botw = botw::OptionsPatch::default();
    }
    if !is(mk8d::TITLE_ID) {
        patch.mk8d = mk8d::OptionsPatch::default();
    }
}

/// The settings layers a game's profile adds on `platform`: for every platform, then for this one.
pub fn layers(
    p: &GameProfile,
    platform: crate::settings::profiles::Platform,
) -> Vec<crate::settings::SettingsPatch> {
    p.options
        .map(|f| f())
        .into_iter()
        .chain(p.platform_options.map(|f| f(platform)))
        .collect()
}

static DEFAULT_PROFILE: GameProfile = GameProfile {
    game: &Other,
    name: "Unknown Title",
    short_name: "",
    title_id: 0,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[],
    shader_dirs: &[],
    options: None,
    platform_options: None,
    presets: &[],
    module_patches: &[],
    main_thread_tick: None,
    mods: &[],
};

/// Returns the detected GameProfile for the current run (by the title id in main.npdm).
pub fn active() -> &'static GameProfile {
    static ACTIVE: OnceLock<&'static GameProfile> = OnceLock::new();
    if let Some(p) = ACTIVE.get() {
        return p;
    }
    let tid = match crate::game::title_id() {
        Some(t) => t,
        None => return &DEFAULT_PROFILE,
    };
    if let Some(p) = for_title(tid) {
        let _ = ACTIVE.set(p);
        return p;
    }
    // A game without a profile is named by its control data, as the window's title names it.
    let name = crate::settings::try_get()
        .and_then(|s| s.files.game_dir.as_deref())
        .and_then(|dir| crate::game::control_of(dir))
        .and_then(|c| c.title)
        .unwrap_or_else(|| format!("Switch title {tid:016X}"));
    let name: &'static str = Box::leak(name.into_boxed_str());
    let prof: &'static GameProfile = Box::leak(Box::new(GameProfile {
        game: &Other,
        name,
        short_name: "",
        title_id: tid,
        lower_left_window_origin: false,
        compute_has_preamble: true,
        versions: &[],
        shader_dirs: &[],
        options: None,
        platform_options: None,
        presets: &[],
        module_patches: &[],
        main_thread_tick: None,
        mods: &[],
    }));
    let _ = ACTIVE.set(prof);
    prof
}

/// Whether `len` bytes of guest memory at `p` can be read (an object a hook recorded may have been freed since).
pub(crate) fn readable(p: usize, len: usize) -> bool {
    #[cfg(nx_native)]
    return unsafe { crate::guest::exec::crash_handler::readable_len(p, len) } == len;
    #[cfg(windows)]
    return crate::platform::os::readable_len(p, len) == len;
    #[cfg(not(any(nx_native, windows)))]
    {
        let _ = (p, len);
        false
    }
}

static MAIN_BUILD_ID: OnceLock<String> = OnceLock::new();

pub fn set_main_build_id(id: &str) {
    let _ = MAIN_BUILD_ID.set(id.to_lowercase());
}

/// Logs the game's version (the dump's control data) and the version profile its main build id matched; warns when the
/// two disagree.
pub fn log_version(build_id: &str) {
    let display = crate::game::control_of(crate::game::dir()).and_then(|c| c.version);
    let matched = active().match_version(build_id);
    println!(
        "[+] Game: {} version {} (main build id {}), profile {}",
        active().name,
        display.as_deref().unwrap_or("unknown"),
        &build_id[..build_id.len().min(32)],
        matched.map_or("none", |v| v.version_string)
    );
    if let (Some(d), Some(v)) = (&display, matched) {
        if d != v.version_string {
            eprintln!("[!] Game version {d} matched the profile of version {}", v.version_string);
        }
    }
}

pub fn main_build_id() -> Option<&'static str> {
    MAIN_BUILD_ID.get().map(|s| s.as_str())
}

pub fn active_version() -> Option<&'static VersionProfile> {
    if let Some(bid) = main_build_id() {
        return active().match_version(bid);
    }
    let exefs = crate::game::exefs();
    if let Some(id) = crate::guest::nso::nso_build_id(&format!("{}/main", exefs.display()))
    {
        set_main_build_id(&id);
        return active().match_version(&id);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profile_titles() {
        assert_eq!(
            for_title(totk::TITLE_ID).unwrap().name,
            "The Legend of Zelda: Tears of the Kingdom"
        );
        assert_eq!(
            for_title(kirby::TITLE_ID).unwrap().name,
            "Kirby and the Forgotten Land"
        );
        assert_eq!(
            for_title(wonder::TITLE_ID).unwrap().name,
            "Super Mario Bros. Wonder"
        );
    }

}
