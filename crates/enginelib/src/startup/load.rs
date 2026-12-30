// Settings, and the game loaded and patched by them.

use super::*;

/// The settings of a run; when they name no folder with the game's files (an app built without them, on another
/// computer, or the folder moved) the player is asked for one (host/game_files.rs), remembered for the game.
pub(super) fn with_game_files(mut layers: Vec<settings::SettingsPatch>) -> Result<settings::Settings, String> {
    let s = resolve_settings(layers.clone());
    // Tools the builder runs through the engine load no game.
    if s.graphics.build_pipeline_archive.is_some() {
        return Ok(s);
    }
    let title = s.files.title_id.as_deref().and_then(|t| u64::from_str_radix(t, 16).ok());
    if s.files.game_dir.as_deref().is_some_and(|d| host::game_files::holds(d, title)) {
        return Ok(s);
    }
    let missing = || match &s.files.game_dir {
        Some(d) => format!("no game files at {} (a folder with ExeFS and RomFS)", d.display()),
        None => "no game files: --game-dir=<a folder with ExeFS and RomFS>".into(),
    };
    let asked = if s.display.headless { None } else { host::game_files::ask(title, "") };
    let Some(dir) = asked else { return Err(missing()) };
    if let Some(t) = game::title_id_of(&dir) {
        config::remember_for(t, |p| p.files.game_dir = Some(dir.clone()));
    }
    let mut picked = settings::SettingsPatch::default();
    picked.files.game_dir = Some(dir);
    layers.push(picked);
    Ok(resolve_settings(layers))
}

/// The settings a run with `layers` uses: the platform's profile, where the program is installed, the game's profile
/// (found from the dump the other layers name), then above it the settings the app was built with or the iOS Settings
/// app's choices, then `layers`.
pub(super) fn resolve_settings(layers: Vec<settings::SettingsPatch>) -> settings::Settings {
    use settings::profiles::{self, PLATFORM};
    #[cfg(target_os = "ios")]
    let (platform_env, user) = {
        let (env, user) = host::display::ios_env::setup();
        (Some(env), user)
    };
    #[cfg(not(target_os = "ios"))]
    let (platform_env, user): (
        Option<settings::SettingsPatch>,
        Vec<settings::SettingsPatch>,
    ) = (None, config::app_bundle_settings().into_iter().collect());
    let base: Vec<_> = [profiles::platform(PLATFORM), config::app_bundle_layer()]
        .into_iter()
        .chain(platform_env)
        .collect();
    let provisional = settings::resolve(
        base.iter()
            .cloned()
            .chain(user.iter().cloned())
            .chain(layers.iter().cloned()),
    );
    // From the game's files; else the title an app was built for (its files picked later, remembered per title).
    let title_id = provisional.files.game_dir.as_deref().and_then(game::title_id_of).or_else(|| {
        provisional.files.title_id.as_deref().and_then(|t| u64::from_str_radix(t, 16).ok())
    });
    let game_layers = title_id
        .and_then(profile::for_title)
        .map(|p| profile::layers(p, PLATFORM))
        .unwrap_or_default();
    // What was changed while the game last ran (host/live.rs), above the app's settings.
    let changed = title_id.and_then(config::game_settings);
    settings::resolve(
        base.into_iter()
            .chain(game_layers)
            .chain(user)
            .chain(changed)
            .chain(layers),
    )
}

pub(super) struct Loaded {
    pub(super) mem_space: GuestMemorySpace,
    /// The sdk module: it must outlive the guest (dropping it unmaps the module's memory).
    pub(super) sdk: Option<guest::sdk_loader::SdkModule>,
    /// The mods' module initialisers (label, address), run before main's.
    pub(super) mod_inits: Vec<(String, usize)>,
    /// The mods' modules (label, base, image size, text), for the lifter.
    pub(super) mod_modules: Vec<(String, usize, usize, std::ops::Range<usize>)>,
}

