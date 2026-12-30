// The game window's menus, the same on every desktop host: what each item is, whether it is checked or available, and
// what choosing it does. The hosts draw them (host/menu_win.rs with Win32, host/display.rs with AppKit) and add what is
// their platform's own (the Mac's app and Window menus, Windows' File > Exit). The menus are by task:
//
//   nxport / File  quitting (the Mac adds About, Controls…, Hide)
//   Game           the console mode, restarting, mods and cheats, the running title's own options
//   View           the window and what it shows over the game: full screen, size, overlays
//   Graphics       how the picture is rendered and paced: resolution, filtering, shaders, frame rate, vsync
//   Controls       bindings, button layout, vibration, mouse and touch
//   Audio          mute and volume
//   Debug          the title's development switches, where its profile has any
//   Help           the log and the game's folders
//
// Switches apply at once and are kept in the game's settings file (host/live.rs, config::remember).

use crate::host::{input, live, overlay};
use crate::settings::FpsMode;

/// Menu command ids. Choices of one value are a base plus the value (frame-rate limit + fps, volume + percent, ...).
pub mod id {
    pub const DATA_FOLDER: u16 = 1;
    pub const RESTART: u16 = 2;
    pub const QUIT: u16 = 3;
    pub const DOCKED: u16 = 10;
    pub const HANDHELD: u16 = 11;
    pub const VSYNC: u16 = 20;
    pub const FULL_SCREEN: u16 = 21;
    pub const FPS_TITLE: u16 = 22;
    pub const PERF_OVERLAY: u16 = 23;
    pub const LOW_LATENCY: u16 = 24;
    pub const SHADER_INDICATOR: u16 = 25;
    /// + the limit in fps.
    pub const LIMIT: u16 = 100;
    /// + the window height (720, 1080, 1440).
    pub const SIZE: u16 = 1000;
    pub const ASYNC_SHADERS: u16 = 30;
    pub const SHADER_CACHE: u16 = 31;
    /// + the anisotropic filtering samples (1-16).
    pub const ANISOTROPY: u16 = 420;
    /// + the draw distance in percent / 25 (4, 5, 6).
    pub const DRAW_DISTANCE: u16 = 450;
    /// + the resolution scale (1-4).
    pub const RESOLUTION: u16 = 460;
    /// Display > Presentation: + settings::PresentMode index.
    pub const PRESENT: u16 = 470;
    pub const MUTE: u16 = 40;
    /// + the volume in percent.
    pub const VOLUME: u16 = 300;
    pub const BY_LABEL: u16 = 50;
    pub const BY_POSITION: u16 = 51;
    pub const VIBRATION: u16 = 52;
    pub const TOUCH: u16 = 53;
    pub const MOUSE_LOOK: u16 = 54;
    pub const STICK_TILT: u16 = 55;
    /// + the strength in percent.
    pub const STRENGTH: u16 = 500;
    pub const REAL_TIME: u16 = 60;
    pub const DYNAMIC_ASPECT: u16 = 62;
    pub const EXACT_MOUSE_AIM: u16 = 63;
    /// + 1 + the texture size (0 the game's own, 1.. full, half, quarter, eighth).
    pub const TEXTURE_SIZE: u16 = 480;
    /// + the index in UNITY_FRAME_RATES.
    pub const UNITY_FRAME_RATE: u16 = 490;
    /// + the index in UNITY_LOD_BIASES.
    pub const UNITY_LOD_BIAS: u16 = 495;
    /// Why the Unity settings cannot apply to this game (greyed).
    pub const UNITY_UNAVAILABLE: u16 = 499;
    /// + the mod's index in the Mods list.
    pub const MOD: u16 = 5000;
    pub const SAVE_FOLDER: u16 = 61;
    pub const CAPTURE: u16 = 70;
    pub const LOG: u16 = 71;
    /// + the input's index in input::SWITCH_INPUTS. Clear of the ranges above (STRENGTH's covers 500..=700).
    pub const BIND: u16 = 800;
    pub const RESET_CONTROLS: u16 = 900;
    /// The Controls window (macOS; Windows lists the bindings in the menu instead).
    pub const CONTROLS: u16 = 901;
    /// + the cheat's index in guest::cheats::listed().
    pub const CHEAT: u16 = 3000;
    /// + the field of view in percent (Breath of the Wild).
    pub const FIELD_OF_VIEW: u16 = 4100;
    /// Debug > the debug camera; + the switch's index in the game's (profile::debug_switches).
    pub const DEBUG_CAMERA: u16 = 4290;
    pub const DEBUG: u16 = 4300;
    pub const DEBUG_SCENE: u16 = 4400;
}

pub const LIMITS: [u32; 5] = [30, 60, 90, 120, 144];
pub const SIZES: [u32; 3] = [720, 1080, 1440];
pub const VOLUMES: [u32; 4] = [25, 50, 75, 100];
pub const STRENGTHS: [u32; 3] = [50, 100, 150];
pub const ANISOTROPIES: [u32; 5] = [1, 2, 4, 8, 16];
pub const DRAW_DISTANCES: [u32; 3] = [100, 125, 150];
pub const RESOLUTIONS: [u32; 4] = [1, 2, 3, 4];

