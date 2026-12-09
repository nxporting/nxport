// Runtime-settable breakpoints on guest code: patch an instruction to branch into a generic logging wrapper, without a
// rebuild (and, from the Memory navigator, without a restart). The engine's own "software breakpoint" — a branch into a
// Rust handler that sees the guest arguments — used for live RE (e.g. the banc visitor that registers each actor). It
// avoids lldb's problems (signal stealing, clobbered TPIDR/x18) because it is just a branch into our code.
//
// Mechanics mirror model::hook: a wrapper saves x0-x7, calls a shared make_hle_trampoline handler (so it runs on a host
// stack and is in branch range) with (ptr to the saved regs, breakpoint id), restores the args, runs the displaced
// first instruction (relocated), and branches back. Installing at runtime flips the wrapper and the site pages
// read-write around the write, then back to read-execute (macOS forbids write+execute together), and flushes the
// icache. macOS/dev tool.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

/// Words per wrapper (15 used + pad). make_code_block rounds up to its entry size.
const BP_WORDS: usize = 16;
/// Reserved wrappers.
pub const POOL_BPS: usize = 32;
pub const POOL_WORDS: usize = BP_WORDS * POOL_BPS;

struct Bp {
    addr: usize,
    label: String,
    orig: u32,
    active: bool,
}

static BPS: Mutex<Vec<Bp>> = Mutex::new(Vec::new());
static POOL_BASE: AtomicUsize = AtomicUsize::new(0);
static POOL_CURSOR: AtomicUsize = AtomicUsize::new(0);
static HANDLER: AtomicUsize = AtomicUsize::new(0);

/// Optional deref-capture: on a breakpoint's first hit follow the CAP_CHAIN from x<CAP_REG> and record CAP_LEN bytes, so a
/// breakpoint on a function that takes a struct pointer (e.g. the banc visitor's &parsedActor) surfaces that struct's
/// fields (a Translate vec3). CAP_REG = usize::MAX means off. The target should be stack/heap, not device memory.
const CAP_MAX: usize = 16; // u64 slots captured (128 bytes)
const CHAIN_MAX: usize = 6; // pointer-chain offsets
static CAP_REG: AtomicUsize = AtomicUsize::new(usize::MAX);
static CAP_LEN: AtomicUsize = AtomicUsize::new(0);
// The pointer chain: start at x<CAP_REG>, then for each offset add it and, for all but the last, dereference; read
// CAP_LEN bytes at the final address. One offset = a plain [reg+off]; more = follow pointers. General headless
// pointer-following (the navigator's job in a windowed session; this is the headless equivalent, not a per-case hack).
static CAP_CHAIN: [std::sync::atomic::AtomicI64; CHAIN_MAX] =
    [const { std::sync::atomic::AtomicI64::new(0) }; CHAIN_MAX];
static CAP_CHAIN_N: AtomicUsize = AtomicUsize::new(0);

// Scan mode: on the first hit, record x<SCAN_REG>; at drain, walk its object graph (editor::explore) looking for a
// coordinate-like vec3 / strings — auto-finds where a world transform sits in a struct whose layout we don't know yet.
static SCAN_REG: AtomicUsize = AtomicUsize::new(usize::MAX);
static SCAN_ADDR: [AtomicU64; POOL_BPS] = [const { AtomicU64::new(0) }; POOL_BPS];
static SCAN_DONE: [AtomicBool; POOL_BPS] = [const { AtomicBool::new(false) }; POOL_BPS];

// Conditional breakpoint: act only when the first f32 at the capture chain target is in [COND_MIN, COND_MAX] — targets a
// specific object among many (e.g. the model at the player's X). usize::MAX in COND_MIN bits = off.
static COND_ON: AtomicBool = AtomicBool::new(false);
static COND_MIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static COND_MAX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Configure the condition from "min,max" (floats): capture/scan/poke/watch act only when the capture chain's first f32
/// is in that range.
pub fn set_cond(spec: &str) {
    let v: Vec<f32> = spec.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect();
    if v.len() == 2 {
        COND_MIN.store(v[0].to_bits(), Ordering::SeqCst);
        COND_MAX.store(v[1].to_bits(), Ordering::SeqCst);
        COND_ON.store(true, Ordering::SeqCst);
        println!("[bp] condition: act only when the chain's first f32 is in [{}, {}]", v[0], v[1]);
    } else {
        println!("[bp] bad --breakpoint-cond {spec:?} (want min,max)");
    }
}

