// A Windows app: a folder that runs the game when nxport.exe in it is started without arguments. The engine finds what
// the folder carries itself (nxport_enginelib::config::app_bundle_layer, as a macOS app finds its Contents/Resources):
//
//   nxport.exe                 the engine: the builder itself, which runs the game by that name (the lifted code must
//                              match the code its engine patches), marked a GUI program: no console window opens with it
//   SDL3.dll                   the window, input and audio layer the engine links against (opus.dll too, when one
//                              ships with the builder)
//   settings.toml              the settings it was built with; it marks the folder as an app
//   guest.dll, modules.txt     the game's code, lifted and compiled with those settings (lift, compile)
//   Dump/ExeFS, Dump/RomFS     the game files, when they are copied in; otherwise settings.toml names the dump
//   Mods/                      the mods for this game, when there are any; mods added to it stay when it is built again
//   built_mods.txt             what of it the build put there
//   shader_cache/              the Vulkan shader cache built with the app (vulkan_precompile), when shaders are
//                              translated ahead of time; the engine adds what it translates in play
//   shader_cache/pipelines.txt the render pipelines to compile at the first draw (the shared list at build time)
//
// Saves, the log and the caches the engine fills go to the game's data directory (%APPDATA%\nxport\games\<title id>).

use std::path::{Path, PathBuf};

pub struct Options<'a> {
    pub dump: &'a Path,
    /// A mod, or a directory of mods; those for other programs are left out.
    pub mods: Option<&'a Path>,
    pub app: &'a Path,
    /// The settings above the game's profile.
    pub edits: nxport_enginelib::settings::SettingsPatch,
    /// Copy the game files in; otherwise the app reads them from `dump`.
    pub bundle_game: bool,
    pub pipeline_list: Option<&'a Path>,
    /// The Vulkan shader cache's root (vulkan_precompile's output: a directory per translator build).
    pub shader_cache: Option<&'a Path>,
}

/// The engine the app runs: on Windows this program, which links the engine and starts it when it is named nxport.exe
/// (nxport-builder's main). The code it lifts calls into the engine it was built with (HLE trampolines, hooks), so the
/// app carries that one. Elsewhere the Windows builder of the same commit, which a release puts beside this one as
/// windows/nxport.exe.
pub fn engine() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(windows) {
        return Ok(me);
    }
    let beside = me.with_file_name("windows").join("nxport.exe");
    beside.is_file().then_some(beside.clone()).ok_or_else(|| {
        format!("{}: no Windows engine (a release of the builder carries it there, built from the same source)", beside.display())
    })
}

/// SDL3.dll, the library the Windows engine is built against (vendor/SDL3).
#[cfg(windows)]
const SDL3_DLL: &[u8] = nxport_enginelib::sdl_library::DLL;
#[cfg(not(windows))]
const SDL3_DLL: &[u8] = include_bytes!("../../../../vendor/SDL3/lib/SDL3.dll");