/// <game> > Resolution as chosen this run (0: unchanged): it applies at the next launch.
static RESOLUTION_CHOSEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The field of view's choices, percent of the game's (profile::libs::sead::projection_aspect::FIELD_OF_VIEW).
pub const FIELDS_OF_VIEW: [u32; 8] = [70, 80, 90, 100, 110, 120, 135, 150];
/// Room for the cheats' ids: eight mods' files of dmnt's 0x7F cheats each.
pub const CHEATS: u16 = 1024;
/// Room for the mods' ids.
pub const MODS: u16 = 256;

/// One entry of the menu bar, declared once here and drawn by each desktop host (host/display.rs with AppKit,
/// host/menu_win.rs with Win32). What a host adds is its own: shortcuts by command id, and how Controls looks.
pub enum Entry {
    /// A command: its label and id; `choice` when it is one of a group of values (Windows draws a radio mark; AppKit's
    /// check mark already shows the chosen one).
    Item {
        label: String,
        id: u16,
        #[cfg_attr(not(windows), allow(dead_code))]
        choice: bool,
    },
    /// Text that does nothing (the Mods list).
    Note(String),
    Separator,
    Sub(String, Vec<Entry>),
    /// The key and controller bindings: on macOS a window (host/controls_ui.rs), on Windows a submenu binding each input
    /// in turn. Followed by the command that resets them.
    Controls,
}

fn item(label: &str, id: u16) -> Entry {
    Entry::Item { label: label.to_string(), id, choice: false }
}

fn choice(label: impl Into<String>, id: u16) -> Entry {
    Entry::Item { label: label.into(), id, choice: true }
}

fn sub(label: impl Into<String>, entries: Vec<Entry>) -> Entry {
    Entry::Sub(label.into(), entries)
}

/// The menu bar every desktop host shows, as the running title and the app's mods make it now. Menus are by task: the
/// game and its options, what the window shows, how the GPU renders, the controls, the sound, then help.
pub fn bar() -> Vec<Entry> {
    use Entry::Separator;
    vec![
        sub("nxport", vec![item("Quit", id::QUIT)]),
        sub("Game", game()),
        sub(
            "View",
            vec![
                item("Full Screen", id::FULL_SCREEN),
                sub("Window Size", SIZES.iter().map(|&h| item(&window_size_label(h), id::SIZE + h as u16)).collect()),
                Separator,
                item("Performance Overlay", id::PERF_OVERLAY),
                item("Frame Rate in Title Bar", id::FPS_TITLE),
                item("Shader Compile Progress", id::SHADER_INDICATOR),
            ],
        ),
        sub("Graphics", graphics()),
        sub(
            "Controls",
            vec![
                Entry::Controls,
                Separator,
                sub(
                    "Button Layout",
                    vec![
                        choice("Match Button Letters (A is the button marked A)", id::BY_LABEL),
                        choice("Match Switch Positions (A is the right face button)", id::BY_POSITION),
                    ],
                ),
                sub(
                    "Vibration",
                    std::iter::once(choice("Off", id::VIBRATION))
                        .chain(STRENGTHS.iter().map(|&v| choice(format!("{v}%"), id::STRENGTH + v as u16)))
                        .collect(),
                ),
                Separator,
                item("Mouse Look (F8 releases the mouse)", id::MOUSE_LOOK),
                item("Use Mouse as Touch Screen", id::TOUCH),
                item("Right Stick Tilts the Controller", id::STICK_TILT),
            ],
        ),
        sub("Audio", vec![item("Mute", id::MUTE), sub("Volume", VOLUMES.iter().map(|&v| choice(format!("{v}%"), id::VOLUME + v as u16)).collect())]),
    ]
    .into_iter()
    .chain(debug())
    .chain([sub("Help", help())])
    .collect()
}

/// The Game menu: the console mode, restarting, mods and cheats, then the running title's own options.
fn game() -> Vec<Entry> {
    use Entry::Separator;
    let mut entries = vec![
        sub("Console Mode", vec![choice("Docked (1920 × 1080)", id::DOCKED), choice("Handheld (1280 × 720)", id::HANDHELD)]),
        item("Restart Game", id::RESTART),
        Separator,
    ];
    let mods = mods();
    let mut listed: Vec<Entry> =
        mods.iter().take(MODS as usize).enumerate().map(|(i, (name, code))| item(&mod_label(name, *code), id::MOD + i as u16)).collect();
    if listed.is_empty() {
        listed.push(Entry::Note("None installed".into()));
    } else {
        listed.extend([Separator, Entry::Note("Code mods that cannot change live apply after Restart Game".into())]);
    }
    entries.push(sub("Mods", listed));
    let cheats = cheats();
    if !cheats.is_empty() {
        entries.push(sub("Cheats", cheats));
    }
    let title = title_options();
    if !title.is_empty() {
        entries.push(Separator);
        entries.push(Entry::Note(title_label()));
        entries.extend(title);
    }
    entries
}

