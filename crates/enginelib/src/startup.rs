// Startup: settings resolution, loading a game (modules, patches, mods, the SDK registry, the executor), the run loop of
// each host kind, the guest code image for AOT and lifted builds, and capture replays.

use super::*;

#[cfg(nx_native)]
use std::thread;

#[cfg(nx_runtime)]
use guest::loader::GuestMemorySpace;

#[cfg(nx_runtime)]
/// Builds the guest code image (guest/exec/aot.rs): the game's code loaded and patched with `settings`, as the app will patch
/// it at startup, without running any of it. iOS apps get it signed; where guest code is lifted it is what the lifter
/// lifts. Plugin mods (exefs/subsdkN modules) patch code from their initialisers, so an image with them needs those to
/// run: not done here. Once per process.
pub fn guest_image(s: settings::Settings) -> Result<Vec<u8>, String> {
    guest::exec::aot::capture_image()?;
    settings::try_install(s)?;
    let l = load().map_err(|e| e.to_string())?;
    if let Some((label, _)) = l.mod_inits.first() {
        return Err(format!("{label} is a plugin mod: its initialiser patches the game's code, so the image needs it run"));
    }
    unsafe { guest::exec::aot::finalize() }?;
    guest::exec::aot::take_image().ok_or_else(|| "no image was built".to_string())
}

/// guest_image for a host that runs guest code natively (iOS), made on one that does not.
#[cfg(all(nx_runtime, windows))]
pub fn guest_image_for_native(s: settings::Settings) -> Result<Vec<u8>, String> {
    guest::exec::aot::patch_for_native();
    guest_image(s)
}

/// Guest code as the lifter takes it (nxport-builderlib's lift): a module's memory from `base`, with its executable range.
#[cfg(nx_runtime)]
pub struct GuestModule {
    /// A C identifier: the lifter prefixes the module's tables with it.
    pub name: String,
    pub base: u64,
    /// The whole image for main and the sdk module (their rodata holds jump tables), the code alone for other regions.
    pub image: Vec<u8>,
    pub text: std::ops::Range<u64>,
    /// Whether `image` holds a module's dynamic tables (symbols, relocations, .eh_frame_hdr), which name functions.
    pub dynamic: bool,
    /// The runs of bytes the plugin mods' patches changed (a lift with their image; nxport::guest_modules).
    pub patched: Vec<std::ops::Range<u64>>,
}