/// Lays out the app folder, all but the guest library: the engine, the settings, mods, the game files and the pipeline
/// list. Returns the directory the app's mods are in, if it has any (the code is lifted with them).
pub fn pack(o: &Options) -> Result<Option<PathBuf>, String> {
    let tid = nxport_enginelib::profile::identify(o.dump).title_id.ok_or("no program id in ExeFS/main.npdm")?;
    mkdir(o.app)?;
    println!("  Copying the engine");
    let engine = engine()?;
    // Made in the temporary directory and copied in finished: Explorer holds an app's nxport.exe open while it reads
    // its icon, and the icon's update needs it to itself.
    let exe = std::env::temp_dir().join(format!("nxport-app-{}.exe", std::process::id()));
    let made = copy(&engine, &exe).and_then(|()| for_game(&exe, o.dump, tid)).and_then(|()| copy(&exe, &o.app.join("nxport.exe")));
    let _ = std::fs::remove_file(&exe);
    made?;
    // Windows looks for a program's DLLs in its own directory first: SDL3.dll from the copy the engine carries.
    let sdl = o.app.join("SDL3.dll");
    std::fs::write(&sdl, SDL3_DLL).map_err(|e| format!("{}: {e}", sdl.display()))?;

    let mods = o.app.join("Mods");
    // What the last build put there goes first: a source inside the folder would go with it.
    if let (Some(src), Ok(dst)) = (o.mods.and_then(|m| m.canonicalize().ok()), mods.canonicalize()) {
        if src.starts_with(&dst) {
            return Err(format!("the mods folder {} is inside the app's own Mods folder", src.display()).into());
        }
    }
    remove_built_mods(o.app)?;
    let mut built = Vec::new();
    if let Some(m) = o.mods.filter(|m| m.is_dir()) {
        let single = nxport_enginelib::mods::is_mod_dir(m);
        let candidates: Vec<(PathBuf, PathBuf)> = if single {
            vec![(m.to_path_buf(), mods.clone())]
        } else {
            entries(m)?.into_iter().filter(|p| p.is_dir()).map(|p| (p.clone(), mods.join(p.file_name().unwrap_or_default()))).collect()
        };
        for (src, dest) in candidates {
            if for_program(&src, tid) {
                println!("  Copying mod {}", src.display());
                crate::mod_check::report(&src, tid, o.dump);
                // Listed before it is copied: a build that stops here is cleaned up by the next one.
                let copied = if single { entries(&src)? } else { vec![dest.clone()] };
                // Not what was there already: the copy goes into it, and it stays with the rest that was added.
                let new = copied.iter().filter_map(|p| p.file_name()).filter(|n| !mods.join(n).exists());
                built.extend(new.map(|n| n.to_string_lossy().into_owned()));
                let list = o.app.join(BUILT_MODS);
                std::fs::write(&list, built.join("\n")).map_err(|e| format!("{}: {e}", list.display()))?;
                copy_tree(&src, &dest)?;
            } else {
                println!("  [!] Skipping mod '{}': for another program than {tid:016X}", src.display());
            }
        }
    }
    let mut any_mods = false;
    if mods.is_dir() {
        for p in entries(&mods)? {
            any_mods = true;
            if !p.file_name().is_some_and(|n| built.iter().any(|b| n == b.as_str())) {
                println!("  Keeping {}, which was there before", p.display());
            }
        }
    }

    // Without mods of its own the app takes the game's data directory's mods folder (mods added after the build; code
    // mods reach the lifted code through live patches).
    let mut settings = o.edits.clone();
    // Without its files the app asks for them by this (host/game_files.rs).
    settings.files.title_id = Some(format!("{tid:016x}"));
    // Made on another OS (a Mac): this host's paths mean nothing on the PC the app runs on; the app asks for the game.
    let cross = !cfg!(windows);
    if cross {
        settings.files.system_data_dir = None;
    }
    if o.bundle_game {
        println!("  Copying the game files (ExeFS, RomFS)");
        for d in ["ExeFS", "RomFS"] {
            if o.dump.join(d).is_dir() {
                copy_tree(&o.dump.join(d), &o.app.join("Dump").join(d))?;
            }
        }
    } else if !cross {
        // Some mounted file systems cannot give a final path (ERROR_UNRECOGNIZED_VOLUME), though they read as any other.
        let dump = std::fs::canonicalize(o.dump)
            .or_else(|_| std::path::absolute(o.dump))
            .map_err(|e| format!("{}: {e}", o.dump.display()))?;
        settings.files.game_dir = Some(plain(dump));
    }
    nxport_enginelib::settings::save_preset(&o.app.join("settings.toml"), &settings)?;

    // Kept from an earlier build: what the app translated in play stays (the engine itself drops the directories of
    // other translator builds).
    let cache = o.app.join("shader_cache");
    mkdir(&cache)?;
    if let Some(c) = o.shader_cache.filter(|c| c.is_dir()) {
        println!("  Copying the shader cache");
        copy_tree(c, &cache)?;
    }
    match o.pipeline_list.filter(|l| l.is_file()) {
        Some(list) => copy(list, &cache.join("pipelines.txt"))?,
        None => {
            let _ = std::fs::remove_file(cache.join("pipelines.txt"));
        }
    }
    Ok(any_mods.then_some(mods))
}

/// The file in an app that lists what the build put into its Mods folder, one name a line.
const BUILT_MODS: &str = "built_mods.txt";

/// Takes what the last build put into the app's Mods folder out of it; what was added since stays.
fn remove_built_mods(app: &Path) -> Result<(), String> {
    let list = app.join(BUILT_MODS);
    let Ok(names) = std::fs::read_to_string(&list) else { return Ok(()) };
    for name in names.lines() {
        // A name in the folder, not a way out of it.
        if !matches!(Path::new(name).components().collect::<Vec<_>>()[..], [std::path::Component::Normal(_)]) {
            continue;
        }
        let p = app.join("Mods").join(name);
        let removed = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        match removed {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", p.display())),
            _ => {}
        }
    }
    std::fs::remove_file(&list).map_err(|e| format!("{}: {e}", list.display()))
}

/// What is in a folder.
fn entries(d: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))?.flatten().map(|e| e.path()).collect())
}