/// The running title's own options (nxport's patches for it), as the Game menu lists them.
fn title_options() -> Vec<Entry> {
    let mut title = Vec::new();
    if crate::profile::is_totk() {
        title.extend([
            item("Variable Frame Rate", id::REAL_TIME),
            item("Dynamic Aspect Ratio", id::DYNAMIC_ASPECT),
            item("Exact Mouse Aim", id::EXACT_MOUSE_AIM),
        ]);
    } else if crate::profile::active().kind == crate::profile::GameKind::BotW {
        title.push(item("Dynamic Aspect Ratio", id::DYNAMIC_ASPECT));
        if crate::profile::libs::sead::projection_aspect::has_field_of_view() {
            title.push(sub(
                "Field of View",
                FIELDS_OF_VIEW.iter().map(|&p| choice(field_of_view_label(p), id::FIELD_OF_VIEW + p as u16)).collect(),
            ));
        }
        if crate::profile::games::botw::enhancements::draw_distance::installed() {
            title.push(sub(
                "Draw Distance",
                DRAW_DISTANCES
                    .iter()
                    .map(|&p| choice(if p == 100 { "Game's own".to_string() } else { format!("{p}%") }, id::DRAW_DISTANCE + (p / 25) as u16))
                    .collect(),
            ));
        }
    }
    if let Some(why) = crate::profile::engines::unity::detected().then(crate::profile::engines::unity::unavailable).flatten() {
        title.push(item(&format!("Unity settings: unavailable ({why})"), id::UNITY_UNAVAILABLE));
    } else if crate::profile::engines::unity::detected() {
        title.extend([
            sub(
                "Texture Size",
                TEXTURE_SIZES.iter().map(|&(s, label)| choice(label.to_string(), id::TEXTURE_SIZE + (s + 1) as u16)).collect(),
            ),
            sub(
                "Frame Rate",
                UNITY_FRAME_RATES
                    .iter()
                    .enumerate()
                    .map(|(i, &f)| {
                        let label = match f {
                            0 => "Game's own".to_string(),
                            crate::settings::UNITY_UNLIMITED => "Unlimited".to_string(),
                            f => format!("{f} fps"),
                        };
                        choice(label, id::UNITY_FRAME_RATE + i as u16)
                    })
                    .collect(),
            ),
            sub(
                "Level of Detail",
                UNITY_LOD_BIASES
                    .iter()
                    .enumerate()
                    .map(|(i, &p)| choice(if p == 100 { "Game's own".to_string() } else { format!("{p}%") }, id::UNITY_LOD_BIAS + i as u16))
                    .collect(),
            ),
        ]);
    }
    title
}

/// The Graphics menu: how sharp the picture is rendered, then how fast and how evenly frames reach the screen.
fn graphics() -> Vec<Entry> {
    use Entry::Separator;
    let mut entries = Vec::new();
    if crate::profile::reports_scene_size() && crate::gpu::try_backend().is_some_and(|b| b.scales_render_targets()) {
        let mut sizes: Vec<Entry> = RESOLUTIONS.iter().map(|&k| choice(resolution_label(k), id::RESOLUTION + k as u16)).collect();
        sizes.extend([Separator, Entry::Note("Applies after Restart Game".into())]);
        entries.push(sub("Rendering Resolution", sizes));
    }
    entries.extend([
        sub("Texture Filtering", ANISOTROPIES.iter().map(|&n| choice(anisotropy_label(n), id::ANISOTROPY + n as u16)).collect()),
        item("Compile Shaders in Background", id::ASYNC_SHADERS),
        Separator,
        sub("Frame Rate Limit", LIMITS.iter().map(|&fps| choice(limit_label(fps), id::LIMIT + fps as u16)).collect()),
        item("VSync", id::VSYNC),
        sub(
            "Frame Pacing",
            [choice("Even", id::PRESENT), choice("Variable Refresh (VRR display, full screen)", id::PRESENT + 1)]
                .into_iter()
                // The display link is macOS's (gpu::metal::display_link).
                .chain(cfg!(target_vendor = "apple").then(|| choice("Display-Synced", id::PRESENT + 2)))
                .collect(),
        ),
        item("Reduce Input Lag", id::LOW_LATENCY),
    ]);
    entries
}

/// The Help menu: the log, the game's folders, and the frame-history capture where captures are on.
fn help() -> Vec<Entry> {
    use Entry::Separator;
    let mut entries = vec![
        item(&folder_label("Log"), id::LOG),
        Separator,
        item(&folder_label("Game Data"), id::DATA_FOLDER),
        item(&folder_label("Save Data"), id::SAVE_FOLDER),
        item(&folder_label("Shader Cache"), id::SHADER_CACHE),
    ];
    if crate::settings::get().dump.captures {
        entries.extend([Separator, item("Capture Frame History", id::CAPTURE)]);
    }
    entries
}

/// "Show <what> in Finder" on macOS, "Open <what> Folder" elsewhere.
fn folder_label(what: &str) -> String {
    if cfg!(target_vendor = "apple") {
        format!("Show {what} in Finder")
    } else {
        format!("Open {what} Folder")
    }
}

/// A window size choice: the 16:9 size of that height.
fn window_size_label(height: u32) -> String {
    format!("{} × {height}", height * 16 / 9)
}

