// The modules next to main and the sdk: the game's own, the mods' and those a game loads as it runs.

use guest::module_loader::RoLoader;

use super::*;

#[derive(Default)]
pub(super) struct Mods {
    pub(super) inits: Vec<(String, usize)>,
    pub(super) modules: Vec<(String, usize, usize, std::ops::Range<usize>)>,
}

pub(super) fn load(mem_space: &mut GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) -> Result<Mods, Box<dyn std::error::Error>> {
    if horizon::fs::mods().iter().any(|(_, d)| horizon::fs::mod_has_plugin(d)) {
        return Ok(with_plugins(mem_space, sdk));
    }
    if mem_space.imports().iter().any(|(_, n)| n.starts_with("_ZN2nn2ro10LoadModule")) {
        for_run_time(mem_space, sdk)?;
    }
    Ok(Mods::default())
}

/// Mod modules (exefs/subsdk0..9 of the enabled mods, e.g. exlaunch plugins like UltraCam). Their imports
/// resolve to whatever the game's own imports resolved to (so they reach the same HLE), then SDK exports and
/// what horizon::sdk binds. QueryMemory (horizon::svc) presents the guest
/// modules in rtld/main/mods/sdk order, as exlaunch expects when it locates the game's code.
fn with_plugins(mem_space: &mut GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) -> Mods {
    let main_base = mem_space.base_ptr as usize;
    add_rtld_placeholder();
    add_module_regions(mem_space, sdk);
    let (pool, pool_len) = mem_space.trampoline_range();
    horizon::svc::add_hookable(pool, pool_len);
    let mut syms = module_symbols(mem_space, sdk, main_base);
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
    let ro = RoLoader { svc_entry, unresolved };
    // The reserved gap after main and its island slot (guest/loader.rs): modules are mapped there with MAP_FIXED.
    let mut hint = guest::loader::mod_gap().0;
    load_games_own(sdk, &mut syms, &ro, &mut hint);
    let loaded = load_plugins(sdk, &syms, &ro, &mut hint);
    guest::module_loader::set_ro_loader(ro, hint);
    guest::module_loader::set_symbols(syms);
    loaded
}

/// A game that loads its own modules (NROs) at run time: nn::ro::LoadModule maps and links them.
fn for_run_time(mem_space: &mut GuestMemorySpace, sdk: Option<&guest::sdk_loader::SdkModule>) -> Result<(), Box<dyn std::error::Error>> {
    let main_base = mem_space.base_ptr as usize;
    add_module_regions(mem_space, sdk);
    let syms = module_symbols(mem_space, sdk, main_base);
    let svc_entry = mem_space.make_hle_trampoline(crate::hle!(horizon::svc::svc_dispatch(_, _))) as usize;
    let unresolved =
        mem_space.make_hle_trampoline(crate::hle!(guest::module_loader::unresolved_import())) as usize;
    let first = guest::loader::mod_gap().0;
    guest::module_loader::set_ro_loader(RoLoader { svc_entry, unresolved }, first);
    guest::module_loader::set_symbols(syms);
    // Lifted code: every NRO of the RomFS has its own slot, where the builder lifted it (guest_modules).
    #[cfg(not(nx_native))]
    {
        guest::module_loader::set_ro_slots(&guest::module_loader::romfs_nros(game::romfs()), first)?;
    }
    Ok(())
}

/// A placeholder rtld module below main (exlaunch counts modules from rtld = 0, main = 1). Its slot was reserved
/// directly below main in GuestMemorySpace::allocate.
fn add_rtld_placeholder() {
    use horizon::svc::{
        add_region, Region, MEM_CODE_MUTABLE, MEM_CODE_STATIC, PERM_R, PERM_RW, PERM_RX,
    };
    unsafe {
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
}

/// The game's own subsdk modules (TotK: subsdk0 = the movie library) come before the mods' in rtld's order,
/// and mods address modules by index. Load them into the map (relocated, runnable), but leave the game's imports
/// and initialisers as they were: the engine does not run these libraries.
fn load_games_own(sdk: Option<&guest::sdk_loader::SdkModule>, syms: &mut std::collections::HashMap<String, usize>, ro: &RoLoader, hint: &mut usize) {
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
                *hint,
                &|n| syms.get(n).copied(),
                ro.svc_entry,
                ro.unresolved,
            )
        } {
            Ok(m) => {
                *hint = (m.base + m.image_size + 0x20_0000) & !0x3fff;
                if let Some(sdk_mod) = sdk {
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
}

/// The enabled mods' modules.
fn load_plugins(sdk: Option<&guest::sdk_loader::SdkModule>, syms: &std::collections::HashMap<String, usize>, ro: &RoLoader, hint: &mut usize) -> Mods {
    let mut loaded = Mods::default();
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
                guest::module_loader::load(&path, &label, *hint, &resolve, ro.svc_entry, ro.unresolved)
            } {
                Ok(m) => {
                    *hint = (m.base + m.image_size + 0x20_0000) & !0x3fff;
                    loaded.modules.push((label.clone(), m.base, m.image_size, m.text.clone()));
                    if let Some(init) = m.init {
                        loaded.inits.push((label, init));
                    }
                }
                Err(e) => println!("[!] Mods: {} not loaded: {}", label, e),
            }
        }
    }
    loaded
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