/// Makes the engine at `exe` the program of the game in `dump`: a GUI program with the game's icon and name.
fn for_game(exe: &Path, dump: &Path, tid: u64) -> Result<(), String> {
    gui_subsystem(exe)?;
    // The title's icon (the console's, from the dump's control data), for Explorer, the taskbar and the window.
    match crate::app_icon::source(dump, tid).map(|src| (crate::app_icon::ico(&src), src)) {
        Some((Ok(ico), src)) => {
            #[cfg(windows)]
            {
                crate::app_icon::set_exe_icon(exe, &ico)?;
                println!("  Icon from {}", src.display());
            }
            // Resources are written with Windows' own calls.
            #[cfg(not(windows))]
            {
                let _ = (ico, src);
                println!("  [!] The icon is set only when the app is built on Windows: this one keeps the default");
            }
        }
        // The game plays without its icon.
        Some((Err(e), _)) => println!("  [!] The icon cannot be read ({e}): the app keeps the default"),
        None => println!("  [!] No icon in the dump (control/icon_*.dat or Logo/{tid:016x}.png): the app keeps the default"),
    }
    // The game's name as the program's description: what Task Manager and Explorer show for it (the engine is the builder,
    // whose own description says what the builder does).
    if let Some(control) = nxport_enginelib::game::control_of(dump).filter(|c| c.title.is_some()) {
        #[cfg(windows)]
        crate::app_icon::set_exe_version(exe, &crate::app_icon::version_resource(control.title.as_deref().unwrap_or_default(), control.version.as_deref()))?;
        #[cfg(not(windows))]
        let _ = control;
    }
    Ok(())
}

/// Whether a mod is for program `tid` (one whose folder names no program is taken for any).
fn for_program(m: &Path, tid: u64) -> bool {
    !nxport_enginelib::game::is_other_title_dir(m, tid)
}

/// Marks the program at `exe` a GUI program (the PE optional header's subsystem field): started from Explorer, a
/// console program gets a console window of its own, which an app has no use for (the engine logs to the game's data
/// directory when it has no console, nxport_enginelib::config::app_log).
fn gui_subsystem(exe: &Path) -> Result<(), String> {
    const IMAGE_SUBSYSTEM_WINDOWS_GUI: u16 = 2;
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", exe.display());
    let mut pe = std::fs::read(exe).map_err(|e| err(&e))?;
    let at = |b: &[u8], o: usize| b.get(o..o + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize);
    // e_lfanew at 0x3c, then "PE\0\0", the 20-byte file header, and the optional header with Subsystem at 68.
    let field = at(&pe, 0x3c).filter(|&h| pe.get(h..h + 4) == Some(b"PE\0\0")).map(|h| h + 4 + 20 + 68);
    let Some(field) = field.filter(|&f| f + 2 <= pe.len()) else {
        return Err(err(&"not a PE executable"));
    };
    pe[field..field + 2].copy_from_slice(&IMAGE_SUBSYSTEM_WINDOWS_GUI.to_le_bytes());
    std::fs::write(exe, pe).map_err(|e| err(&e))
}

/// A path as people write it, for the `\\?\C:\` and `\\?\UNC\server\share` canonicalize gives on Windows, which some
/// readers of settings files do not take. A volume without a letter has no other name and keeps its own.
fn plain(p: PathBuf) -> PathBuf {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.into(),
        Some(rest) => rest.strip_prefix(r"UNC\").map_or(p, |share| format!(r"\\{share}").into()),
        None => p,
    }
}

/// The name of the folder or file for the game titled `title`, on Windows: without the characters its file names cannot
/// hold, nor the dots and spaces they cannot end in.
pub fn file_name(title: &str) -> String {
    let kept = title.replace([':', '/', '\\'], " -").replace(|c: char| c.is_control() || r#"<>"|?*"#.contains(c), "");
    match kept.trim_end_matches(['.', ' ']) {
        "" => "Game".into(),
        name => name.into(),
    }
}

fn mkdir(d: &Path) -> Result<(), String> {
    std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::copy(from, to).map(|_| ()).map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))
}