/// Loads the game's modules and the mods' into guest memory and patches them for this host: relocations, HLE bindings,
/// SDK interposition, x18 / tpidr rewrites, game hooks, then makes the code executable. Nothing of the guest has run yet.
pub(super) fn load() -> Result<Loaded, Box<dyn std::error::Error>> {
    // The TSD keys whose offsets patched code embeds (fixed numbers, guest/exec/tls.rs), before anything else creates keys.
    #[cfg(nx_native)]
    {
        let _ = (
            guest::exec::tls::guest_tls_offset(),
            guest::exec::tls::errno_save_offset(),
            guest::exec::tls::x18_slot_offset(),
            guest::exec::tls::hle_stack_offset(),
        );
        unsafe {
            crate::horizon::os::threads::capture_darwin_tsd_shadow();
        }
    }

    // 1. Allocate & populate guest memory space
    let mut mem_space = GuestMemorySpace::allocate()?;

    // 2. Install native Darwin crash & trap handler
    #[cfg(nx_native)]
    unsafe { guest::exec::crash_handler::install_signal_handlers() };

    mem_space.load_sections()?;
    guest::loader::set_main_size(mem_space.bss_off + mem_space.bss_size);

    // 2a. Guest x18 starts at 0: guest code uses it as an ordinary register (guest::exec::trampoline), macOS preserves
    // it, and the HLE trampolines reload this value after each call.
    let x18_ctx_ptr: usize = 0;

    // 2b. The trampoline pool for all HLE calls (make_hle_trampoline): restores the guest's TLS register and x18 on return.
    mem_space
        .init_trampoline_pool(x18_ctx_ptr)
        .map_err(|e| format!("trampoline pool: {e}"))?;

    // Helper macro: bind a Rust HLE function through the trampoline pool.
    // Binds an HLE function to every GOT slot of main's relocations of that kind naming `name`.

    // 2c. Initialize Global Offset Table (GOT) PLT entries with x9-restoring default HLE stub before relocations
    println!("[+] Initializing Global Offset Table (GOT) shims...");
    let default_stub = mem_space.make_hle_trampoline(crate::hle!(horizon::hle::hle_default_stub()));
    mem_space.init_plt_got(default_stub);

    // 2d. Load SDK — must happen before apply_relocations so that undefined
    //     symbols in the main binary that are defined in the SDK (sead, nn::gfx,
    //     libc++ internals, etc.) resolve to live SDK addresses rather than 0.
    //     Also binds SDK's external relocations (malloc, free, etc.) via mem_space trampolines.
    let sdk_path_buf = horizon::fs::exefs_code_file("sdk").unwrap_or_default();
    let sdk_path = sdk_path_buf.to_str().unwrap();
    let loaded = if sdk_path.is_empty() {
        Err("a mod removes it".into())
    } else {
        guest::sdk_loader::load_sdk(sdk_path, &mut mem_space)
    };
    let sdk = match loaded {
        Ok(m) => {
            println!("[+] SDK loaded successfully ({} symbols)", m.symbols.len());
            Some(m)
        }
        Err(e) => {
            eprintln!(
                "[!] SDK load failed ({}); proceeding without SDK (expect null vtable crashes)",
                e
            );
            None
        }
    };

    // 2e. Apply dynamic relocations (now with SDK symbols available and .rela.plt included)
    let rel_count = mem_space.apply_relocations(sdk.as_ref());
    println!(
        "[+] Dynamic Linker: Applied {} in-memory AArch64 relocations.",
        rel_count
    );

    // Program size for nn::os::QueryMemoryInfo (the loaded images; games budget memory with it).
    crate::horizon::os::memory::set_program_size(
        mem_space.bss_off + mem_space.bss_size + sdk.as_ref().map_or(0, |m| m.total_size),
    );
    #[cfg(nx_native)]
    {
        let (stubs, stubs_len) = mem_space.trampoline_range();
        metal::set_hle_stub_range(stubs, stubs + stubs_len);
    }
    // Guest code: main, the mod modules mapped after it, the SDK (--report-guard waits only for faults from there).
    gpu::report_guard::set_guest_code_range(
        mem_space.base_ptr as usize,
        sdk.as_ref()
            .map_or(mem_space.base_ptr as usize + mem_space.total_size, |m| {
                m.base + m.total_size
            }),
    );

    // 2f. ExeFS code mods (IPS / IPS32 / pchtxt) for main and the SDK, before the engine's own code rewriting.
    unsafe {
        let exefs_buf = game::exefs();
        let exefs = exefs_buf.to_str().unwrap();
        let main_id = guest::mod_patches::nso_build_id(&format!("{}/main", exefs));
        let sdk_id = guest::mod_patches::nso_build_id(sdk_path);
        let loaded: Vec<&str> = [&main_id, &sdk_id].into_iter().flatten().map(String::as_str).collect();
        guest::mod_patches::report_other_builds(&loaded);
        if let Some(id) = guest::mod_patches::nso_build_id(&format!("{}/main", exefs)) {
            profile::set_main_build_id(&id);
            profile::log_version(&id);
            let base = mem_space.base_ptr as usize;
            let image = mem_space.bss_off + mem_space.bss_size;
            guest::mod_patches::apply(
                "main",
                &id,
                base,
                image,
                (base, mem_space.text_size),
                platform::os::Prot::ReadWrite,
            );
            // Record the code ranges of mods turned off at launch too, so the Mods menu can turn them on while the game
            // runs (desktop live patches); apply above recorded the enabled ones.
            #[cfg(windows)]
            guest::mod_patches::record_disabled_mods(&id, base, image, (base, mem_space.text_size), platform::os::Prot::ReadWrite);
            horizon::uemalloc::install(base, &id);
        }
        if let (Some(id), Some(sdk_mod)) =
            (guest::mod_patches::nso_build_id(sdk_path), sdk.as_ref())
        {
            guest::mod_patches::apply(
                "sdk",
                &id,
                sdk_mod.base,
                sdk_mod.total_size,
                (sdk_mod.text_start, sdk_mod.text_size),
                platform::os::Prot::ReadExec,
            );
            #[cfg(windows)]
            guest::mod_patches::record_disabled_mods(&id, sdk_mod.base, sdk_mod.total_size, (sdk_mod.text_start, sdk_mod.text_size), platform::os::Prot::ReadExec);
        }
    }

    // 3. Imports the engine replaces are bound by name through horizon::sdk (guest/loader.rs); the rest resolve to the
    //    SDK's own definitions.
    println!(
        "[+] Successfully bound core libc, nn::os, math constants, and NVN entrypoints into GOT."
    );

    // 4. x18 (guest/exec/trampoline.rs): macOS keeps x18 for this process (linked against a macOS SDK < 13, .cargo/config.toml);
    //    where the kernel does not (iOS, the simulator, a macOS build without that link flag) every x18 use of main
    //    and the SDK is rewritten into an island of stubs that keep the value in a TSD slot. Before the SDK
    //    interposition and the tpidr rewrite, so `mrs x18, tpidr_el0` sites are handled by the x18 stubs.
    #[cfg(any(nx_native, windows))]
    if !guest::exec::aot::native_rewrites() {
        // Lifted code keeps x18 in its Cpu.
    } else if guest::exec::trampoline::x18_trampolines() {
        let island = guest::exec::trampoline::TrampolineIsland::new(
            guest::loader::x18_island_area(),
            guest::loader::X18_ISLAND_SIZE,
        )
        .map_err(|e| format!("x18 island: {e}"))?;
        island.set_current_thread_x18(x18_ctx_ptr);
        *guest::exec::trampoline::ISLAND.lock().unwrap() = Some(island);
        unsafe {
            guest::exec::trampoline::rewrite_module(
                "main",
                mem_space.base_ptr as usize,
                mem_space.text_size,
                mem_space.base_ptr as usize + mem_space.ro_off + mem_space.rodata_size,
            )
        }
        .map_err(|e| format!("x18: {e}"))?;
        if let Some(sdk_mod) = sdk.as_ref() {
            // The SDK's text is already read+execute (sdk_loader): writable while it is rewritten, then registered again.
            let pages = (sdk_mod.text_size + 0x3fff) & !0x3fff;
            let _ = unsafe { platform::os::protect(sdk_mod.text_start, pages, platform::os::Prot::ReadWrite) };
            unsafe {
                guest::exec::trampoline::rewrite_module("sdk", sdk_mod.text_start, sdk_mod.text_size, sdk_mod.base + sdk_mod.image_size)
            }
            .map_err(|e| format!("x18: {e}"))?;
            unsafe { guest::exec::aot::make_exec("sdk.text", sdk_mod.text_start, pages) };
        }
    } else {
        println!("[+] x18: preserved by the kernel for this process; guest x18 uses run unchanged");
    }

    // 4a. SDK interposition: calls inside the sdk module to its own functions bypass every GOT, so its definitions of
    //     the functions horizon::sdk binds are patched to jump to the engine's (through trampolines, which restore the
    //     guest's x18 / tpidr_el0 and switch stacks). Otherwise sdk code would open services over IPC, or run cache
    //     instructions Darwin traps (FlushDataCache).
    if let Some(sdk_mod) = sdk.as_ref() {
        let default_stub = mem_space.default_stub_ptr;
        #[cfg(all(nx_runtime, windows))]
        guest::exec::live_patch::set_sdk(
            sdk_mod.base + sdk_mod.ro_off,
            sdk_mod.base + sdk_mod.image_size,
            sdk_mod.text_start,
            sdk_mod.text_start + sdk_mod.text_size,
        );
        // --log-imports: main's function imports with their GOT slots (offsets in main and as lifted addresses, main at
        // 0x7000100000): the calls a lifted function makes through a PLT stub load one of these slots.
        if crate::settings::get().log.log_imports {
            for (off, name) in mem_space.imports() {
                println!("[import] got +{off:#x} (0x{:x}) {name}", 0x70_0010_0000usize + off);
            }
        }
        // --list-hle-imports: report every game import not bound to the SDK's own definition.
        if crate::settings::get().log.list_hle_imports {
            for (off, name) in mem_space.imports() {
                let target = unsafe { *(mem_space.base_ptr.add(off) as *const usize) };
                if !sdk_mod.contains(target) {
                    let how = if target == 0 {
                        "null"
                    } else if target == default_stub {
                        "default stub"
                    } else {
                        "HLE"
                    };
                    println!("[import] {} {}", how, name);
                }
            }
        }
        let mut names: Vec<&String> = sdk_mod.symbols.keys().collect();
        names.sort();
        let mut interposed = 0usize;
        for name in names {
            if let Some(horizon::sdk::Target::Func(f, id)) = horizon::sdk::lookup(name) {
                let tramp = mem_space.shared_hle_trampoline(f as *const (), id) as usize;
                if sdk_mod.interpose(name, tramp) {
                    interposed += 1;
                }
            }
        }
        println!("[+] SDK interposition: {} SDK functions now route to the engine's", interposed);
        // C++ replaceable operators: when main defines the global operator new/delete (e.g. an IL2CPP pool
        // allocator), they interpose the SDK's own definitions, as ELF main-wins global interposition does on
        // hardware. Without this a std::string buffer allocated by main's operator new is freed by the SDK's
        // basic_string through the SDK's (nlib) operator delete, and nlib rejects the foreign pointer.
        let mut op_interposed = 0usize;
        for name in ["_Znwm", "_ZdlPv", "_Znam", "_ZdaPv", "_ZdlPvm", "_ZdaPvm"] {
            if let Some(addr) = mem_space.export(name) {
                if sdk_mod.interpose(name, addr) {
                    op_interposed += 1;
                }
            }
        }
        if op_interposed > 0 {
            println!(
                "[+] SDK interposition: {} operator new/delete now route to main's definitions",
                op_interposed
            );
        }
        // The audio renderer service object's vtable is called by native SDK code; route it through
        // trampolines too (the pool is sealed before the game opens the renderer).
        horizon::audio::renderer::set_trampolines(
            mem_space.make_hle_trampoline(horizon::audio::renderer::request_update_fn()) as usize,
            mem_space.make_hle_trampoline(horizon::audio::renderer::unexpected_call_fn()) as usize,
            mem_space.make_hle_trampoline(horizon::audio::renderer::stored_parameter_fn()) as usize,
        );
        horizon::movie::set_trampolines(&mut |f| mem_space.make_hle_trampoline(f) as usize);
        let images = [
            (mem_space.base_ptr as usize, mem_space.bss_off),
            (sdk_mod.base, sdk_mod.data_off),
        ];
        match profile::active_version().and_then(|v| v.nvn_coverage).and_then(|f| f()) {
            Some((sites, starts, port_applied)) => {
                nvn::coverage::enable(sites, starts, port_applied);
                nvn::api::set_guest_entries(&images, &mut |f| mem_space.make_hle_trampoline_lr(f) as usize);
            }
            None => nvn::api::set_guest_entries(&images, &mut |f| mem_space.make_hle_trampoline(f) as usize),
        }
    }

    // 4a''. Mod modules (exefs/subsdk0..9 of the enabled mods, e.g. exlaunch plugins like UltraCam). Their imports
    //       resolve to whatever the game's own imports resolved to (so they reach the same HLE), then SDK exports and
    //       what horizon::sdk binds. QueryMemory (horizon::svc) presents the guest
    //       modules in rtld/main/mods/sdk order, as exlaunch expects when it locates the game's code.
    let mut mod_inits: Vec<(String, usize)> = Vec::new();
    let mut mod_modules: Vec<(String, usize, usize, std::ops::Range<usize>)> = Vec::new();
    if crate::horizon::fs::mods()
            .iter()
            .any(|(_, d)| crate::horizon::fs::mod_has_plugin(d))
    {
        use horizon::svc::{
            add_region, Region, MEM_CODE_MUTABLE, MEM_CODE_STATIC, PERM_R, PERM_RW, PERM_RX,
        };
        let main_base = mem_space.base_ptr as usize;
        unsafe {
            // A placeholder rtld module below main (exlaunch counts modules from rtld = 0, main = 1).
            // Its slot was reserved directly below main in GuestMemorySpace::allocate.
            let p = guest::loader::rtld_slot();
            if p != 0 && crate::platform::os::commit(p, 0x4000, crate::platform::os::Prot::ReadWrite).is_ok() {
                *(p as *mut u32) = 0xD65F03C0; // ret
                guest::exec::aot::make_exec("rtld.placeholder", p, 0x4000);
                // text, rodata and data like a real module (exlaunch reads the two regions after each text).
                add_region(Region {
                    start: p,
                    size: 0x1000,
                    mem_type: MEM_CODE_STATIC,
                    perm: PERM_RX,
                });
                add_region(Region {
                    start: p + 0x1000,
                    size: 0x1000,
                    mem_type: MEM_CODE_STATIC,
                    perm: PERM_R,
                });
                add_region(Region {
                    start: p + 0x2000,
                    size: 0x2000,
                    mem_type: MEM_CODE_MUTABLE,
                    perm: PERM_RW,
                });
            } else {
                println!("[!] Mods: no room for the rtld placeholder below main; exlaunch may misidentify modules");
            }
        }
        add_module_regions(&mem_space, sdk.as_ref());
        let (pool, pool_len) = mem_space.trampoline_range();
        horizon::svc::add_hookable(pool, pool_len);
        let mut syms = module_symbols(&mut mem_space, sdk.as_ref(), main_base);
        let svc_entry =
            mem_space.make_hle_trampoline(crate::hle!(horizon::svc::svc_dispatch(_, _))) as usize;
        let unresolved = mem_space
            .make_hle_trampoline(crate::hle!(guest::module_loader::unresolved_import()))
            as usize;
        guest::module_loader::set_placeholders(
            (0..16)
                .map(|_| {
                    mem_space
                        .make_hle_trampoline(crate::hle!(guest::module_loader::unresolved_import()))
                        as usize
                })
                .collect(),
        );
        // The reserved gap after main and its island slot (guest/loader.rs): modules are mapped there with MAP_FIXED.
        let mut hint = guest::loader::mod_gap().0;
        // The game's own subsdk modules (TotK: subsdk0 = the movie library) come before the mods' in rtld's order,
        // and mods address modules by index. Load them into the map (relocated, runnable), but leave the game's imports
        // and initialisers as they were: the engine does not run these libraries.
        for i in 0..10 {
            let path = game::exefs_file(&format!("subsdk{}", i));
            if !path.is_file() {
                continue;
            }
            if horizon::fs::game_module_removed(&format!("subsdk{}", i)) {
                println!("[+] Mods: the game's subsdk{i} is removed");
                continue;
            }
            let label = format!("game/subsdk{}", i);
            match unsafe {
                guest::module_loader::load(
                    &path,
                    &label,
                    hint,
                    &|n| syms.get(n).copied(),
                    svc_entry,
                    unresolved,
                )
            } {
                Ok(m) => {
                    hint = (m.base + m.image_size + 0x20_0000) & !0x3fff;
                    if let Some(sdk_mod) = sdk.as_ref() {
                        if m.base > sdk_mod.base {
                            println!("[!] {} landed above the SDK; mods that address modules by index may misbehave", label);
                        }
                    }
                    for (k, v) in m.exports.iter() {
                        syms.entry(k.clone()).or_insert(*v);
                    }
                }
                Err(e) => println!("[!] {} not loaded: {}", label, e),
            }
        }
        for (mod_name, dir) in crate::horizon::fs::mods() {
            for i in 0..10 {
                let Some(path) = crate::horizon::fs::mod_exefs_file(dir, &format!("subsdk{}", i)) else {
                    continue;
                };
                let label = format!("{}/subsdk{}", mod_name, i);
                if crate::settings::get().files.no_plugin_mods {
                    println!("[!] Mods: {label} left out: plugin mods are not supported on this platform");
                    continue;
                }
                // Imports that land in raw SDK code (not an HLE the game's imports use) may reach kernel services the
                // engine does not emulate: list them.
                let sdk_range = sdk
                    .as_ref()
                    .map(|m| (m.base, m.base + m.total_size))
                    .unwrap_or((0, 0));
                let resolve = |n: &str| {
                    let a = syms.get(n).copied();
                    if let Some(a) = a {
                        if a >= sdk_range.0 && a < sdk_range.1 {
                            println!(
                                "[!] Mods: {} imports {} from the SDK itself (not HLE'd)",
                                label, n
                            );
                        }
                    }
                    a
                };
                match unsafe {
                    guest::module_loader::load(&path, &label, hint, &resolve, svc_entry, unresolved)
                } {
                    Ok(m) => {
                        hint = (m.base + m.image_size + 0x20_0000) & !0x3fff;
                        mod_modules.push((label.clone(), m.base, m.image_size, m.text.clone()));
                        if let Some(init) = m.init {
                            mod_inits.push((label, init));
                        }
                    }
                    Err(e) => println!("[!] Mods: {} not loaded: {}", label, e),
                }
            }
        }
        guest::module_loader::set_ro_loader(guest::module_loader::RoLoader { svc_entry, unresolved }, hint);
        guest::module_loader::set_symbols(syms);
    } else if mem_space.imports().iter().any(|(_, n)| n.starts_with("_ZN2nn2ro10LoadModule")) {
        // A game that loads its own modules (NROs) at run time: nn::ro::LoadModule maps and links them.
        let main_base = mem_space.base_ptr as usize;
        add_module_regions(&mem_space, sdk.as_ref());
        let syms = module_symbols(&mut mem_space, sdk.as_ref(), main_base);
        let svc_entry = mem_space.make_hle_trampoline(crate::hle!(horizon::svc::svc_dispatch(_, _))) as usize;
        let unresolved =
            mem_space.make_hle_trampoline(crate::hle!(guest::module_loader::unresolved_import())) as usize;
        let first = guest::loader::mod_gap().0;
        guest::module_loader::set_ro_loader(guest::module_loader::RoLoader { svc_entry, unresolved }, first);
        guest::module_loader::set_symbols(syms);
        // Lifted code: every NRO of the RomFS has its own slot, where the builder lifted it (guest_modules).
        #[cfg(not(nx_native))]
        {
            guest::module_loader::set_ro_slots(&guest::module_loader::romfs_nros(game::romfs()), first)?;
        }
    }

    // Crash reports name SDK frames after its own symbols, also in games without mods or extra modules (where the
    // table above is not built).
    if let Some(sdk_mod) = sdk.as_ref() {
        guest::module_loader::set_crash_symbols(sdk_mod);
    }

    // 4a'. Guest reads of tpidr_el0 get XNU's per-CPU value after a reschedule; point them at the stable
    //      copy of the guest TLS pointer (guest/exec/tpidr_rewrite.rs). Main text is still writable here; the SDK's is R-X.
    #[cfg(any(nx_native, windows))]
    if guest::exec::aot::native_rewrites() {
        let mut ranges = vec![(mem_space.base_ptr as usize, mem_space.text_size, false)];
        if let Some(sdk_mod) = sdk.as_ref() {
            ranges.push((sdk_mod.text_start, sdk_mod.text_size, true));
        }
        match unsafe {
            guest::exec::tpidr_rewrite::rewrite(
                &ranges,
                (mem_space.island_slot, guest::loader::ISLAND_SLOT_SIZE),
            )
        } {
            Ok(n) => println!("[+] tpidr_el0 rewrite: {} sites", n),
            // Without it guest TLS reads return XNU's CPU number after any reschedule: the game crashes sooner or
            // later. Fail now.
            Err(e) => return Err(format!("tpidr_el0 rewrite failed: {e}").into()),
        }
    }

    // Plain load-exclusives become acquire loads (guest/exec/exclusive_rewrite.rs).
    #[cfg(any(nx_native, windows))]
    if guest::exec::aot::native_rewrites() {
        let mut ranges = vec![(mem_space.base_ptr as usize, mem_space.text_size, false)];
        if let Some(sdk_mod) = sdk.as_ref() {
            ranges.push((sdk_mod.text_start, sdk_mod.text_size, true));
        }
        let n = unsafe { guest::exec::exclusive_rewrite::rewrite(&ranges) };
        println!("[+] load-exclusive rewrite: {n} sites now acquire");
    }

    // The modules the SDK's unwinder can find (nn::ro::detail::GetExceptionInfo).
    guest::module_loader::add_module_range(mem_space.base_ptr as usize, mem_space.total_size);
    if let Some(m) = sdk.as_ref() {
        guest::module_loader::add_module_range(m.text_start, m.image_size - (m.text_start - m.base));
    }

    // 4b. Install inline HLE trampolines & version hooks via profile.
    if let Some(version) = profile::active_version() {
        if let Some(installer) = version.install_hooks {
            println!(
                "[+] Installing hooks for {} v{}",
                profile::active().name,
                version.version_string
            );
            unsafe {
                installer(mem_space.base_ptr as usize, &mut mem_space);
            }
        }
    }
    // A Unity game's internal-call lookup, found in main's code now rather than on a frame (profile/engines/unity.rs).
    let _ = profile::engines::unity::detected();

    #[cfg(nx_native)]
    // Debug tracer: --trace=0x2b2120,0xcb228c logs registers each time those guest instructions execute (see
    // guest::exec::crash_handler::install_trace_point; settings::TracePoint for dumping memory at a register).
    {
        for tp in &crate::settings::get().trace.trace {
            let (rel, dump_reg, off_part) = (tp.rel, tp.reg.map(usize::from), tp.deref);
            let pc = mem_space.base_ptr as usize + rel;
            // --trace-from-frame=N: arm when frame N is presented (tracing is slow; skips startup).
            if crate::settings::get().trace.trace_from_frame.is_some() {
                guest::exec::crash_handler::defer_trace_point(pc, dump_reg, off_part);
                continue;
            }
            if unsafe { guest::exec::crash_handler::install_trace_point(pc, dump_reg, off_part) } {
                println!("[+] TRACE point installed at guest+{:#x}", rel);
            }
        }
    }

    // 4c. Finalize trampolines (W^X + icache flush) before marking .text exec.
    mem_space.finalize_trampoline_pool();
    #[cfg(any(nx_native, windows))]
    if let Some(island) = guest::exec::trampoline::ISLAND.lock().unwrap().as_ref() {
        island.finalize().map_err(|e| format!("x18 island: {e}"))?;
    }

    // 5. Mark .text executable (W^X)
    mem_space.protect_text_executable()?;
    Ok(Loaded {
        mem_space,
        sdk,
        mod_inits,
        mod_modules,
    })
}

