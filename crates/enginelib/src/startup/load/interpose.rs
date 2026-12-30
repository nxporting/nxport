// Calls that would stay inside the sdk module, sent to the engine's functions.

use super::*;

/// SDK interposition: calls inside the sdk module to its own functions bypass every GOT, so its definitions of
/// the functions horizon::sdk binds are patched to jump to the engine's (through trampolines, which restore the
/// guest's x18 / tpidr_el0 and switch stacks). Otherwise sdk code would open services over IPC, or run cache
/// instructions Darwin traps (FlushDataCache).
pub(super) fn sdk(mem_space: &mut GuestMemorySpace, sdk_mod: &guest::sdk_loader::SdkModule) {
    #[cfg(all(nx_runtime, windows))]
    guest::exec::live_patch::set_sdk(
        sdk_mod.base + sdk_mod.ro_off,
        sdk_mod.base + sdk_mod.image_size,
        sdk_mod.text_start,
        sdk_mod.text_start + sdk_mod.text_size,
    );
    list_imports(mem_space, sdk_mod);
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
    interpose_operators(mem_space, sdk_mod);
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

/// C++ replaceable operators: when main defines the global operator new/delete (e.g. an IL2CPP pool
/// allocator), they interpose the SDK's own definitions, as ELF main-wins global interposition does on
/// hardware. Without this a std::string buffer allocated by main's operator new is freed by the SDK's
/// basic_string through the SDK's (nlib) operator delete, and nlib rejects the foreign pointer.
fn interpose_operators(mem_space: &GuestMemorySpace, sdk_mod: &guest::sdk_loader::SdkModule) {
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
}

/// --log-imports, --list-hle-imports.
fn list_imports(mem_space: &GuestMemorySpace, sdk_mod: &guest::sdk_loader::SdkModule) {
    let default_stub = mem_space.default_stub_ptr;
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
}