/// `s` as a C identifier (lifted modules' tables are named after them).
#[cfg(nx_runtime)]
fn c_ident(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// The lifted module name of a mod's module (its label: "mod folder/subsdkN").
#[cfg(nx_runtime)]
fn mod_module_name(label: &str) -> String {
    format!("mod_{}", c_ident(label))
}

/// The game's code loaded and patched with `settings` (as guest_image), as modules to lift: main, the sdk module, the
/// plugin mods' modules, then every other code region the load made (islands, stubs), except the HLE trampolines,
/// which lifted code reaches through the host (guest::exec::lifted::host_call). The guest sits at its fixed base, so the addresses
/// hold in the run that uses the lifted code. Once per process.
///
/// Plugin mods patch the game's code from their initialisers and early hooks, so a load does not hold their patches: a
/// first lift without them runs the game to an image (`--aot-dump` on a lifted run), and `patched` (that image) then
/// replaces the code of every region it holds.
#[cfg(nx_runtime)]
pub fn guest_modules(s: settings::Settings, patched: Option<&[u8]>) -> Result<Vec<GuestModule>, String> {
    // The C a lift makes must not depend on the host: patched as a lifted runtime patches, on a Mac too.
    guest::exec::aot::patch_for_lifted();
    settings::try_install(s)?;
    let l = load().map_err(|e| e.to_string())?;
    if let (Some((label, _)), None) = (l.mod_inits.first(), patched) {
        println!("[+] {label} is a plugin mod: its code is lifted, and what it patches is handled when it runs");
    }
    let copy = |start: usize, len: usize| unsafe { std::slice::from_raw_parts(start as *const u8, len) }.to_vec();
    let main = l.mem_space.base_ptr as usize;
    let mut modules = vec![GuestModule {
        name: "main".into(),
        base: main as u64,
        image: copy(main, l.mem_space.total_size),
        text: main as u64..(main + l.mem_space.text_size) as u64,
        dynamic: true,
        patched: Vec::new(),
    }];
    if let Some(sdk) = &l.sdk {
        modules.push(GuestModule {
            name: "sdk".into(),
            base: sdk.base as u64,
            image: copy(sdk.base, sdk.total_size),
            text: sdk.text_start as u64..(sdk.text_start + sdk.text_size) as u64,
            dynamic: true,
            patched: Vec::new(),
        });
    }
    for (label, base, size, text) in &l.mod_modules {
        modules.push(GuestModule {
            name: mod_module_name(label),
            base: *base as u64,
            image: copy(*base, *size),
            text: text.start as u64..text.end as u64,
            dynamic: true,
            patched: Vec::new(),
        });
    }
    // NROs the game loads at run time: each of the RomFS's at its slot (as the lifted runtime maps them), lifted with the
    // rest. On a lifted host load() set the slots already; a Mac making the Windows app sets them here.
    if let Some((next, has_slots)) = guest::module_loader::ro_loader() {
        let nros = guest::module_loader::romfs_nros(game::romfs());
        if !has_slots {
            guest::module_loader::set_ro_slots(&nros, next)?;
        }
        for (path, image) in nros {
            // ro_map keeps the image's address (as the game's buffer would be): it stays for the process.
            let image: &'static [u8] = Box::leak(image.into_boxed_slice());
            let (name, m) = unsafe { guest::module_loader::ro_map(image.as_ptr()) }.map_err(|e| format!("{path}: {e}"))?;
            modules.push(GuestModule {
                name,
                base: m.base as u64,
                image: copy(m.base, m.image_size),
                text: m.text.start as u64..m.text.end as u64,
                dynamic: true,
                patched: Vec::new(),
            });
        }
    }
    let covered = |a: usize| modules.iter().any(|m| m.text.contains(&(a as u64)));
    let regions = guest::exec::aot::regions();
    let extra: Vec<GuestModule> = regions
        .iter()
        .filter(|(name, start, _)| name != "hle.trampolines" && !covered(*start))
        .map(|(name, start, len)| GuestModule {
            name: c_ident(name),
            base: *start as u64,
            image: copy(*start, *len),
            text: *start as u64..(*start + *len) as u64,
            dynamic: false,
            patched: Vec::new(),
        })
        .collect();
    modules.extend(extra);
    if let Some(img) = patched {
        // The image's regions carry the names this load registered (the same modules at the same fixed addresses).
        let mut changed = 0;
        for (name, bytes) in guest::exec::aot::image_regions(img)? {
            let Some(&(_, start, len)) = regions.iter().find(|(n, ..)| *n == name) else {
                println!("[!] patched image: region {name} is not in this load; skipped");
                continue;
            };
            if bytes.len() != len {
                return Err(format!("patched image: region {name} is {:#x} bytes, this load's {len:#x}", bytes.len()));
            }
            for m in &mut modules {
                let (b, e) = (m.base as usize, m.base as usize + m.image.len());
                let (lo, hi) = (start.max(b), (start + len).min(e));
                if lo < hi {
                    let (src, dst) = (&bytes[lo - start..hi - start], &mut m.image[lo - b..hi - b]);
                    let differ: Vec<usize> = (0..src.len()).filter(|&i| src[i] != dst[i]).collect();
                    if let (Some(&f), Some(&l)) = (differ.first(), differ.last()) {
                        println!("[+] patched image: {name}: {} bytes differ in {}, {:#x}..{:#x}", differ.len(), m.name, lo + f, lo + l + 1);
                    }
                    // Runs of changed bytes: hooks, and in a mod's code the trampolines it wrote (their addresses sit in its
                    // .bss, which the image does not hold).
                    for &i in &differ {
                        let a = (lo + i) as u64;
                        match m.patched.last_mut() {
                            Some(r) if r.end == a => r.end = a + 1,
                            _ => m.patched.push(a..a + 1),
                        }
                    }
                    changed += differ.len();
                    dst.copy_from_slice(src);
                }
            }
        }
        println!("[+] patched image: {changed} bytes of code differ from the load (the mods' patches)");
    }
    Ok(modules)
}

#[cfg(nx_native)]
/// Runs a game: resolves the settings from `layers` (above the platform's, the installation's and the game's profiles),
/// loads and patches its code, then runs it. Must be called on the main thread; returns only on failure.
pub fn run(layers: Vec<settings::SettingsPatch>) -> Result<(), Box<dyn std::error::Error>> {
    let s = with_game_files(layers)?;
    if s.graphics.gpu == settings::GpuBackend::Null {
        return Err("--gpu=null: only where guest code is lifted".into());
    }
    let vulkan = s.graphics.gpu == settings::GpuBackend::Vulkan;
    if vulkan {
        gpu::install(&vulkan::VULKAN);
    } else {
        gpu::install(&metal::backend::METAL);
    }
    let s = settings::install(s);
    // Write-tracked pages fault on writes (guest/dirty_track.rs), ours included.
    unsafe { guest::exec::crash_handler::install_signal_handlers() };
    if vulkan {
        vulkan::init(s.debug.validate)?;
    }
    #[cfg(target_os = "macos")]
    config::app_log();
    if s.debug.validate {
        // Metal's own switches, read when the device is created.
        std::env::set_var("MTL_SHADER_VALIDATION", "1");
        std::env::set_var("MTL_SHADER_VALIDATION_REPORT_TO_STDERR", "1");
    }
    // Open-file limit up to the hard limit: every loaded shader library keeps its file open, and the soft limit is 256
    // on iOS.
    unsafe {
        let mut r = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) == 0 {
            r.rlim_cur = r.rlim_max.min(10240);
            libc::setrlimit(libc::RLIMIT_NOFILE, &r);
        }
    }
    if let Some(out) = &s.graphics.build_pipeline_archive {
        return metal::pipeline_archive::build(out, s.graphics.pipeline_archive_script).map_err(Into::into);
    }
    host::audio::init();
    let Loaded {
        mem_space,
        sdk: _sdk,
        mod_inits,
        ..
    } = load()?;

    // 5'. AOT images (guest/exec/aot.rs): write the patched code out (--aot-dump), or swap in a signed copy (--aot-image).
    //     With mods a dump run writes the image after their initialisers patched the code (step 7b).
    let dump_after_mods =
        matches!(guest::exec::aot::mode(), guest::exec::aot::Mode::Dump(_)) && !mod_inits.is_empty();
    if dump_after_mods {
        guest::exec::aot::defer_dump();
    }
    if let Err(e) = unsafe { guest::exec::aot::finalize() } {
        eprintln!("[!!] AOT: {}", e);
        std::process::exit(1);
    }
    if let guest::exec::aot::Mode::Dump(_) = guest::exec::aot::mode() {
        if !dump_after_mods {
            println!("[+] AOT: image written; exiting (--aot-dump)");
            std::process::exit(0);
        }
    }

    // ── Guest entry chain ─────────────────────────────────────────────────────────────────────────
    // TLS install, DT_INIT, static constructors, nninitStartup and nnMain must all run on ONE thread
    // (they share its guest TLS block): a dedicated "guest-main" thread, so the process main thread can own the window
    // and the Cocoa event loop.
    // The engine has no main-thread special cases: stack bounds come from the current pthread,
    // guest TLS is per-thread, and the nn::os thread object is thread-local.
    // iOS: the executor runs from the guest's first submit; the window's layer is attached once UIKit has created it
    // (host/display_ios.rs). macOS creates its window before the guest submits anything.
    #[cfg(target_os = "ios")]
    if !host::display::headless() {
        crate::gpu::metal::init(
            objc2_metal::MTLCreateSystemDefaultDevice().expect("no Metal device"),
            None,
        );
    }
    let guest_chain =
        AssertSend(move || guest_chain(mem_space, mod_inits, dump_after_mods));

    let handle = thread::Builder::new()
        .name("guest-main".into())
        .stack_size(256 * 1024 * 1024)
        .spawn(move || {
            guest::exec::tls::mark_guest_thread();
            crate::gpu::frame_breakdown::mark_main();
            guest_chain.run().map_err(|e| e.to_string())
        })
        .expect("spawn guest-main");

    if host::display::headless() {
        if !vulkan {
            let device = objc2_metal::MTLCreateSystemDefaultDevice().expect("no Metal device");
            crate::gpu::metal::init(device, None);
        }
        return match handle.join() {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err("guest-main thread panicked".into()),
        };
    }
    // When the guest finishes (nnMain returned or errored) take the process down too.
    thread::Builder::new()
        .name("guest-watch".into())
        .spawn(move || {
            let code = match handle.join() {
                Ok(Ok(())) => 0,
                Ok(Err(e)) => {
                    eprintln!("[-] guest exited with error: {e}");
                    1
                }
                Err(_) => {
                    eprintln!("[-] guest-main thread panicked");
                    101
                }
            };
            std::process::exit(code);
        })
        .expect("spawn guest-watch");
    // The main thread owns the window and the Cocoa run loop; never returns.
    host::display::run_main_thread()
}