// Watch mode: on the first hit, arm a write-watchpoint on the capture chain's target so the next writer (e.g. the
// per-frame matrix setter upstream of the draw) is reported with its PC/LR by the crash handler ([WATCH] lines).
static WATCH_ARM: AtomicBool = AtomicBool::new(false);
pub fn set_watch() {
    WATCH_ARM.store(true, Ordering::SeqCst);
    println!("[bp] arm a write-watchpoint on the capture chain target at first hit");
}

// Poke mode: every hit, add (dx,dy,dz) to the three f32 at the capture chain's target. Tests whether a found transform
// is the live editable one (displace it and see the scene move). Writes are guarded (data pages only).
static POKE_ON: AtomicBool = AtomicBool::new(false);
static POKE: [std::sync::atomic::AtomicU32; 3] = [const { std::sync::atomic::AtomicU32::new(0) }; 3];

/// Configure poke from "dx,dy,dz" (floats): added to the capture chain's 3 f32 on every hit.
pub fn set_poke(spec: &str) {
    let v: Vec<f32> = spec.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect();
    if v.len() == 3 {
        for (i, slot) in POKE.iter().enumerate() {
            slot.store(v[i].to_bits(), Ordering::SeqCst);
        }
        POKE_ON.store(true, Ordering::SeqCst);
        println!("[bp] poke +({}, {}, {}) at the capture chain target every hit", v[0], v[1], v[2]);
    } else {
        println!("[bp] bad --breakpoint-poke {spec:?} (want dx,dy,dz)");
    }
}

/// Resolve the capture pointer chain from the saved registers to its final address (None if a hop is unreadable).
unsafe fn resolve_chain(r: &[u64]) -> Option<u64> {
    let reg = CAP_REG.load(Ordering::Relaxed);
    let n = CAP_CHAIN_N.load(Ordering::Relaxed);
    if reg >= 8 || n == 0 {
        return None;
    }
    let mut addr = r[reg];
    for i in 0..n {
        addr = (addr as i64).wrapping_add(CAP_CHAIN[i].load(Ordering::Relaxed)) as u64;
        if i + 1 < n {
            addr = super::read_u64(addr)?;
        }
    }
    Some(addr)
}

/// Configure scan mode: the register (0-7) whose pointee graph to scan for coordinate vec3s on the first hit.
pub fn set_scan(reg: usize) {
    if reg < 8 {
        SCAN_REG.store(reg, Ordering::SeqCst);
        println!("[bp] scan x{reg}'s object graph for a coordinate vec3 on first hit");
    }
}

/// Configure deref-capture from "reg:chain:len": reg 0-7; chain is one or more '/'-separated offsets (hex/decimal,
/// may be negative) — each but the last is a pointer to follow; len bytes are read at the end. "0:0:0x48" reads
/// [x0] (one offset); "0:8/0:0x40" follows *(x0+8) then reads +0, i.e. the struct x0+8 points at.
pub fn set_capture(spec: &str) {
    let num = |s: &str| -> Option<i64> {
        let s = s.trim();
        let (neg, s) = s.strip_prefix('-').map_or((false, s), |r| (true, r));
        let v = s.strip_prefix("0x").map_or_else(|| s.parse::<i64>().ok(), |h| i64::from_str_radix(h, 16).ok())?;
        Some(if neg { -v } else { v })
    };
    let parts: Vec<&str> = spec.split(':').collect();
    if let (Some(Some(reg)), Some(chain), Some(Some(len))) =
        (parts.first().map(|s| num(s)), parts.get(1), parts.get(2).map(|s| num(s)))
    {
        let offs: Option<Vec<i64>> = chain.split('/').map(num).collect();
        if let Some(offs) = offs {
            if (0..8).contains(&reg) && (1..=CHAIN_MAX).contains(&offs.len()) {
                CAP_REG.store(reg as usize, Ordering::SeqCst);
                CAP_LEN.store((len as usize).min(CAP_MAX * 8), Ordering::SeqCst);
                for (i, slot) in CAP_CHAIN.iter().enumerate() {
                    slot.store(*offs.get(i).unwrap_or(&0), Ordering::SeqCst);
                }
                CAP_CHAIN_N.store(offs.len(), Ordering::SeqCst);
                println!("[bp] capture x{reg} chain {offs:#x?} {len} bytes on first hit");
                return;
            }
        }
    }
    println!("[bp] bad --breakpoint-capture {spec:?} (want reg:chain:len, e.g. 0:8/0:0x40)");
}

