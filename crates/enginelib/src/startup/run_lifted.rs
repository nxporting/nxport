// Running a game whose code is lifted.

use super::*;

/// Runs a game whose code is lifted: resolves the settings as the native run does, loads and
/// patches the game, then runs its entry chain in the guest library `files.guest_library` (nxport-builder lift-game and
/// compile-guest, with the same settings: the code was lifted as these patch it). The main thread then runs the window
/// (host/display/sdl.rs) and never returns; with --headless it returns when nnMain does.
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
#[cfg(windows)]
pub(super) unsafe fn lifted_access_fault(addr: usize, write: bool, pc: usize) -> bool {
    let f = gpu::Fault { addr, pc, lr: 0, fp: 0, write, ctx: 0 };
    gpu::backend().access_fault(&f) || guest::dirty_track::handle_fault(addr) || gpu::backend().late_access_fault(&f)
}

/// What lifted code hands the host: supervisor calls (exlaunch mods' runtimes) go to horizon::svc as natively, the
/// counter is lifted_ticks, and traps and branches to code nothing lifted stop the process with the guest's state.
pub(super) fn lifted_handlers() -> guest::exec::lifted::Handlers {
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
