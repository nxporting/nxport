// The guest process image: executable formats, module loading and relocation, code mods and cheats, and write tracking
// of guest memory.

#[cfg(nx_runtime)]
pub mod cheats;
#[cfg(nx_runtime)]
pub mod dirty_track;
pub mod exec;
#[cfg(nx_runtime)]
pub mod frames;
#[cfg(nx_runtime)]
pub mod hook;
#[cfg(nx_runtime)]
pub mod loader;
#[cfg(any(nx_native, windows))]
pub mod memory;
#[cfg(nx_runtime)]
pub mod mod_patches;
#[cfg(nx_runtime)]
pub mod module_loader;
#[cfg(nx_runtime)]
pub mod newlib;
pub mod nso;
#[cfg(nx_runtime)]
pub mod regs;
#[cfg(nx_runtime)]
pub mod tls;
#[cfg(nx_runtime)]
pub mod sdk_loader;

/// Calls the guest function at `addr` with up to eight integer or pointer arguments, on the calling thread's current
/// stack, and returns its x0 (unspecified for a function that returns nothing). The engine enters guest code through
/// here (module initialisers, constructors, nninitStartup, svc threads) or through horizon::thread_stack::run (guest
/// threads on their own stacks), so a runtime that runs lifted guest code has these two places to implement.
/// # Safety
/// `addr` is guest code that takes the given arguments.
#[cfg(nx_native)]
pub unsafe fn call(addr: usize, args: &[u64]) -> u64 {
    use std::mem::transmute;
    type F0 = unsafe extern "C" fn() -> u64;
    type F1 = unsafe extern "C" fn(u64) -> u64;
    type F2 = unsafe extern "C" fn(u64, u64) -> u64;
    type F3 = unsafe extern "C" fn(u64, u64, u64) -> u64;
    type F4 = unsafe extern "C" fn(u64, u64, u64, u64) -> u64;
    type F8 = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64;
    // Guest code is arm64 code called with AAPCS64: integer arguments in x0-x7, the result in x0. Arguments past the
    // ones the function takes are ignored by it.
    match *args {
        [] => transmute::<usize, F0>(addr)(),
        [a] => transmute::<usize, F1>(addr)(a),
        [a, b] => transmute::<usize, F2>(addr)(a, b),
        [a, b, c] => transmute::<usize, F3>(addr)(a, b, c),
        [a, b, c, d] => transmute::<usize, F4>(addr)(a, b, c, d),
        _ => {
            assert!(args.len() <= 8, "guest::call: {} arguments", args.len());
            let mut r = [0u64; 8];
            r[..args.len()].copy_from_slice(args);
            transmute::<usize, F8>(addr)(r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7])
        }
    }
}

/// `call` on a lifted host: through the calling thread's lifted CPU state, on the guest stack it is using (inside an
/// HLE call: the caller's), or on one of the thread's own the first time.
#[cfg(all(nx_runtime, not(nx_native)))]
pub unsafe fn call(addr: usize, args: &[u64]) -> u64 {
    let cpu = crate::guest::exec::lifted::thread_cpu();
    if cpu.sp == 0 {
        cpu.sp = (crate::horizon::thread_stack::allocate(8 << 20).1 & !15) as u64;
    }
    crate::guest::exec::lifted::library().call(cpu, addr as u64, args)
}

/// `call` of a guest function that returns an object through memory: AAPCS64 passes the address of the object in x8.
/// # Safety
/// As `call`; `ret` is where the function constructs its result.
#[cfg(nx_native)]
pub unsafe fn call_into(addr: usize, ret: u64, args: &[u64]) {
    assert!(args.len() <= 8, "guest::call_into: {} arguments", args.len());
    let mut r = [0u64; 8];
    r[..args.len()].copy_from_slice(args);
    core::arch::asm!(
        "blr x9",
        in("x9") addr,
        in("x8") ret,
        inout("x0") r[0] => _,
        inout("x1") r[1] => _,
        inout("x2") r[2] => _,
        inout("x3") r[3] => _,
        inout("x4") r[4] => _,
        inout("x5") r[5] => _,
        inout("x6") r[6] => _,
        inout("x7") r[7] => _,
        clobber_abi("C"),
    );
}

/// `call_into` on a lifted host.
#[cfg(all(nx_runtime, not(nx_native)))]
pub unsafe fn call_into(addr: usize, ret: u64, args: &[u64]) {
    let cpu = crate::guest::exec::lifted::thread_cpu();
    cpu.x[8] = ret;
    call(addr, args);
}

/// Calls the guest function at `addr` that takes one float or none (`arg`) and returns a float: AAPCS64 passes and
/// returns it in s0, which `call` does not carry.
/// # Safety
/// As `call`.
#[cfg(nx_native)]
pub unsafe fn call_f32(addr: usize, arg: Option<f32>) -> f32 {
    match arg {
        Some(a) => std::mem::transmute::<usize, unsafe extern "C" fn(f32) -> f32>(addr)(a),
        None => std::mem::transmute::<usize, unsafe extern "C" fn() -> f32>(addr)(),
    }
}

/// Calls the guest function at `addr` with up to eight integer or pointer arguments and eight floats: AAPCS64 passes the
/// integers in x0-x7 and the floats in s0-s7, each counted on its own (e.g. a line width after a draw context and vertex
/// pointers is s0).
/// # Safety
/// As `call`.
#[cfg(nx_native)]
pub unsafe fn call_with_f32s(addr: usize, args: &[u64], floats: &[f32]) {
    let (mut r, mut f) = ([0u64; 8], [0f32; 8]);
    assert!(args.len() <= 8 && floats.len() <= 8, "guest::call_with_f32s: {} + {} arguments", args.len(), floats.len());
    r[..args.len()].copy_from_slice(args);
    f[..floats.len()].copy_from_slice(floats);
    type Function = unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64, f32, f32, f32, f32, f32, f32, f32, f32);
    std::mem::transmute::<usize, Function>(addr)(r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7]);
}

/// `call_with_f32s` on a lifted host.
#[cfg(all(nx_runtime, not(nx_native)))]
pub unsafe fn call_with_f32s(addr: usize, args: &[u64], floats: &[f32]) {
    assert!(floats.len() <= 8, "guest::call_with_f32s: {} floats", floats.len());
    let cpu = crate::guest::exec::lifted::thread_cpu();
    for (v, f) in cpu.v.iter_mut().zip(floats) {
        *v = f.to_bits() as u128;
    }
    call(addr, args);
}

/// `call_f32` on a lifted host: s0 is the low 32 bits of the CPU state's v0.
#[cfg(all(nx_runtime, not(nx_native)))]
pub unsafe fn call_f32(addr: usize, arg: Option<f32>) -> f32 {
    let cpu = crate::guest::exec::lifted::thread_cpu();
    if let Some(a) = arg {
        cpu.v[0] = a.to_bits() as u128;
    }
    call(addr, &[]);
    f32::from_bits(crate::guest::exec::lifted::thread_cpu().v[0] as u32)
}