/// Called once at startup: record the shared handler trampoline (make_hle_trampoline of bp_hit) and map a dedicated
/// pool for wrappers. The HLE trampoline pool is read-execute after finalize and cannot be made writable again, so
/// wrappers need their own mapping; it is placed next to the handler so a wrapper's branches to the handler and back
/// to a patched site stay within ±128 MiB. It is left read-execute and flipped read-write only around each write
/// (macOS forbids a page being writable and executable at once).
pub fn reserve(handler_tramp: usize) {
    HANDLER.store(handler_tramp, Ordering::SeqCst);
    let bytes = {
        let p = crate::platform::os::page_size();
        (POOL_WORDS * 4 + p - 1) & !(p - 1)
    };
    unsafe {
        match crate::platform::os::reserve(crate::platform::os::At::Near(handler_tramp), bytes) {
            // PROT_NONE now; write_code flips RW to write, then RX. (max_prot of an anonymous reservation allows both.)
            Ok(base) => POOL_BASE.store(base, Ordering::SeqCst),
            Err(e) => println!("[bp] wrapper pool reserve failed: {e}"),
        }
    }
}

fn alloc_wrapper() -> Option<usize> {
    let base = POOL_BASE.load(Ordering::SeqCst);
    if base == 0 {
        return None;
    }
    let cur = POOL_CURSOR.fetch_add(BP_WORDS, Ordering::SeqCst);
    if cur + BP_WORDS > POOL_WORDS {
        return None;
    }
    Some(base + cur * 4)
}

fn branch(from: usize, to: usize, link: bool) -> Option<u32> {
    let d = to as i64 - from as i64;
    (d.abs() < 1 << 27).then(|| (if link { 0x9400_0000 } else { 0x1400_0000 }) | ((d >> 2) as u32 & 0x03ff_ffff))
}

/// ADRP (relocated below) is fine; refuse the other PC-relative first instructions the relocator can't fix.
fn pc_relative_unhandled(w: u32) -> bool {
    if w & 0x9f00_0000 == 0x9000_0000 {
        return false; // ADRP
    }
    (w & 0x9f00_0000 == 0x1000_0000)   // ADR
        || (w & 0xfc00_0000 == 0x1400_0000) // B
        || (w & 0xfc00_0000 == 0x9400_0000) // BL
        || (w & 0xff00_0010 == 0x5400_0000) // B.cond
        || (w & 0x7e00_0000 == 0x3400_0000) // CBZ/CBNZ
        || (w & 0x7e00_0000 == 0x3600_0000) // TBZ/TBNZ
        || (w & 0x3b00_0000 == 0x1800_0000) // LDR/LDRSW/PRFM (literal)
}

/// Relocate an ADRP so it computes the same page from the wrapper (other instructions are position-independent).
fn relocate(instruction: u32, from: usize, to: usize) -> Option<u32> {
    if instruction & 0x9f00_0000 != 0x9000_0000 {
        return Some(instruction);
    }
    let imm = (((instruction >> 5) & 0x7ffff) << 2 | (instruction >> 29) & 3) as i64;
    let imm = (imm << 43) >> 43;
    let page = ((from & !0xfff) as i64).wrapping_add(imm << 12);
    let delta = (page - (to & !0xfff) as i64) >> 12;
    if delta.abs() >= 1 << 20 {
        return None;
    }
    let d = delta as u32;
    Some((instruction & 0x9f00_001f) | (d & 3) << 29 | ((d >> 2) & 0x7ffff) << 5)
}