/// A rendering resolution choice: the screen size of the console mode times the scale.
fn resolution_label(k: u32) -> String {
    let (w, h) = if crate::horizon::oe::is_handheld() { (1280, 720) } else { (1920, 1080) };
    let (w, h) = (w * k, h * k);
    match k {
        1 => format!("{w} × {h} (native)"),
        _ if h == 2160 => format!("{w} × {h} (4K)"),
        _ => format!("{w} × {h}"),
    }
}

/// The title's development switches, where its profile has any.
fn debug() -> Option<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    if crate::profile::debug_camera().is_some() {
        entries.push(item("Debug Camera", id::DEBUG_CAMERA));
    }
    entries.extend(crate::profile::debug_switches().iter().enumerate().map(|(i, s)| item(s.label, id::DEBUG + i as u16)));
    let scenes = crate::profile::debug_scenes();
    if !scenes.is_empty() {
        entries.push(sub("Walk Stage", scenes.iter().enumerate().map(|(i, s)| item(s, id::DEBUG_SCENE + i as u16)).collect()));
    }
    (!entries.is_empty()).then(|| sub("Debug", entries))
}

/// The title's switch a Debug item is.
fn switch_of(cmd: u16) -> Option<&'static crate::profile::Switch> {
    crate::profile::debug_switches().get(cmd.checked_sub(id::DEBUG)? as usize)
}

/// Every command id in `entries`, submenus included (a host refreshing check marks and labels as a menu opens).
#[cfg_attr(not(windows), allow(dead_code))] // the Windows menu enumerates ids; macOS refreshes through NSMenu
pub fn ids(entries: &[Entry]) -> Vec<u16> {
    let mut out = Vec::new();
    for e in entries {
        match e {
            Entry::Item { id, .. } => out.push(*id),
            Entry::Sub(_, inner) => out.extend(ids(inner)),
            Entry::Controls => out.push(id::RESET_CONTROLS),
            Entry::Note(_) | Entry::Separator => {}
        }
    }
    out
}

/// What only the host's window can do.
pub enum Action {
    FullScreen,
    /// A window of this height (16:9, unless the game renders at the window's shape).
    Size(u32),
    /// Start setting the binding of SWITCH_INPUTS[i] from the next key, mouse or controller button (Windows; macOS opens
    /// the Controls window).
    Bind(#[cfg_attr(not(windows), allow(dead_code))] usize),
    /// Show the Controls window.
    Controls,
}

/// The running title as the menu names it: its name and version ("Tears of the Kingdom 1.1.2").
pub fn title_label() -> String {
    let p = crate::profile::active();
    let name = p.name.strip_prefix("The Legend of Zelda: ").unwrap_or(p.name);
    // The version the profile matched, else the game's control data's display version.
    let version = crate::profile::active_version().map(|v| v.version_string.to_string()).or_else(|| {
        crate::settings::get().files.game_dir.as_deref().and_then(|d| crate::game::control_of(d)).and_then(|c| c.version)
    });
    match version {
        Some(v) => format!("{name} {v}"),
        None => name.to_string(),
    }
}

/// The app's mods (one folder each, or one mod's romfs/exefs at the top), and whether each has code (ExeFS: on Windows
/// built-in mods' code is lifted into the app, later mods' is compiled while the game runs; loaded at start natively).
pub fn mods() -> Vec<(String, bool)> {
    if crate::settings::get().files.no_mods {
        return Vec::new();
    }
    let has_code = |d: &std::path::Path| crate::mods::mod_subdir(d, "exefs").is_dir() || crate::mods::has_exefs_nsp(d);
    // The app's built-in mods and those added to the data directory after the build (horizon::fs::mod_roots), turned
    // off or not, by the names files.disabled_mods holds.
    crate::horizon::fs::all_mods().into_iter().map(|(name, dir)| (name, has_code(&dir))).collect()
}

/// Mods turned off (files.disabled_mods), as the menu has changed them since the launch.
static DISABLED_MODS: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

fn mod_enabled(name: &str) -> bool {
    let mut d = DISABLED_MODS.lock().unwrap();
    !d.get_or_insert_with(|| crate::settings::get().files.disabled_mods.clone()).iter().any(|n| n == name)
}

/// Turns mod `name` on or off: remembered for the game (files.disabled_mods, applies at the next launch), and applied at
/// once for a code mod added after the build on a platform with live patches (desktop); built-in and file mods still
/// take effect at the next launch.
fn toggle_mod(name: &str) {
    let mut d = DISABLED_MODS.lock().unwrap();
    let list = d.get_or_insert_with(|| crate::settings::get().files.disabled_mods.clone());
    #[cfg_attr(not(windows), allow(unused_variables))]
    let now_enabled = if let Some(i) = list.iter().position(|n| n == name) {
        list.remove(i);
        true
    } else {
        list.push(name.to_string());
        false
    };
    let list = list.clone();
    drop(d);
    crate::config::remember(|p| p.files.disabled_mods = Some(list));
    #[cfg(windows)]
    if crate::guest::exec::live_patch::enabled() && crate::guest::mod_patches::mod_has_live_code(name) {
        unsafe { crate::guest::mod_patches::set_mod_code_active(name, now_enabled) };
    }
}

/// The mod behind menu command `cmd`.
fn mod_of(cmd: u16) -> Option<String> {
    let i = cmd.checked_sub(id::MOD).filter(|&i| i < MODS)?;
    mods().into_iter().nth(i as usize).map(|(name, _)| name)
}

/// The cheats of the mods' cheat files, each a switch (guest/cheats; master cheats always run and are not listed).
fn cheats() -> Vec<Entry> {
    let files = crate::guest::cheats::files();
    crate::guest::cheats::listed()
        .into_iter()
        .take(CHEATS as usize)
        .enumerate()
        .map(|(i, (f, c))| {
            let name = &files[f].cheats[c].name;
            // Which mod a cheat is from, once there is more than one.
            let label = if files.len() > 1 { format!("{}: {name}", files[f].mod_name) } else { name.clone() };
            item(&label, id::CHEAT + i as u16)
        })
        .collect()
}

/// The cheat behind menu command `cmd`: (file, cheat).
fn cheat_of(cmd: u16) -> Option<(usize, usize)> {
    let i = cmd.checked_sub(id::CHEAT).filter(|&i| i < CHEATS)?;
    crate::guest::cheats::listed().get(i as usize).copied()
}

/// A mod as the Mods menu lists it.
pub fn mod_label(name: &str, code: bool) -> String {
    if code && cfg!(windows) {
        format!("{name} (code: set when the app was built)")
    } else {
        name.to_string()
    }
}

/// Why the limit `fps` cannot be reached, if it cannot: above the title's own rate only where its game time follows real
/// time (otherwise it would run fast), and with vsync not above the display's refresh.
pub fn unreachable(fps: u32) -> Option<&'static str> {
    let refresh = live::refresh_rate();
    if fps > 60 && !crate::profile::real_time() {
        Some("needs Variable Frame Rate")
    } else if overlay::is_vsync() && refresh != 0 && fps > refresh + 1 {
        Some("above the display's refresh rate: VSync is on")
    } else {
        None
    }
}

