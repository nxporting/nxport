// The guest code image, for hosts that run it signed or lifted.

use super::*;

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
#[cfg(windows)]
pub fn guest_image_for_native(s: settings::Settings) -> Result<Vec<u8>, String> {
    guest::exec::aot::patch_for_native();
    guest_image(s)
}

/// Guest code as the lifter takes it (nxport-builderlib's lift): a module's memory from `base`, with its executable range.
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
pub(super) fn c_ident(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// The lifted module name of a mod's module (its label: "mod folder/subsdkN").
pub(super) fn mod_module_name(label: &str) -> String {
    format!("mod_{}", c_ident(label))
}

/// The game's code loaded and patched with `settings` (as guest_image), as modules to lift: main, the sdk module, the
/// plugin mods' modules, then every other code region the load made (islands, stubs), except the HLE trampolines,
/// which lifted code reaches through the host (guest::exec::lifted::host_call), but with the hook code between them
/// (make_code_block). The guest sits at its fixed base, so the addresses hold in the run that uses the lifted code. Once
/// per process.
///
/// Plugin mods patch the game's code from their initialisers and early hooks, so a load does not hold their patches: a
/// first lift without them runs the game to an image (`--aot-dump` on a lifted run), and `patched` (that image) then
/// replaces the code of every region it holds.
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
    modules.extend(l.mem_space.code_blocks.iter().enumerate().map(|(i, &(start, len))| GuestModule {
        name: format!("hook_code_{i}"),
        base: start as u64,
        image: copy(start, len),
        text: start as u64..(start + len) as u64,
        dynamic: false,
        patched: Vec::new(),
    }));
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