unsafe fn write_code(dst: usize, words: &[u32]) -> bool {
    use crate::platform::os::{page_size, protect, Prot};
    // mprotect needs page-aligned bounds, and macOS arm64 pages are 16 KiB (a 4 KiB mask fails with EINVAL). Flip the
    // page(s) read-write to write, then back to read-execute: macOS rejects write+execute together (EACCES), so never
    // ask for both at once. Report failure so install backs out instead of patching a half.
    let page = page_size();
    let start = dst & !(page - 1);
    let end = (dst + words.len() * 4 + page - 1) & !(page - 1);
    if let Err(e) = protect(start, end - start, Prot::ReadWrite) {
        println!("[bp] protect RW failed for {start:#x}..{end:#x}: {e}");
        return false;
    }
    for (k, w) in words.iter().enumerate() {
        std::ptr::write((dst as *mut u32).add(k), *w);
    }
    if let Err(e) = protect(start, end - start, Prot::ReadExec) {
        println!("[bp] protect RX failed for {start:#x}..{end:#x}: {e}");
        return false;
    }
    crate::platform::os::flush_icache(dst, words.len() * 4);
    true
}

/// Set a breakpoint. `target` is a main+offset (small) or an absolute guest address (>= guest base). Returns false with
/// a logged reason if it cannot be placed (pool full, out of range, or a PC-relative first instruction — try +4).
pub unsafe fn install(target: usize, label: &str) -> bool {
    let base = crate::guest::exec::crash_handler::get_guest_base();
    if base == 0 {
        println!("[bp] no guest base yet");
        return false;
    }
    let addr = if target < base { base + target } else { target };
    if !super::readable_exec(addr) {
        println!("[bp] {addr:#x} is not in mapped executable memory");
        return false;
    }
    {
        let g = BPS.lock().unwrap();
        if let Some(b) = g.iter().find(|b| b.addr == addr && b.active) {
            println!("[bp] already set: {} @ {addr:#x}", b.label);
            return true;
        }
    }
    let site = addr as *mut u32;
    let orig = std::ptr::read(site);
    if pc_relative_unhandled(orig) {
        println!("[bp] cannot break at {addr:#x}: first insn {orig:#010x} is PC-relative; try the next instruction (+4)");
        return false;
    }
    let Some(wrap) = alloc_wrapper() else {
        println!("[bp] pool exhausted ({POOL_BPS} max)");
        return false;
    };
    let handler = HANDLER.load(Ordering::SeqCst);
    let id = {
        let mut g = BPS.lock().unwrap();
        let id = g.len();
        g.push(Bp { addr, label: label.to_string(), orig, active: true });
        id
    };
    let (Some(bl_handler), Some(back), Some(disp)) = (
        branch(wrap + 7 * 4, handler, true),
        branch(wrap + 14 * 4, addr + 4, false),
        relocate(orig, addr, wrap + 13 * 4),
    ) else {
        println!("[bp] cannot place wrapper for {addr:#x} (out of branch range)");
        return false;
    };
    let code: [u32; 16] = [
        0xa9ba7bfd,                               // stp x29, x30, [sp, #-0x60]!
        0xa90107e0,                               // stp x0, x1, [sp, #0x10]
        0xa9020fe2,                               // stp x2, x3, [sp, #0x20]
        0xa90317e4,                               // stp x4, x5, [sp, #0x30]
        0xa9041fe6,                               // stp x6, x7, [sp, #0x40]
        0x910043e0,                               // add x0, sp, #0x10  (ptr to saved x0..x7)
        0xd2800001 | (((id as u32) & 0xffff) << 5), // movz x1, #id
        bl_handler,                               // bl handler
        0xa94107e0,                               // ldp x0, x1, [sp, #0x10]
        0xa9420fe2,                               // ldp x2, x3, [sp, #0x20]
        0xa94317e4,                               // ldp x4, x5, [sp, #0x30]
        0xa9441fe6,                               // ldp x6, x7, [sp, #0x40]
        0xa8c67bfd,                               // ldp x29, x30, [sp], #0x60
        disp,                                     // the displaced first instruction
        back,                                     // b addr+4
        0xd4200000,                               // brk #0 (pad)
    ];
    if !write_code(wrap, &code) {
        return false;
    }
    let Some(to_wrap) = branch(addr, wrap, false) else {
        println!("[bp] site out of range to wrapper for {addr:#x}");
        return false;
    };
    if !write_code(addr, &[to_wrap]) {
        return false;
    }
    println!("[bp] set [{id}] {label} @ {addr:#x} (orig {orig:#010x}, wrapper {wrap:#x})");
    true
}

