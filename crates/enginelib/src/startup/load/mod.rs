// The game loaded into guest memory and patched for this host.

use super::*;

mod interpose;
mod modules;
#[cfg(any(nx_native, windows))]
mod rewrites;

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

    // Allocate & populate guest memory space
    let mut mem_space = GuestMemorySpace::allocate()?;

    // Install native Darwin crash & trap handler
    #[cfg(nx_native)]
    unsafe { guest::exec::crash_handler::install_signal_handlers() };

    mem_space.load_sections()?;
    guest::loader::set_main_size(mem_space.bss_off + mem_space.bss_size);

    // Guest x18 starts at 0: guest code uses it as an ordinary register (guest::exec::trampoline), macOS preserves
    // it, and the HLE trampolines reload this value after each call.
    let x18_ctx_ptr: usize = 0;

    // The trampoline pool for all HLE calls (make_hle_trampoline): restores the guest's TLS register and x18 on return.
    mem_space
        .init_trampoline_pool(x18_ctx_ptr)
        .map_err(|e| format!("trampoline pool: {e}"))?;

    // Initialize Global Offset Table (GOT) PLT entries with x9-restoring default HLE stub before relocations
    println!("[+] Initializing Global Offset Table (GOT) shims...");
    let default_stub = mem_space.make_hle_trampoline(crate::hle!(horizon::hle::hle_default_stub()));
    mem_space.init_plt_got(default_stub);

    // Load SDK — must happen before apply_relocations so that undefined
    // symbols in the main binary that are defined in the SDK (sead, nn::gfx,
    // libc++ internals, etc.) resolve to live SDK addresses rather than 0.
    // Also binds SDK's external relocations (malloc, free, etc.) via mem_space trampolines.
    let sdk = load_sdk(&mut mem_space);

    // Apply dynamic relocations (now with SDK symbols available and .rela.plt included)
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

    apply_code_mods(&mem_space, sdk.as_ref());

    // Imports the engine replaces are bound by name through horizon::sdk (guest/loader.rs); the rest resolve to the
    // SDK's own definitions.
    println!(
        "[+] Successfully bound core libc, nn::os, math constants, and NVN entrypoints into GOT."
    );

    #[cfg(any(nx_native, windows))]
    rewrites::x18(&mem_space, sdk.as_ref(), x18_ctx_ptr)?;

    if let Some(sdk_mod) = sdk.as_ref() {
        interpose::sdk(&mut mem_space, sdk_mod);
    }

    let modules::Mods { inits: mod_inits, modules: mod_modules } = modules::load(&mut mem_space, sdk.as_ref())?;

    // Crash reports name SDK frames after its own symbols, also in games without mods or extra modules (where the
    // table above is not built).
    if let Some(sdk_mod) = sdk.as_ref() {
        guest::module_loader::set_crash_symbols(sdk_mod);
    }

    #[cfg(any(nx_native, windows))]
    if guest::exec::aot::native_rewrites() {
        rewrites::thread_pointer_and_exclusives(&mem_space, sdk.as_ref())?;
    }

    // The modules the SDK's unwinder can find (nn::ro::detail::GetExceptionInfo).
    guest::module_loader::add_module_range(mem_space.base_ptr as usize, mem_space.total_size);
    if let Some(m) = sdk.as_ref() {
        guest::module_loader::add_module_range(m.text_start, m.image_size - (m.text_start - m.base));
    }

    install_version_hooks(&mut mem_space);
    // A Unity game's internal-call lookup, found in main's code now rather than on a frame (profile/engines/unity/).
    let _ = profile::engines::unity::detected();

    #[cfg(nx_native)]
    install_trace_points(&mem_space);

    // Finalize trampolines (W^X + icache flush) before marking .text exec.
    mem_space.finalize_trampoline_pool();
    #[cfg(any(nx_native, windows))]
    if let Some(island) = guest::exec::trampoline::ISLAND.lock().unwrap().as_ref() {
        island.finalize().map_err(|e| format!("x18 island: {e}"))?;
    }

    // Mark .text executable (W^X)
    mem_space.protect_text_executable()?;
    Ok(Loaded {
        mem_space,
        sdk,
        mod_inits,
        mod_modules,
    })
}

/// The sdk module, loaded and bound; None where it can't be.
fn load_sdk(mem_space: &mut GuestMemorySpace) -> Option<guest::sdk_loader::SdkModule> {
    let sdk_path_buf = horizon::fs::exefs_code_file("sdk").unwrap_or_default();
    let sdk_path = sdk_path_buf.to_str().unwrap();
    let loaded = if sdk_path.is_empty() {
        Err("a mod removes it".into())
    } else {
        guest::sdk_loader::load_sdk(sdk_path, mem_space)
    };
    match loaded {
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
    }
}

/// ExeFS code mods (IPS / IPS32 / pchtxt) for main and the SDK, before the engine's own code rewriting.
fn apply_code_mods(mem_space: &GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) {
    let sdk_path = horizon::fs::exefs_code_file("sdk").unwrap_or_default().display().to_string();
    unsafe {
        let exefs_buf = game::exefs();
        let exefs = exefs_buf.to_str().unwrap();
        let main_id = guest::mod_patches::nso_build_id(&format!("{}/main", exefs));
        let sdk_id = guest::mod_patches::nso_build_id(&sdk_path);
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
            (guest::mod_patches::nso_build_id(&sdk_path), sdk)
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
}

/// The game version's own code hooks.
fn install_version_hooks(mem_space: &mut GuestMemorySpace) {
    if let Some(version) = profile::active_version() {
        if let Some(installer) = version.install_hooks {
            println!(
                "[+] Installing hooks for {} v{}",
                profile::active().name,
                version.version_string
            );
            unsafe {
                installer(mem_space.base_ptr as usize, mem_space);
            }
        }
    }
}

/// --trace=0x2b2120,0xcb228c logs registers each time those guest instructions execute (see
/// guest::exec::crash_handler::install_trace_point; settings::TracePoint for dumping memory at a register).
#[cfg(nx_native)]
fn install_trace_points(mem_space: &GuestMemorySpace) {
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
