// The guest code's instructions a host runs differently: x18, the thread pointer, load-exclusives.

use super::*;

/// x18 (guest/exec/trampoline.rs): macOS keeps x18 for this process (linked against a macOS SDK < 13, .cargo/config.toml);
/// where the kernel does not (iOS, the simulator, a macOS build without that link flag) every x18 use of main
/// and the SDK is rewritten into an island of stubs that keep the value in a TSD slot. Before the SDK
/// interposition and the tpidr rewrite, so `mrs x18, tpidr_el0` sites are handled by the x18 stubs.
pub(super) fn x18(mem_space: &GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>, x18_ctx_ptr: usize) -> Result<(), Box<dyn std::error::Error>> {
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
        if let Some(sdk_mod) = sdk {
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
    Ok(())
}

/// Guest reads of tpidr_el0 get XNU's per-CPU value after a reschedule; point them at the stable
/// copy of the guest TLS pointer (guest/exec/tpidr_rewrite.rs). Main text is still writable here; the SDK's is R-X.
pub(super) fn thread_pointer_and_exclusives(mem_space: &GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) -> Result<(), Box<dyn std::error::Error>> {
    let mut ranges = vec![(mem_space.base_ptr as usize, mem_space.text_size, false)];
    if let Some(sdk_mod) = sdk {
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
    // Plain load-exclusives become acquire loads (guest/exec/exclusive_rewrite.rs).
    let n = unsafe { guest::exec::exclusive_rewrite::rewrite(&ranges) };
    println!("[+] load-exclusive rewrite: {n} sites now acquire");
    Ok(())
}