pub fn limit_label(fps: u32) -> String {
    if fps == 30 {
        "30 fps (original)".to_string()
    } else {
        format!("{fps} fps")
    }
}

/// An anisotropic filtering choice's label.
pub fn anisotropy_label(samples: u32) -> String {
    if samples <= 1 {
        "Game's own".to_string()
    } else {
        format!("{samples}×")
    }
}

/// The Unity Frame Rate menu's choices (unity.unity_frame_rate; 0: the game's own).
const UNITY_FRAME_RATES: [u32; 5] = [0, 30, 60, 120, crate::settings::UNITY_UNLIMITED];
/// The Unity Level of Detail menu's choices (unity.unity_lod_bias, percent of the game's own).
const UNITY_LOD_BIASES: [u32; 4] = [100, 150, 200, 300];

/// The Texture Size menu's choices: (unity.unity_texture_size, label).
const TEXTURE_SIZES: [(i32, &str); 5] =
    [(-1, "Game's own"), (0, "Full"), (1, "Half"), (2, "Quarter"), (3, "Eighth")];

/// A field of view choice's label.
pub fn field_of_view_label(percent: u32) -> String {
    if percent == 100 {
        "Game's own (100%)".to_string()
    } else {
        format!("{percent}%")
    }
}

/// A limit's label with why it is greyed, if it is (menus have no tooltips).
pub fn limit_item_label(fps: u32) -> String {
    match unreachable(fps) {
        Some(w) => format!("{} ({w})", limit_label(fps)),
        None => limit_label(fps),
    }
}

/// The limit the menu shows: the one in effect (30 at the stock setting; with vsync, no more than the display's refresh).
pub fn limit() -> u32 {
    if overlay::fps_mode() == FpsMode::Stock30 {
        return 30;
    }
    let (fps, refresh) = (live::frame_limit(), live::refresh_rate());
    if overlay::is_vsync() && refresh != 0 && fps > refresh + 1 {
        LIMITS.iter().copied().filter(|&l| l <= refresh + 1).max().unwrap_or(30)
    } else {
        fps
    }
}

/// A Controls entry: the input, then (right-aligned) what it is bound to.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn bind_label(s: input::SwitchInput) -> String {
    format!("{}\t{}", s.label(), input::binding_label(input::bindings()[s.index()]))
}