/// Copies a directory tree, leaving files that are already there (same size, not older): rebuilding an app does not
/// copy the game files again.
fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    mkdir(dst)?;
    for e in std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?.flatten() {
        let (from, to) = (e.path(), dst.join(e.file_name()));
        if from.is_dir() {
            copy_tree(&from, &to)?;
            continue;
        }
        let (Ok(a), b) = (from.metadata(), to.metadata()) else { continue };
        let same = b.is_ok_and(|b| b.len() == a.len() && b.modified().ok() >= a.modified().ok());
        if !same {
            copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn engine_executable_is_found() {
        let eng = engine();
        assert!(eng.is_ok(), "engine executable not found: {:?}", eng);
        assert!(eng.unwrap().is_file());
    }

    /// A folder of its own for one test, removed with it.
    struct Folder(PathBuf);

    impl Folder {
        /// With `dump/`, a dump of nothing but its program id.
        fn with_dump(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("nxport-winapp-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let mut npdm = vec![0u8; 0x100];
            npdm[..4].copy_from_slice(b"META");
            npdm[0x70..0x74].copy_from_slice(&0x80u32.to_le_bytes());
            npdm[0x80..0x84].copy_from_slice(b"ACI0");
            npdm[0x90..0x98].copy_from_slice(&0x0100_0000_0000_1234u64.to_le_bytes());
            std::fs::create_dir_all(dir.join("dump/ExeFS")).unwrap();
            std::fs::write(dir.join("dump/ExeFS/main.npdm"), npdm).unwrap();
            Folder(dir)
        }

        fn pack(&self, mods: Option<&Path>) -> Result<Option<PathBuf>, String> {
            pack(&Options {
                dump: &self.0.join("dump"),
                mods,
                app: &self.0.join("app"),
                edits: nxport_enginelib::settings::SettingsPatch::default(),
                bundle_game: false,
                pipeline_list: None,
                shader_cache: None,
            })
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn paths_are_written_as_people_write_them() {
        for (given, written) in [
            (r"\\?\C:\Games\Dump", r"C:\Games\Dump"),
            (r"\\?\UNC\nas\games\Dump", r"\\nas\games\Dump"),
            (r"\\?\Volume{1b2c}\Dump", r"\\?\Volume{1b2c}\Dump"),
            (r"D:\Dump", r"D:\Dump"),
        ] {
            assert_eq!(plain(given.into()), PathBuf::from(written));
        }
    }

    #[test]
    fn a_title_makes_a_name_windows_takes() {
        for (title, name) in [
            ("The Legend of Zelda: Breath of the Wild", "The Legend of Zelda - Breath of the Wild"),
            ("What the Golf?", "What the Golf"),
            ("A \"B\" <C>|*...", "A B C"),
            ("Pok\u{e9}mon", "Pok\u{e9}mon"),
            ("???", "Game"),
        ] {
            assert_eq!(file_name(title), name);
        }
    }

    /// One test: a process packs one app at a time (the engine's temporary copy has one name).
    #[test]
    fn an_app_is_laid_out_and_mods_inside_its_own_are_refused() {
        let f = Folder::with_dump("pack");
        assert_eq!(f.pack(None), Ok(None));
        for name in ["nxport.exe", "SDL3.dll", "settings.toml"] {
            assert!(f.0.join("app").join(name).is_file(), "{name} is missing");
        }

        // An icon that cannot be read is no reason to have no app.
        std::fs::create_dir_all(f.0.join("dump/control")).unwrap();
        std::fs::write(f.0.join("dump/control/icon_AmericanEnglish.dat"), "not a picture").unwrap();
        assert_eq!(f.pack(None), Ok(None));

        // The Mods folder is made again from the mods given: those inside it are refused, not deleted.
        let own = f.0.join("app/Mods/mine/romfs");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("file"), "mod").unwrap();
        for source in ["app/Mods", "app/Mods/mine"] {
            let refused = f.pack(Some(&f.0.join(source))).unwrap_err();
            assert!(refused.contains("inside the app's own Mods folder"), "{refused}");
            assert!(own.join("file").is_file(), "{source} was deleted");
        }

        // A build's own mods go with the next build, those added stay, whatever they are called.
        for m in ["given/a/romfs", "given/mine/romfs"] {
            std::fs::create_dir_all(f.0.join(m)).unwrap();
            std::fs::write(f.0.join(m).join("new"), "mod").unwrap();
        }
        let mods = f.0.join("app/Mods");
        assert_eq!(f.pack(Some(&f.0.join("given"))), Ok(Some(mods.clone())));
        assert!(mods.join("a/romfs/new").is_file() && own.join("file").is_file());
        assert_eq!(f.pack(None), Ok(Some(mods.clone())));
        assert!(!mods.join("a").exists() && own.join("file").is_file());
    }
}

#[cfg(test)]
mod built_mods_tests {
    use super::*;

    #[test]
    fn only_what_a_build_listed_is_removed() {
        let app = std::env::temp_dir().join(format!("nxport-built-mods-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&app);
        for d in ["Mods/built/romfs", "Mods/added/romfs", "saves"] {
            std::fs::create_dir_all(app.join(d)).unwrap();
        }
        // No list (an app built before there was one): all of it stays.
        assert_eq!(remove_built_mods(&app), Ok(()));
        assert!(app.join("Mods/built").is_dir());
        std::fs::write(app.join(BUILT_MODS), "built\n../saves\ngone\n.\n").unwrap();
        assert_eq!(remove_built_mods(&app), Ok(()));
        assert!(!app.join("Mods/built").exists() && app.join("Mods/added/romfs").is_dir() && app.join("saves").is_dir());
        assert!(!app.join(BUILT_MODS).exists());
        std::fs::remove_dir_all(&app).unwrap();
    }
}