#[cfg(nx_runtime)]
/// Runs the frame capture in `dir` (capture::replay) on the backend `opts` names (Metal or Vulkan), headless, with the
/// settings from `layers`. Once per process: it maps the capture's memory at its addresses and installs its frontend
/// state.
pub fn replay_capture(
    dir: &std::path::Path,
    opts: &capture::replay::Options,
    layers: Vec<settings::SettingsPatch>,
) -> Result<capture::replay::Report, String> {
    let vulkan = match opts.backend.as_str() {
        #[cfg(nx_native)]
        "" | "metal" => false,
        #[cfg(not(nx_native))]
        "" => true,
        "vulkan" => true,
        b => return Err(format!("no backend {b} here (vulkan{})", if cfg!(nx_native) { ", metal" } else { "" })),
    };
    capture::replay::map_early(dir)?;
    if vulkan {
        gpu::install(&vulkan::VULKAN);
    } else {
        #[cfg(nx_native)]
        gpu::install(&metal::backend::METAL);
    }
    let mut s = resolve_settings(layers);
    s.display.headless = true;
    s.graphics.early_fence = false;
    s.graphics.report_guard = settings::ReportGuard::Off;
    // No game code runs to read GPU output, and nothing would open a held page: the replay's own reads of guest
    // memory fault (SIGBUS in memmove).
    s.graphics.rt_guard = false;
    s.graphics.async_pipelines = false;
    s.graphics.precompile_pipelines = false;
    s.graphics.record_pipelines = false;
    s.files.no_miss_dump = true;
    let s = settings::install(s);
    if vulkan {
        vulkan::init(s.debug.validate)?;
        let r = capture::replay::run(dir, opts);
        let (record, wait, gpu, flushes) = vulkan::timing();
        println!("[gpu-replay] vulkan: recording {record:.1} ms, GPU wait {wait:.1} ms, GPU {gpu:.1} ms (all passes), {flushes} overlap flushes");
        return r;
    }
    #[cfg(nx_native)]
    {
        if s.debug.validate {
            std::env::set_var("MTL_SHADER_VALIDATION", "1");
            std::env::set_var("MTL_SHADER_VALIDATION_REPORT_TO_STDERR", "1");
        }
        let device = objc2_metal::MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        metal::init(device, None);
    }
    capture::replay::run(dir, opts)
}

