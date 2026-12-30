// Running a game on a host whose processor runs its code.

use super::*;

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
    // (host/display/ios.rs). macOS creates its window before the guest submits anything.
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