/// Whether item `cmd` shows a check mark (None: it is not a switch or a choice).
pub fn checked(cmd: u16) -> Option<bool> {
    let handheld = crate::horizon::oe::is_handheld();
    let (ab, _) = live::swaps();
    Some(match cmd {
        id::DOCKED => !handheld,
        id::HANDHELD => handheld,
        id::VSYNC => overlay::is_vsync(),
        id::LOW_LATENCY => overlay::is_low_latency(),
        id::FPS_TITLE => live::fps_in_title(),
        id::PERF_OVERLAY => overlay::is_overlay_enabled(),
        id::SHADER_INDICATOR => crate::perf_stats::is_shader_indicator(),
        c if (id::LIMIT..id::LIMIT + 200).contains(&c) => (c - id::LIMIT) as u32 == limit(),
        c if (id::PRESENT..id::PRESENT + 3).contains(&c) => (c - id::PRESENT) as u32 == live::chosen_present_mode() as u32,
        id::ASYNC_SHADERS => overlay::is_async_shaders(),
        c if (id::ANISOTROPY..id::ANISOTROPY + 17).contains(&c) => (c - id::ANISOTROPY) as u32 == crate::gpu::anisotropy(),
        c if (id::DRAW_DISTANCE..id::DRAW_DISTANCE + 9).contains(&c) => (c - id::DRAW_DISTANCE) as u32 * 25 == crate::profile::games::botw::enhancements::draw_distance::percent(),
        c if (id::RESOLUTION..id::RESOLUTION + 5).contains(&c) => {
            let chosen = RESOLUTION_CHOSEN.load(std::sync::atomic::Ordering::Relaxed);
            let k = if chosen != 0 { chosen } else { crate::settings::get().graphics.resolution_scale.clamp(1, 4) };
            (c - id::RESOLUTION) as u32 == k
        }
        id::MUTE => live::muted(),
        c if (id::VOLUME..id::VOLUME + 101).contains(&c) => (c - id::VOLUME) as u32 == live::volume(),
        id::BY_LABEL => !ab,
        id::BY_POSITION => ab,
        id::VIBRATION => !live::rumble(),
        c if (id::STRENGTH..id::STRENGTH + 201).contains(&c) => live::rumble() && (c - id::STRENGTH) as u32 == live::rumble_percent(),
        id::TOUCH => live::touch(),
        id::REAL_TIME => live::real_time_speed(),
        id::DYNAMIC_ASPECT => live::dynamic_aspect(),
        c if (id::TEXTURE_SIZE..id::TEXTURE_SIZE + TEXTURE_SIZES.len() as u16).contains(&c) => (c - id::TEXTURE_SIZE) as i32 - 1 == live::unity().texture_size,
        c if (id::UNITY_FRAME_RATE..id::UNITY_FRAME_RATE + UNITY_FRAME_RATES.len() as u16).contains(&c) => {
            UNITY_FRAME_RATES[(c - id::UNITY_FRAME_RATE) as usize] == live::unity().frame_rate
        }
        c if (id::UNITY_LOD_BIAS..id::UNITY_LOD_BIAS + UNITY_LOD_BIASES.len() as u16).contains(&c) => {
            UNITY_LOD_BIASES[(c - id::UNITY_LOD_BIAS) as usize] == live::unity().lod_bias_percent
        }
        c if (id::FIELD_OF_VIEW..id::FIELD_OF_VIEW + 151).contains(&c) => {
            (c - id::FIELD_OF_VIEW) as u32 == crate::profile::libs::sead::projection_aspect::field_of_view()
        }
        id::MOUSE_LOOK => live::mouse_look(),
        id::STICK_TILT => live::stick_tilt(),
        id::EXACT_MOUSE_AIM => live::exact_mouse_aim(),
        id::DEBUG_CAMERA => crate::profile::debug_camera() == Some(true),
        c if switch_of(c).is_some() => (switch_of(c).unwrap().get)(),
        c if mod_of(c).is_some() => mod_enabled(&mod_of(c).unwrap()),
        c if cheat_of(c).is_some() => {
            let (f, n) = cheat_of(c).unwrap();
            crate::guest::cheats::is_enabled(f, n)
        }
        _ => return None,
    })
}

/// Whether item `cmd` can be chosen now.
pub fn enabled(cmd: u16) -> bool {
    match cmd {
        c if (id::LIMIT..id::LIMIT + 200).contains(&c) => unreachable((c - id::LIMIT) as u32).is_none(),
        // Exact aim works through mouse look.
        id::EXACT_MOUSE_AIM => live::mouse_look(),
        id::UNITY_UNAVAILABLE => false,
        _ => true,
    }
}

/// Opens `dir` in the platform's file browser.
fn open(dir: Option<std::path::PathBuf>) {
    match dir {
        Some(d) => {
            let _ = std::fs::create_dir_all(&d);
            let browser = if cfg!(windows) { "explorer.exe" } else { "open" };
            let _ = std::process::Command::new(browser).arg(&d).spawn();
        }
        None => println!("[!] Menu: no such folder for this game"),
    }
}

/// Starts this program again with the same arguments, then leaves (the guest has no clean shutdown).
pub fn restart() -> ! {
    match std::env::current_exe() {
        Ok(exe) => {
            if let Err(e) = std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn() {
                println!("[!] Restart: {e}");
            }
        }
        Err(e) => println!("[!] Restart: {e}"),
    }
    std::process::exit(0)
}