#[cfg(nx_runtime)]
/// Records synthetic capture scenario `name` (capture::scenarios) and writes it to `dir`. Once per process.
pub fn write_scenario(name: &str, dir: &std::path::Path) -> Result<(), String> {
    gpu::install(&gpu::null::NULL);
    let mut s = settings::Settings::default();
    s.display.headless = true;
    settings::install(s);
    capture::scenarios::write(name, dir)
}

/// Moves the loaded guest (raw pointers into its memory) to the thread that runs it.
#[cfg(nx_runtime)]
struct AssertSend<F>(F);
#[cfg(nx_runtime)]
unsafe impl<F> Send for AssertSend<F> {}
#[cfg(nx_runtime)]
impl<F: FnOnce() -> Result<(), Box<dyn std::error::Error>>> AssertSend<F> {
    fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        (self.0)()
    }
}

/// The guest entry chain on the calling thread (guest-main): its TLS, DT_INIT, the mods' initialisers, nninitStartup,
/// the static constructors, then nnMain on its own stack. Returns when nnMain does.
#[cfg(nx_runtime)]
fn guest_chain(
    mem_space: GuestMemorySpace,
    mod_inits: Vec<(String, usize)>,
    dump_after_mods: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    // 5a. Install TPIDR_EL0 (thread-local storage pointer) for this thread (lifted: its Cpu has it, guest::exec::lifted::thread_cpu).
    #[cfg(nx_native)]
    unsafe {
        guest::exec::tls::install_guest_tls();
        guest::exec::trampoline::init_worker_thread_x18();
        crate::horizon::call_log::register_main_sample_target();
    }
    unsafe { horizon::os::get_current_thread() };

    // Atmosphère cheats run from before the game's first instruction (dmnt attaches as the game starts), once the
    // engine has finished rewriting main's code.
    guest::cheats::start(mem_space.base_ptr as usize, mem_space.bss_off + mem_space.bss_size, mem_space.text_size);

    // 5. Execute DT_INIT (main's first initialization function)
    if mem_space.dynamic.init != 0 {
        println!(
            "[+] Invoking native DT_INIT entrypoint at main+{:#x}...",
            mem_space.dynamic.init
        );
        unsafe { guest::call(mem_space.base_ptr as usize + mem_space.dynamic.init, &[]) };
        println!("[+] SUCCESS: Native DT_INIT executed and returned cleanly!");
    }

    // Block all maskable async signals before entering guest code.
    // macOS zeroes X18 (the platform register) on every signal delivery, which
    // corrupts the guest's use of X18 as a scratch register between adjacent
    // instructions.  The synchronous fault signals (SIGSEGV, SIGBUS, SIGILL,
    // SIGTRAP) cannot be masked, so our crash handler still fires on actual faults.
    #[cfg(nx_native)]
    {
        let mut guest_sigmask: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigfillset(&mut guest_sigmask);
            // Keep synchronous CPU-fault signals unmasked so the crash handler fires.
            libc::sigdelset(&mut guest_sigmask, libc::SIGSEGV);
            libc::sigdelset(&mut guest_sigmask, libc::SIGBUS);
            libc::sigdelset(&mut guest_sigmask, libc::SIGILL);
            libc::sigdelset(&mut guest_sigmask, libc::SIGTRAP);
            // Keep SIGINT/SIGTERM so the user can still kill the process.
            libc::sigdelset(&mut guest_sigmask, libc::SIGINT);
            libc::sigdelset(&mut guest_sigmask, libc::SIGTERM);
            let mut old_mask: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, &guest_sigmask, &mut old_mask);
            println!(
                "[+] Masked async signals before guest entry (protects X18 from macOS zeroing)"
            );
        }
    }

    // Mod modules' initialisers. rtld initialises the modules main depends on before main's own initialisers, and
    // exlaunch installs its hooks here: with an AOT image (guest/exec/aot.rs) the hooks are in the code from the start, so the
    // mods must have set up the state their hooks use before any game code can reach them (main's static
    // constructors reach UltraCam's trampolines). A dump run snapshots the code
    // first and writes the image once they patched it.
    macro_rules! run_mod_inits {
        () => {
    if dump_after_mods {
        guest::exec::aot::snapshot_premod();
    }
    #[cfg(all(nx_runtime, windows))]
    if !mod_inits.is_empty() {
        guest::exec::live_patch::empty_present_layer();
    }
    horizon::fs::seed_sd_card();
    for (label, init) in &mod_inits {
        println!("[+] Mods: running {} init at {:#x}", label, init);
        unsafe { guest::call(*init, &[0, 0]) };
        let pages = unsafe { horizon::svc::flush_code_views() };
        println!("[+] Mods: {} init returned ({} code pages written through its views)", label, pages);
    }
    if dump_after_mods {
        println!("[+] AOT: mods initialised; the image is written at frame {} (gfx present)", guest::exec::aot::deferred_dump_frame().unwrap_or(0));
    }
    if guest::exec::aot::loading() && !mod_inits.is_empty() {
        // Expected: the bytes of patches mods remove again (the dump run's "kept" count).
        let n = horizon::svc::IMAGE_MISMATCH.load(std::sync::atomic::Ordering::Relaxed);
        println!("[+] Mods: initialised; {} bytes of their code writes differ from the AOT image so far (dropped)", n);
    }

        };
    }
    run_mod_inits!();

    // 6. Execute nninitStartup (initializes heap & runtime allocators; exported by main). It runs before the
    // static constructors, which may allocate.
    let init_startup_addr = mem_space
        .export("nninitStartup")
        .expect("main exports no nninitStartup");
    let nn_main_addr = mem_space.export("nnMain").expect("main exports no nnMain");
    println!(
        "[+] Invoking native nninitStartup entrypoint at {:#x}...",
        init_startup_addr
    );
    unsafe { guest::call(init_startup_addr, &[]) };
    println!("[+] SUCCESS: Native nninitStartup executed and returned cleanly!");

    // Diagnostic memory state for known game versions after nninitStartup
    if let Some(v) = profile::active_version() {
        if let (Some(heap_off), Some(pool_off)) =
            (v.heap_instance_offset, v.allocator_pool_offset)
        {
            unsafe {
                let p_heap = *(mem_space.base_ptr.add(heap_off) as *const usize);
                let p_pool = *(mem_space.base_ptr.add(pool_off) as *const usize);
                let p_pool_sz = *(mem_space.base_ptr.add(pool_off + 8) as *const usize);
                println!("[+] Diagnostic memory state after nninitStartup:");
                println!(
                    "    [base + 0x{:08x}] = 0x{:016x} (HeapMgr::sInstance)",
                    heap_off, p_heap
                );
                println!(
                    "    [base + 0x{:08x}] = 0x{:016x} (StandardAllocator pool)",
                    pool_off, p_pool
                );
                println!(
                    "    [base + 0x{:08x}] = 0x{:016x} (StandardAllocator size)",
                    pool_off + 8,
                    p_pool_sz
                );
                if p_heap != 0 {
                    println!("    HeapMgr sInstance @ 0x{:016x} dump (32 words):", p_heap);
                    let mgr = p_heap as *const usize;
                    for i in 0..32 {
                        println!("      +0x{:03x}: 0x{:016x}", i * 8, *mgr.add(i));
                    }
                }
            }
        }
    }

    // 7. Execute DT_INIT_ARRAY (Static C++ Constructors)
    println!("[+] Running static C++ constructors from DT_INIT_ARRAY...");
    let init_array_ptr =
        unsafe { mem_space.base_ptr.add(mem_space.dynamic.init_array) as *const usize };
    let ctor_count = mem_space.dynamic.init_arraysz / 8;
    println!(
        "[+] DT_INIT_ARRAY at main+{:#x}: {} entries",
        mem_space.dynamic.init_array, ctor_count
    );
    let mut executed_ctors = 0;

    for i in 0..ctor_count {
        if i % 500 == 0 {
            println!(
                "  [+] Progress: executed {} / {} constructors...",
                i, ctor_count
            );
        }
        let ctor_addr = unsafe { *init_array_ptr.add(i) };
        if ctor_addr != 0 {
            unsafe { guest::call(ctor_addr, &[]) };
            executed_ctors += 1;
        }
    }
    println!(
        "[+] SUCCESS: Executed {} native static C++ constructors!",
        executed_ctors
    );

    // 8. Execute nnMain (the game's entry point, exported by main)
    println!(
        "[+] Invoking native nnMain entrypoint at {:#x}...",
        nn_main_addr
    );
    // On its own stack, like the game's other threads (horizon/thread_stack.rs).
    let (stack_lo, stack_hi) = horizon::thread_stack::allocate(8 << 20);
    unsafe {
        let t = horizon::os::get_current_thread();
        (*t).stack = stack_lo as *mut ();
        (*t).original_stack = (*t).stack;
        (*t).stack_size = stack_hi - stack_lo;
        horizon::thread_stack::run(stack_lo, stack_hi, nn_main_addr, 0);
    }
    println!("[+] SUCCESS: Native nnMain returned cleanly!");
    // A game that quits at once (Fortnite's nnMain): where the main thread was when its code came back to the host. A
    // real return leaves sp at the stack's top; anything else reached the host's return marker from inside.
    #[cfg(not(nx_native))]
    {
        let (sp, fp, pc) = horizon::thread_stack::LAST_EXIT.with(|e| e.get());
        println!(
            "[+] nnMain left with sp={sp:#x} (stack top {:#x}) x29={fp:#x} pc={pc:#x}; frames: {}",
            stack_hi & !15,
            horizon::call_log::guest_chain(fp as usize)
        );
        if fp >= 0x10000 {
            let rec = fp as *const u64;
            println!("[+] nnMain exit frame record: [x29]={:#x} [x29+8]={:#x}; x30 then: {:#x}", unsafe { *rec }, unsafe { *rec.add(1) }, crate::guest::exec::lifted::LAST_CALL_X30.with(|x| x.get()));
        }
    }

    // nnMain returning means the game exited; the caller shuts the process down.
    Ok(())
}

