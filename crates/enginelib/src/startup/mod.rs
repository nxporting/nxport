// Startup: settings resolution, loading a game (modules, patches, mods, the SDK registry, the executor), the run loop of
// each host kind, the guest code image for AOT and lifted builds, and capture replays.

use super::*;

#[cfg(nx_runtime)]
mod image;
#[cfg(nx_runtime)]
mod load;
#[cfg(nx_runtime)]
mod run_settings;
#[cfg(all(nx_runtime, not(nx_native)))]
mod run_lifted;
#[cfg(nx_native)]
mod run_native;
#[cfg(nx_runtime)]
mod replay;

#[cfg(nx_runtime)]
pub use image::*;
#[cfg(nx_runtime)]
use load::*;
#[cfg(nx_runtime)]
use run_settings::*;
#[cfg(nx_runtime)]
pub use replay::*;
#[cfg(all(nx_runtime, not(nx_native)))]
pub use run_lifted::run;
#[cfg(nx_native)]
pub use run_native::run;

#[cfg(nx_native)]
use std::thread;

#[cfg(nx_runtime)]
use guest::loader::GuestMemorySpace;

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