/// The names a module loaded next to the game resolves its imports against: the game's own definitions and import
/// targets in guest code or the trampoline pool, the SDK's exports, everything horizon::sdk binds (as the game's
/// imports get it), and a few data objects the engine provides.
pub(super) fn module_symbols(
    mem_space: &mut GuestMemorySpace,
    sdk: Option<&guest::sdk_loader::SdkModule>,
    main_base: usize,
) -> std::collections::HashMap<String, usize> {
    let (pool, pool_len) = mem_space.trampoline_range();
    let mut syms = mem_space.symbol_targets();
    // Only targets mods may patch: guest code and the HLE trampoline pool. Some game imports are bound straight to
    // engine (Rust) functions; those names fall through to the SDK's own export below.
    {
        let sdk_range = sdk
            .as_ref()
            .map(|m| (m.base, m.base + m.total_size))
            .unwrap_or((0, 0));
        let ok = |a: usize| {
            (a >= main_base && a < main_base + mem_space.total_size)
                || (a >= sdk_range.0 && a < sdk_range.1)
                || (a >= pool && a < pool + pool_len)
        };
        syms.retain(|_, a| ok(*a));
    }
    if let Some(sdk_mod) = sdk.as_ref() {
        for (k, v) in &sdk_mod.symbols {
            syms.entry(k.clone()).or_insert(*v);
        }
    }
    // Everything horizon::sdk binds, as the game's imports get it.
    for name in horizon::sdk::names() {
        match horizon::sdk::lookup(name) {
            Some(horizon::sdk::Target::Func(f, id)) => {
                syms.insert(name.to_string(), mem_space.shared_hle_trampoline(f as *const (), id) as usize);
            }
            Some(horizon::sdk::Target::Data(a)) => {
                syms.insert(name.to_string(), a);
            }
            None => {}
        }
    }
    for (name, a) in profile::libs::sead::math::data_symbols() {
        syms.entry(name.to_string()).or_insert(a);
    }
    syms
}