/// Remove a breakpoint: restore the original instruction at the site. `target` is a main+offset or absolute address,
/// as for install. The wrapper slot is not reclaimed (bounded pool; a dev session sets far fewer than the cap).
pub unsafe fn uninstall(target: usize) -> bool {
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let addr = if base != 0 && target < base { base + target } else { target };
    let orig = {
        let mut g = BPS.lock().unwrap();
        match g.iter_mut().find(|b| b.addr == addr && b.active) {
            Some(b) => {
                b.active = false;
                b.orig
            }
            None => {
                println!("[bp] no active breakpoint at {addr:#x}");
                return false;
            }
        }
    };
    if write_code(addr, &[orig]) {
        println!("[bp] cleared @ {addr:#x}");
        true
    } else {
        false
    }
}

/// Remove every active breakpoint (restore all sites).
pub unsafe fn clear_all() {
    let addrs: Vec<usize> = BPS.lock().unwrap().iter().filter(|b| b.active).map(|b| b.addr).collect();
    for a in addrs {
        uninstall(a);
    }
}

// Per-breakpoint hit count and a one-shot capture of the first hit's eight argument registers. The handler only writes
// these atomics — no lock, no allocation, no stdout — because it runs on whatever (often worker) guest thread hit the
// site, nested inside the HLE trampoline; doing I/O there SIGBUSes (printing / allocating from that context is unsafe).
// drain() on the Presentation Thread prints captures.
static HITS: [AtomicU64; POOL_BPS] = [const { AtomicU64::new(0) }; POOL_BPS];
static FIRST_REGS: [[AtomicU64; 8]; POOL_BPS] = [const { [const { AtomicU64::new(0) }; 8] }; POOL_BPS];
static CAPTURED: [AtomicBool; POOL_BPS] = [const { AtomicBool::new(false) }; POOL_BPS];
static PRINTED: [AtomicBool; POOL_BPS] = [const { AtomicBool::new(false) }; POOL_BPS];
// The deref-capture target address recorded at the first hit; drain() reads from it on the present thread. Recording
// the address (not the bytes) lets drain see a struct the callee FILLS after entry (e.g. a parser's out pointer), and
// keeps the read off the hooked worker thread. 0 = none captured.
static CAP_ADDR: [AtomicU64; POOL_BPS] = [const { AtomicU64::new(0) }; POOL_BPS];

/// The shared handler: record the hit and (once) the eight argument registers. Lock-free and I/O-free on purpose — see
/// the note above. It does NOT dereference the registers (one could be a device/GPU pointer that SIGBUSes on CPU read);
/// follow pointers afterwards with the guarded Memory navigator.
pub unsafe extern "C" fn bp_hit(regs: usize, id: usize) {
    if id >= POOL_BPS {
        return;
    }
    let r = std::slice::from_raw_parts(regs as *const u64, 8);
    // Conditional: act only when the capture chain's first f32 is in range (targets a specific object among many).
    if COND_ON.load(Ordering::Relaxed) {
        let lo = f32::from_bits(COND_MIN.load(Ordering::Relaxed));
        let hi = f32::from_bits(COND_MAX.load(Ordering::Relaxed));
        match resolve_chain(r).and_then(|a| super::read_f32(a)) {
            Some(v) if v >= lo && v <= hi => {}
            _ => return,
        }
    }
    HITS[id].fetch_add(1, Ordering::Relaxed);
    // Poke: every hit, add (dx,dy,dz) to the 3 f32 at the capture chain target (guarded write; data pages only). Tests
    // whether a found transform is the live editable one.
    if POKE_ON.load(Ordering::Relaxed) && CAP_LEN.load(Ordering::Relaxed) > 0 {
        if let Some(addr) = resolve_chain(r) {
            for (i, slot) in POKE.iter().enumerate() {
                let d = f32::from_bits(slot.load(Ordering::Relaxed));
                if d != 0.0 {
                    if let Some(cur) = super::read_f32(addr + i as u64 * 4) {
                        super::write_f32(addr + i as u64 * 4, cur + d);
                    }
                }
            }
        }
    }
    if !CAPTURED[id].swap(true, Ordering::AcqRel) {
        for (k, slot) in FIRST_REGS[id].iter().enumerate() {
            slot.store(r[k], Ordering::Relaxed);
        }
        // Optional deref-capture: follow the pointer chain now and record the final address; drain() reads the struct
        // later on the present thread (so it sees fields the callee fills after entry, off this hooked worker thread).
        if CAP_LEN.load(Ordering::Relaxed) > 0 {
            let a = resolve_chain(r).unwrap_or(0);
            CAP_ADDR[id].store(a, Ordering::Relaxed);
            if a != 0 && WATCH_ARM.swap(false, Ordering::AcqRel) {
                crate::guest::exec::crash_handler::add_watchpoint(a as usize);
            }
        }
        let sreg = SCAN_REG.load(Ordering::Relaxed);
        if sreg < 8 {
            SCAN_ADDR[id].store(r[sreg], Ordering::Relaxed);
        }
    }
}