#[cfg(nx_runtime)]
/// The settings of a run; when they name no folder with the game's files (an app built without them, on another
/// computer, or the folder moved) the player is asked for one (host/game_files.rs), remembered for the game.
fn with_game_files(mut layers: Vec<settings::SettingsPatch>) -> Result<settings::Settings, String> {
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

#[cfg(nx_runtime)]
/// The settings a run with `layers` uses: the platform's profile, where the program is installed, the game's profile
/// (found from the dump the other layers name), then above it the settings the app was built with or the iOS Settings
/// app's choices, then `layers`.
fn resolve_settings(layers: Vec<settings::SettingsPatch>) -> settings::Settings {
    use settings::profiles::{self, PLATFORM};
    #[cfg(target_os = "ios")]
    let (platform_env, user) = {
        let (env, user) = host::ios_env::setup();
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

#[cfg(nx_runtime)]
struct Loaded {
    mem_space: GuestMemorySpace,
    /// The sdk module: it must outlive the guest (dropping it unmaps the module's memory).
    sdk: Option<guest::sdk_loader::SdkModule>,
    /// The mods' module initialisers (label, address), run before main's.
    mod_inits: Vec<(String, usize)>,
    /// The mods' modules (label, base, image size, text), for the lifter.
    mod_modules: Vec<(String, usize, usize, std::ops::Range<usize>)>,
}

#[cfg(nx_runtime)]
/// Loads the game's modules and the mods' into guest memory and patches them for this host: relocations, HLE bindings,
/// SDK interposition, x18 / tpidr rewrites, game hooks, then makes the code executable. Nothing of the guest has run yet.
fn load() -> Result<Loaded, Box<dyn std::error::Error>> {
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
    #[cfg(nx_native)]
    guest::exec::crash_handler::set_main_size(mem_space.bss_off + mem_space.bss_size);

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
        nvn::api::set_guest_entries(&images, &mut |f| mem_space.make_hle_trampoline(f) as usize);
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
        // Runtime breakpoints (any game): reserve a wrapper pool and the shared logging handler (make_hle_trampoline, so
        // a hit runs on a host stack and is in branch range). editor::breakpoint::install patches sites at runtime.
        #[cfg(nx_native)]
        {
            let bp_handler =
                mem_space.make_hle_trampoline(crate::hle!(crate::editor::breakpoint::bp_hit(_, _))) as usize;
            crate::editor::breakpoint::reserve(bp_handler);
        }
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
    // A Unity game's internal-call lookup, found in main's code now rather than on a frame (profile/unity.rs).
    let _ = profile::unity::detected();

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

/// The engine's program: a game, by the command line's settings. nxport's own main, and a Windows app's (the builder
/// copies itself in as the app's nxport.exe and starts here by that name).
pub fn main() -> std::process::ExitCode {
    let layers = match settings::from_args(std::env::args_os()) {
        Ok(l) => l,
        Err(e) => e.exit(),
    };
    match run(layers) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            config::app_error(&e.to_string());
            std::process::ExitCode::FAILURE
        }
    }
}

/// Runs a game. This host has no runtime.
#[cfg(not(nx_runtime))]
pub fn run(_layers: Vec<settings::SettingsPatch>) -> Result<(), Box<dyn std::error::Error>> {
    Err("nxport cannot run games on this host".into())
}

/// Runs a game whose code is lifted: resolves the settings as the native run does, loads and
/// patches the game, then runs its entry chain in the guest library `files.guest_library` (nxport-builder lift-game and
/// compile-guest, with the same settings: the code was lifted as these patch it). The main thread then runs the window
/// (host/display_sdl.rs) and never returns; with --headless it returns when nnMain does.
#[cfg(all(nx_runtime, not(nx_native)))]
pub fn run(layers: Vec<settings::SettingsPatch>) -> Result<(), Box<dyn std::error::Error>> {
    let s = with_game_files(layers)?;
    let null = match s.graphics.gpu {
        settings::GpuBackend::Vulkan => false,
        // Without a window: what it would show comes from the Vulkan backend.
        settings::GpuBackend::Null if s.display.headless => true,
        _ => return Err(format!("no {:?} backend here: --gpu=vulkan, or --gpu=null --headless", s.graphics.gpu).into()),
    };
    if null {
        gpu::install(&gpu::null::NULL);
    } else {
        gpu::install(&vulkan::VULKAN);
    }
    let s = settings::install(s);
    #[cfg(windows)]
    config::app_log();
    // Write-tracked pages and the Vulkan write guard's fault on writes, as natively (guest::exec::crash_handler).
    #[cfg(windows)]
    platform::os::on_access_fault(lifted_access_fault);
    #[cfg(windows)]
    platform::os::report_crashes();
    if !null {
        vulkan::init(s.debug.validate)?;
    }
    // On this thread, before any guest thread: SDL's subsystems belong to the main thread.
    host::audio::init();
    let lib = s.files.guest_library.clone().ok_or("no guest library: --guest-library=<the library compile-guest made>")?;
    let list = lib.with_file_name("modules.txt");
    let names = std::fs::read_to_string(&list).map_err(|e| format!("{}: {e}", list.display()))?;
    let Loaded {
        mem_space,
        sdk: _sdk,
        mod_inits,
        mod_modules,
    } = load()?;
    let modules: Vec<&str> = names.lines().filter(|l| !l.is_empty()).collect();
    // The overlay holds the code of the mods, and calls trampolines only a run with them makes.
    let overlay = s.files.guest_overlay.clone().filter(|_| !s.files.no_mods);
    let overlay_names = match &overlay {
        Some(o) => {
            let list = o.with_file_name("modules.txt");
            std::fs::read_to_string(&list).map_err(|e| format!("{}: {e}", list.display()))?
        }
        None => String::new(),
    };
    let overlay_modules: Vec<&str> = overlay_names.lines().filter(|l| !l.is_empty()).collect();
    // A plugin mod's code runs only if the library was lifted with it (and with its patches: nxport-builder lift-game
    // --patched-image, or the builder).
    if let Some((label, ..)) = mod_modules.iter().find(|(label, ..)| !modules.iter().chain(&overlay_modules).any(|m| *m == mod_module_name(label).as_str())) {
        // A plugin added to the game's data folder after the build: its code was never lifted, and patches are all live
        // patching can take on (no new modules).
        let mod_name = label.split('/').next().unwrap_or(label);
        let dir = horizon::fs::mods().iter().find(|(n, _)| n == mod_name).map(|(_, d)| d.clone());
        if let Some(dir) = dir.filter(|d| !horizon::fs::built_in_mod(d)) {
            return Err(format!(
                "The mod '{mod_name}' has a plugin ({label}). Plugins cannot be added to a Windows app after it is built: \
                 their code is compiled with the game's. Build the app again with it under Built-in mods, or remove it from {}.",
                dir.parent().unwrap_or(&dir).display()
            )
            .into());
        }
        return Err(format!(
            "{label} is a plugin mod, and {} was lifted without it: lift and compile the game again with its mods (the builder does)",
            lib.display()
        )
        .into());
    }
    guest::exec::lifted::install(&lib, &modules, overlay.as_deref().map(|o| (o, overlay_modules.as_slice())), lifted_handlers())?;
    #[cfg(windows)]
    {
        let (start, len) = mem_space.trampoline_range();
        guest::exec::live_patch::set_hle_pool(start, len);
    }
    println!("[+] Lifted: {} ({})", lib.display(), modules.join(", "));
    // --report-guard waits only for faults from guest code.
    #[cfg(windows)]
    if let Some((start, end)) = platform::os::image_range(guest::exec::lifted::library().entry()) {
        gpu::report_guard::set_guest_code_range(start, end);
    }
    #[cfg(windows)]
    if let Some((start, end)) = guest::exec::lifted::overlay_code().and_then(platform::os::image_range) {
        gpu::report_guard::set_overlay_code_range(start, end);
    }
    // --aot-dump: the code as plugin mods patch it, for the lift that holds their patches (guest_modules). Their
    // initialisers and early hooks write it while the game runs; the image is written at --aot-dump-frame.
    let dump_after_mods = matches!(guest::exec::aot::mode(), guest::exec::aot::Mode::Dump(_)) && !mod_inits.is_empty();
    if dump_after_mods {
        guest::exec::aot::defer_dump();
    }
    unsafe { guest::exec::aot::finalize() }?;
    if matches!(guest::exec::aot::mode(), guest::exec::aot::Mode::Dump(_)) && !dump_after_mods {
        println!("[+] AOT: image written; exiting (--aot-dump, no plugin mods)");
        std::process::exit(0);
    }
    let guest_main = std::thread::Builder::new()
        .name("guest-main".into())
        .stack_size(256 << 20)
        .spawn({
            let chain = AssertSend(move || guest_chain(mem_space, mod_inits, dump_after_mods));
            move || {
                guest::tls::mark_guest_thread();
                crate::gpu::frame_breakdown::mark_main();
                chain.run().map_err(|e| e.to_string())
            }
        })?;
    if host::display::headless() {
        return match guest_main.join() {
            Ok(r) => r.map_err(Into::into),
            Err(_) => Err("guest-main thread panicked".into()),
        };
    }
    // As natively: the guest finishing takes the process down, and the main thread owns the window and its event loop.
    std::thread::Builder::new().name("guest-watch".into()).spawn(move || {
        let code = match guest_main.join() {
            Ok(Ok(())) => 0,
            Ok(Err(e)) => {
                eprintln!("[-] guest exited with error: {e}");
                1
            }
            Err(_) => {
                eprintln!("[-] guest-main thread panicked");
                101
            }
        };
        std::process::exit(code);
    })?;
    host::display::run_main_thread()
}

/// A fault on a page the GPU backend or write tracking protects, in the order guest::exec::crash_handler asks them. The
/// guest's lr and fp are in its Cpu, not in the faulting host context: the Fault leaves them 0.
#[cfg(all(nx_runtime, not(nx_native), windows))]
unsafe fn lifted_access_fault(addr: usize, write: bool, pc: usize) -> bool {
    let f = gpu::Fault { addr, pc, lr: 0, fp: 0, write, ctx: 0 };
    gpu::backend().access_fault(&f) || guest::dirty_track::handle_fault(addr) || gpu::backend().late_access_fault(&f)
}

/// What lifted code hands the host: supervisor calls (exlaunch mods' runtimes) go to horizon::svc as natively, the
/// counter is lifted_ticks, and traps and branches to code nothing lifted stop the process with the guest's state.
#[cfg(all(nx_runtime, not(nx_native)))]
fn lifted_handlers() -> guest::exec::lifted::Handlers {
    fn svc(cpu: &mut nxport_lifterlib::abi::Cpu, imm: u32, pc: u64) {
        if imm == 0x26 {
            // svcBreak: where the game gave up (horizon::svc stops the process).
            let main = guest::loader::main_base() as u64;
            eprintln!(
                "[!] svcBreak at {pc:#x} (main+{:#x}), lr {:#x} (main+{:#x}), callers {}",
                pc.wrapping_sub(main),
                cpu.x[30],
                cpu.x[30].wrapping_sub(main),
                horizon::call_log::guest_chain(cpu.x[29] as usize)
            );
        }
        let mut regs: [u64; 8] = cpu.x[..8].try_into().unwrap();
        unsafe { horizon::svc::svc_dispatch(&mut regs, imm as u64) };
        cpu.x[..8].copy_from_slice(&regs);
    }
    fn stop(cpu: &nxport_lifterlib::abi::Cpu, what: &str) -> ! {
        // main-relative only within main (it ends where the module gap starts): the SDK and other modules lie above it,
        // and their addresses are named below (nearest_symbol).
        let (main, gap) = (guest::loader::main_base() as u64, guest::loader::mod_gap().0 as u64);
        let in_main = |a: u64| a >= main && (gap == 0 || a < gap);
        let rel = |a: u64| if in_main(a) { format!("{a:#x} (main+{:#x})", a - main) } else { format!("{a:#x}") };
        eprintln!("[-] Lifted: {what}; pc {}, lr {}, sp {:#x}", rel(cpu.pc), rel(cpu.x[30]), cpu.sp);
        for (reg, a) in [("pc", cpu.pc), ("lr", cpu.x[30])] {
            if let Some((name, off)) = guest::module_loader::nearest_symbol(a as usize) {
                eprintln!("    {reg} in {name}+{off:#x}");
            }
        }
        for (i, r) in cpu.x.chunks(4).enumerate() {
            eprintln!("    x{:<2} {:#018x} {:#018x} {:#018x} {:#018x}", i * 4, r[0], r[1], r[2], r[3]);
        }
        // The lifted functions on the host stack (guest.pdb names them f_<address>): which one dispatched the branch. An
        // unresolved computed branch hands its target to its caller to dispatch, so pc and lr alone do not say.
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let lifted: Vec<String> = bt
            .lines()
            .filter(|l| l.contains(": f_"))
            .map(str::trim)
            .take(12)
            .map(|l| {
                let a = l.rsplit("f_").next().and_then(|h| usize::from_str_radix(h.trim(), 16).ok());
                match a.and_then(guest::module_loader::nearest_symbol) {
                    Some((n, off)) => format!("{l} ({n}+{off:#x})"),
                    None => l.to_string(),
                }
            })
            .collect();
        if !lifted.is_empty() {
            eprintln!("    lifted functions on the host stack, innermost first: {}", lifted.join(" < "));
        }
        std::process::exit(1);
    }
    fn trap(cpu: &mut nxport_lifterlib::abi::Cpu, kind: u32, imm: u32, pc: u64) -> ! {
        cpu.pc = pc;
        stop(cpu, &if kind == 0 { format!("brk #{imm:#x}") } else { "an instruction that was not lifted".to_string() })
    }
    fn unknown(cpu: &mut nxport_lifterlib::abi::Cpu) {
        #[cfg(windows)]
        if guest::exec::live_patch::run_unknown(cpu) {
            return;
        }
        stop(cpu, "a branch to code that was not lifted")
    }
    guest::exec::lifted::Handlers { svc, trap, unknown, ticks: guest::regs::lifted_ticks }
}

/// The names a module loaded next to the game resolves its imports against: the game's own definitions and import
/// targets in guest code or the trampoline pool, the SDK's exports, everything horizon::sdk binds (as the game's
/// imports get it), and a few data objects the engine provides.
#[cfg(nx_runtime)]
fn module_symbols(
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
    for name in [
        "_ZN2nn2ro6detail15g_pAutoLoadListE",
        "_ZN2nn2ro6detail35g_LookupGlobalManualFunctionPointerE",
    ] {
        syms.entry(name.to_string())
            .or_insert(guest::module_loader::RO_DATA_ZERO.as_ptr() as usize);
    }
    syms.insert(
        "_ZN4sead4QuatIfE4unitE".to_string(),
        guest::module_loader::SEAD_QUAT_UNIT.as_ptr() as usize,
    );
    syms.insert(
        "_ZN4sead7Vector3IfE4zeroE".to_string(),
        guest::module_loader::SEAD_VEC3_ZERO.as_ptr() as usize,
    );
    syms
}

/// Registers main's and the SDK's segments for svcQueryMemory (text, rodata, data + bss as the NSOs lay them out), as
/// the kernel reports them: exlaunch counts modules that way, and the SDK's unwinder finds a module's unwind table from
/// the code region holding a PC (nn::ro::detail::GetExceptionInfo).
#[cfg(nx_runtime)]
fn add_module_regions(mem_space: &GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) {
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