/// Registers main's and the SDK's segments for svcQueryMemory (text, rodata, data + bss as the NSOs lay them out), as
/// the kernel reports them: exlaunch counts modules that way, and the SDK's unwinder finds a module's unwind table from
/// the code region holding a PC (nn::ro::detail::GetExceptionInfo).
pub(super) fn add_module_regions(mem_space: &GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) {
    use horizon::svc::{add_region, Region, MEM_CODE_MUTABLE, MEM_CODE_STATIC, PERM_R, PERM_RW, PERM_RX};
    let main_base = mem_space.base_ptr as usize;
    let (ro, data, end) = (mem_space.ro_off, mem_space.data_off, mem_space.total_size);
    add_region(Region {
        start: main_base,
        size: ro,
        mem_type: MEM_CODE_STATIC,
        perm: PERM_RX,
    });
    add_region(Region {
        start: main_base + ro,
        size: data - ro,
        mem_type: MEM_CODE_STATIC,
        perm: PERM_R,
    });
    add_region(Region {
        start: main_base + data,
        size: end - data,
        mem_type: MEM_CODE_MUTABLE,
        perm: PERM_RW,
    });
    if let Some(m) = sdk.as_ref() {
        // text, rodata, data+bss exactly as the NSO lays them out (exlaunch counts a module only with all three).
        add_region(Region {
            start: m.text_start,
            size: m.ro_off - (m.text_start - m.base),
            mem_type: MEM_CODE_STATIC,
            perm: PERM_RX,
        });
        add_region(Region {
            start: m.base + m.ro_off,
            size: m.data_off - m.ro_off,
            mem_type: MEM_CODE_STATIC,
            perm: PERM_R,
        });
        add_region(Region {
            start: m.base + m.data_off,
            size: ((m.image_size + 0xfff) & !0xfff) - m.data_off,
            mem_type: MEM_CODE_MUTABLE,
            perm: PERM_RW,
        });
    }
}