/// One breakpoint for the Memory navigator: its site, label, whether it is still armed, how many times it has been hit,
/// and the first hit's x0..x7 (so the navigator can turn each register into a navigable root).
pub struct BpView {
    pub addr: usize,
    pub label: String,
    pub active: bool,
    pub hits: u64,
    pub regs: [u64; 8],
}

/// Snapshot of all breakpoints (armed or cleared) for the navigator. Following a captured pointer is the navigator's
/// general job, not the handler's.
pub fn hits_snapshot() -> Vec<BpView> {
    let g = BPS.lock().unwrap();
    g.iter()
        .enumerate()
        .map(|(id, bp)| BpView {
            addr: bp.addr,
            label: bp.label.clone(),
            active: bp.active,
            hits: HITS[id].load(Ordering::Relaxed),
            regs: std::array::from_fn(|k| FIRST_REGS[id][k].load(Ordering::Relaxed)),
        })
        .collect()
}

/// Print any newly-captured breakpoint hits. Called on the Presentation Thread (present), where stdout is safe.
pub fn drain() {
    let g = BPS.lock().unwrap();
    for (id, bp) in g.iter().enumerate() {
        if CAPTURED[id].load(Ordering::Acquire) && !PRINTED[id].swap(true, Ordering::AcqRel) {
            let r: Vec<String> = FIRST_REGS[id].iter().map(|s| format!("{:#x}", s.load(Ordering::Relaxed))).collect();
            println!(
                "[bp] hit [{id}] {} @ {:#x}  x0..x7 = [{}]  (total so far {})",
                bp.label,
                bp.addr,
                r.join(", "),
                HITS[id].load(Ordering::Relaxed)
            );
            // Deref-capture: read the recorded struct address now (present thread, guarded). It reflects any fields the
            // callee filled after entry — e.g. a parser's out pointer shows the parsed Translate/Rotate/Scale.
            let len = CAP_LEN.load(Ordering::Relaxed);
            let addr = CAP_ADDR[id].load(Ordering::Relaxed);
            if len > 0 && addr != 0 {
                println!("[bp]   cap @ {addr:#x}:");
                for k in 0..len.div_ceil(8) as u64 {
                    match super::read_u64(addr + k * 8) {
                        Some(v) => {
                            let (f0, f1) = (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32));
                            println!("[bp]   cap +{:#05x}  {v:016x}  {f0:>13.4} {f1:>13.4}", k * 8);
                        }
                        None => break,
                    }
                }
            }
        }
        // Scan mode: walk the recorded register's object graph for a coordinate vec3 / strings (auto-find a transform).
        let saddr = SCAN_ADDR[id].load(Ordering::Relaxed);
        if saddr != 0 && !SCAN_DONE[id].swap(true, Ordering::AcqRel) {
            println!("[bp] scan [{id}] from {saddr:#x}:");
            super::explore(&format!("bp{id}"), saddr, 3);
        }
    }
}