/// Does what item `cmd` says. Err: an action the host's window does; Ok(false): not a menu command.
pub fn command(cmd: u16) -> Result<bool, Action> {
    let data = || crate::profile::data_dir().map(|d| d.to_path_buf());
    match cmd {
        id::DATA_FOLDER => open(data()),
        id::RESTART => restart(),
        id::QUIT => {
            crate::horizon::call_log::note_quit();
            println!("[+] Display: quit requested; exiting");
            std::process::exit(0)
        }
        id::DOCKED | id::HANDHELD => {
            let handheld = cmd == id::HANDHELD;
            crate::horizon::oe::set_handheld(handheld);
            crate::config::remember(|p| p.system.handheld = Some(handheld));
        }
        id::VSYNC => {
            let on = overlay::toggle_vsync();
            crate::config::remember(|p| p.display.no_vsync = Some(!on));
        }
        id::LOW_LATENCY => {
            let on = overlay::toggle_low_latency();
            crate::config::remember(|p| p.display.low_latency = Some(on));
        }
        id::FULL_SCREEN => return Err(Action::FullScreen),
        id::PERF_OVERLAY => {
            let on = overlay::toggle_overlay();
            crate::config::remember(|p| p.display.perf_overlay = Some(on));
        }
        id::SHADER_INDICATOR => {
            let on = crate::perf_stats::toggle_shader_indicator();
            crate::config::remember(|p| p.display.shader_indicator = Some(on));
        }
        id::FPS_TITLE => live::set_fps_in_title(!live::fps_in_title()),
        c if (id::LIMIT..id::LIMIT + 200).contains(&c) => {
            let fps = (c - id::LIMIT) as u32;
            let mode = if fps == 30 { FpsMode::Stock30 } else { FpsMode::Unlocked };
            overlay::set_fps_mode(mode);
            crate::config::remember(|p| p.system.fps = Some(mode));
            if fps != 30 {
                live::set_frame_limit(fps);
            }
            println!("[+] Display: frame-rate limit {fps} fps");
        }
        c if (id::PRESENT..id::PRESENT + 3).contains(&c) => {
            use crate::settings::PresentMode::*;
            let m = [Standard, Adaptive, DisplayLink][(c - id::PRESENT) as usize];
            live::set_present_mode(m);
            println!("[+] Display: presentation {m:?}");
        }
        c if (id::SIZE..id::SIZE + 2000).contains(&c) => return Err(Action::Size((c - id::SIZE) as u32)),
        id::ASYNC_SHADERS => {
            let on = overlay::toggle_async_shaders();
            crate::config::remember(|p| p.graphics.async_pipelines = Some(on));
        }
        c if (id::RESOLUTION..id::RESOLUTION + 5).contains(&c) => {
            let k = (c - id::RESOLUTION) as u32;
            RESOLUTION_CHOSEN.store(k, std::sync::atomic::Ordering::Relaxed);
            crate::config::remember(|s| s.graphics.resolution_scale = Some(k));
            println!("[+] Graphics: rendering resolution {} after a restart", resolution_label(k));
        }
        c if (id::DRAW_DISTANCE..id::DRAW_DISTANCE + 9).contains(&c) => {
            let p = (c - id::DRAW_DISTANCE) as u32 * 25;
            crate::profile::games::botw::enhancements::draw_distance::set_percent(p);
            crate::config::remember(|s| s.botw.enhancements.draw_distance = Some(p));
            println!("[+] Graphics: draw distance {p}%");
        }
        c if (id::ANISOTROPY..id::ANISOTROPY + 17).contains(&c) => {
            let n = (c - id::ANISOTROPY) as u32;
            crate::gpu::set_anisotropy(n);
            crate::config::remember(|p| p.graphics.anisotropy = Some(n));
            println!("[+] Graphics: anisotropic filtering {}", anisotropy_label(n));
        }
        id::SHADER_CACHE => {
            let own = if cfg!(target_vendor = "apple") && crate::settings::get().graphics.gpu != crate::settings::GpuBackend::Vulkan {
                "shader_cache"
            } else {
                "vulkan_stages"
            };
            open(crate::settings::get().files.shader_cache.clone().or_else(|| crate::profile::data_subdir(own)))
        }
        id::MUTE => live::set_muted(!live::muted()),
        c if (id::VOLUME..id::VOLUME + 101).contains(&c) => live::set_volume((c - id::VOLUME) as u32),
        id::BY_LABEL | id::BY_POSITION => {
            let p = cmd == id::BY_POSITION;
            live::set_swaps(p, p);
        }
        id::VIBRATION => live::set_rumble(false),
        c if (id::STRENGTH..id::STRENGTH + 201).contains(&c) => {
            live::set_rumble(true);
            live::set_rumble_percent((c - id::STRENGTH) as u32);
        }
        id::TOUCH => live::set_touch(!live::touch()),
        id::REAL_TIME => live::set_real_time_speed(!live::real_time_speed()),
        id::DYNAMIC_ASPECT => live::set_dynamic_aspect(!live::dynamic_aspect()),
        c if (id::TEXTURE_SIZE..id::TEXTURE_SIZE + TEXTURE_SIZES.len() as u16).contains(&c) => live::set_unity_texture_size((c - id::TEXTURE_SIZE) as i32 - 1),
        c if (id::UNITY_FRAME_RATE..id::UNITY_FRAME_RATE + UNITY_FRAME_RATES.len() as u16).contains(&c) => {
            live::set_unity_frame_rate(UNITY_FRAME_RATES[(c - id::UNITY_FRAME_RATE) as usize])
        }
        c if (id::UNITY_LOD_BIAS..id::UNITY_LOD_BIAS + UNITY_LOD_BIASES.len() as u16).contains(&c) => {
            live::set_unity_lod_bias(UNITY_LOD_BIASES[(c - id::UNITY_LOD_BIAS) as usize])
        }
        c if (id::FIELD_OF_VIEW..id::FIELD_OF_VIEW + 151).contains(&c) => {
            let p = (c - id::FIELD_OF_VIEW) as u32;
            crate::profile::libs::sead::projection_aspect::set_field_of_view(p);
            crate::config::remember(|s| s.botw.enhancements.field_of_view = Some(p));
            println!("[+] Display: field of view {}", field_of_view_label(p));
        }
        id::MOUSE_LOOK => live::set_mouse_look(!live::mouse_look()),
        id::STICK_TILT => live::set_stick_tilt(!live::stick_tilt()),
        id::EXACT_MOUSE_AIM => live::set_exact_mouse_aim(!live::exact_mouse_aim()),
        id::DEBUG_CAMERA => crate::profile::set_debug_camera(crate::profile::debug_camera() != Some(true)),
        c if (id::DEBUG_SCENE..id::DEBUG_SCENE + 64).contains(&c) => {
            if let Some(&s) = crate::profile::debug_scenes().get((c - id::DEBUG_SCENE) as usize) {
                crate::profile::load_debug_scene(s);
            }
        }
        c if switch_of(c).is_some() => {
            let s = switch_of(c).unwrap();
            let on = !(s.get)();
            (s.set)(on);
            if let Some(remember) = s.remember {
                remember(on);
            }
        }
        id::SAVE_FOLDER => open(crate::settings::get().files.save_dir.clone().or_else(|| crate::profile::data_subdir("save"))),
        id::CAPTURE if crate::settings::get().dump.captures => {
            crate::gpu::history::request();
            println!("[+] Capture requested: the frame history is written at the next present");
        }
        id::LOG => open(data()),
        c if (id::BIND..id::BIND + input::SWITCH_INPUTS.len() as u16).contains(&c) => return Err(Action::Bind((c - id::BIND) as usize)),
        id::RESET_CONTROLS => {
            input::set_bindings(input::default_bindings());
            println!("[+] Input: controls reset to the defaults");
        }
        id::CONTROLS => return Err(Action::Controls),
        c if mod_of(c).is_some() => toggle_mod(&mod_of(c).unwrap()),
        c if cheat_of(c).is_some() => {
            let (f, n) = cheat_of(c).unwrap();
            crate::guest::cheats::set_enabled(f, n, !crate::guest::cheats::is_enabled(f, n));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The id ranges `command` matches never overlap, or a click is taken for another item.
    #[test]
    fn menu_id_ranges_are_apart() {
        let n = input::SWITCH_INPUTS.len() as u16;
        let ranges = [
            ("limit", id::LIMIT, id::LIMIT + 200),
            ("size", id::SIZE, id::SIZE + 2000),
            ("volume", id::VOLUME, id::VOLUME + 101),
            ("anisotropy", id::ANISOTROPY, id::ANISOTROPY + 17),
            ("draw distance", id::DRAW_DISTANCE, id::DRAW_DISTANCE + 9),
            ("resolution", id::RESOLUTION, id::RESOLUTION + 5),
            ("presentation", id::PRESENT, id::PRESENT + 3),
            ("strength", id::STRENGTH, id::STRENGTH + 201),
            ("bind", id::BIND, id::BIND + n),
            ("reset controls", id::RESET_CONTROLS, id::RESET_CONTROLS + 1),
            ("controls", id::CONTROLS, id::CONTROLS + 1),
            ("cheats", id::CHEAT, id::CHEAT + CHEATS),
            ("mods", id::MOD, id::MOD + MODS),
            ("texture size", id::TEXTURE_SIZE, id::TEXTURE_SIZE + TEXTURE_SIZES.len() as u16),
            ("unity frame rate", id::UNITY_FRAME_RATE, id::UNITY_FRAME_RATE + UNITY_FRAME_RATES.len() as u16),
            ("unity lod bias", id::UNITY_LOD_BIAS, id::UNITY_LOD_BIAS + UNITY_LOD_BIASES.len() as u16),
            ("field of view", id::FIELD_OF_VIEW, id::FIELD_OF_VIEW + 151),
        ];
        for (i, a) in ranges.iter().enumerate() {
            for b in &ranges[i + 1..] {
                assert!(a.2 <= b.1 || b.2 <= a.1, "{} and {} overlap", a.0, b.0);
            }
            for single in [id::VSYNC, id::LOW_LATENCY, id::PERF_OVERLAY, id::SHADER_INDICATOR, id::TOUCH, id::MOUSE_LOOK, id::STICK_TILT, id::EXACT_MOUSE_AIM, id::VIBRATION, id::LOG, id::CAPTURE, id::UNITY_UNAVAILABLE] {
                assert!(!(a.1..a.2).contains(&single), "{} holds {single}", a.0);
            }
        }
    }
}
