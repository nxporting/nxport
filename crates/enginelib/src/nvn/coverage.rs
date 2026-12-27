// --log-nvn-coverage: every NVN entry the game calls, counted by the game function that made the call.
//
// The call's origin is the guest return address the entry's trampoline leaves in x17 (guest/loader.rs
// make_hle_trampoline_lr; a call made by engine code, such as the render port's, arrives without an HLE stub as its
// return address). The containing function is the nearest start at or below it in the profile's table of all function
// starts of main; the functions that issue NVN calls carry their port class, the others (callers of NVN wrappers) count
// as untouched. A tail-called wrapper's caller is attributed to the function containing the call to the wrapper.
// Every 300 presented frames the window is reported; with a port applied, a call from a function it does not
// cover is logged once per call site with its call chain.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const WINDOW: u64 = 300;
/// Unported functions listed per report.
const TOP: usize = 30;
/// A call attributed to a function farther than this from its start is not trusted.
const MAX_SPAN: usize = 0x10000;

static ON: AtomicBool = AtomicBool::new(false);

struct Meter {
    /// Function starts of main and their class (0 untouched, 1 port entry, 2 callee), both ascending by start.
    funcs: Vec<(u32, u8)>,
    port_applied: bool,
    window: Vec<AtomicU64>,
    total: Vec<AtomicU64>,
    first_frame: Vec<AtomicU64>,
    direct: AtomicU64,
    outside: AtomicU64,
    via_engine: AtomicU64,
    unattributed: AtomicU64,
    unattributed_at: Mutex<HashMap<usize, u64>>,
    traps: AtomicU64,
    /// Calls by the source file of the entry (the NVN object family), game-attributed and all.
    families: Mutex<HashMap<&'static str, (u64, u64)>>,
    trapped: Mutex<HashSet<usize>>,
    last_frame: AtomicU64,
    next_report: AtomicU64,
}

static METER: OnceLock<Meter> = OnceLock::new();

pub(crate) fn enable(sites: &'static [(u32, u8)], starts: &[u8], port_applied: bool) {
    // The origin of a call is the guest return address a native trampoline leaves in x17; lifted code's calls arrive
    // from engine code and from the game alike with the same CPU state, so nothing is counted.
    if !cfg!(nx_native) {
        println!("[nvn-cov] the meter counts calls of natively running guest code only: off");
        return;
    }
    let mut funcs = Vec::new();
    let (mut at, mut d, mut shift) = (0u32, 0u32, 0);
    for &b in starts {
        d |= ((b & 0x7f) as u32) << shift;
        shift += 7;
        if b & 0x80 == 0 {
            at += d << 2;
            let class = sites.binary_search_by_key(&at, |s| s.0).map_or(0, |i| sites[i].1);
            funcs.push((at, class));
            (d, shift) = (0, 0);
        }
    }
    let (n, n_funcs) = (sites.len(), funcs.len());
    let zeros = || (0..n_funcs).map(|_| AtomicU64::new(0)).collect();
    let _ = METER.set(Meter {
        funcs,
        port_applied,
        window: zeros(),
        total: zeros(),
        first_frame: zeros(),
        direct: AtomicU64::new(0),
        outside: AtomicU64::new(0),
        via_engine: AtomicU64::new(0),
        unattributed: AtomicU64::new(0),
        unattributed_at: Mutex::new(HashMap::new()),
        traps: AtomicU64::new(0),
        families: Mutex::new(HashMap::new()),
        trapped: Mutex::new(HashSet::new()),
        last_frame: AtomicU64::new(0),
        next_report: AtomicU64::new(WINDOW),
    });
    ON.store(true, Relaxed);
    println!("[nvn-cov] meter on: {n_funcs} function starts, {n} with NVN sites, port applied: {port_applied}");
}

/// First statement of every NVN entry point.
#[inline(always)]
#[track_caller]
pub(crate) fn enter() {
    #[cfg(nx_native)]
    {
        // Read before anything can use them.
        let (lr, x30, fp) = (crate::guest_reg!(x17), crate::guest_reg!(x30), crate::guest_reg!(x29));
        if ON.load(Relaxed) {
            record(lr, x30, fp, std::panic::Location::caller().file());
        }
    }
}

#[cfg(nx_native)]
#[inline(never)]
fn record(lr: usize, x30: usize, fp: usize, file: &'static str) {
    let Some(m) = METER.get() else { return };
    let mut game = false;
    if !crate::guest::frames::in_hle_stubs(x30) {
        m.direct.fetch_add(1, Relaxed);
    } else if let Some(off) = crate::guest::frames::main_offset(lr) {
        let k = m.funcs.partition_point(|f| f.0 as usize <= off);
        if k == 0 || off - m.funcs[k - 1].0 as usize > MAX_SPAN {
            m.unattributed.fetch_add(1, Relaxed);
            *m.unattributed_at.lock().unwrap().entry(off).or_default() += 1;
        } else {
            let i = k - 1;
            game = true;
            m.window[i].fetch_add(1, Relaxed);
            m.total[i].fetch_add(1, Relaxed);
            if m.first_frame[i].load(Relaxed) == 0 {
                let _ = m.first_frame[i].compare_exchange(0, frame() + 1, Relaxed, Relaxed);
            }
            if m.port_applied && m.funcs[i].1 == 0 {
                trap(m, off, m.funcs[i].0, fp);
            }
        }
    } else if crate::gpu::report_guard::in_engine_text(lr) {
        m.via_engine.fetch_add(1, Relaxed);
    } else {
        m.outside.fetch_add(1, Relaxed);
    }
    {
        let mut f = m.families.lock().unwrap();
        let e = f.entry(file).or_default();
        e.0 += game as u64;
        e.1 += 1;
    }
    let (now, due) = (frame(), m.next_report.load(Relaxed));
    if now >= due && m.next_report.compare_exchange(due, now + WINDOW, Relaxed, Relaxed).is_ok() {
        report(m, now);
    }
}

fn frame() -> u64 {
    crate::gpu::backend().presented_frames()
}

#[cfg(nx_native)]
fn trap(m: &Meter, off: usize, func: u32, fp: usize) {
    if !m.trapped.lock().unwrap().insert(off) {
        return;
    }
    m.traps.fetch_add(1, Relaxed);
    let chain = unsafe { crate::guest::frames::chain_text(fp, 8) };
    println!("[nvn-trap] frame {}: NVN call from main+{off:#x} (function main+{func:#x}, not covered by the port) <- {chain}", frame());
}

fn report(m: &Meter, to: u64) {
    let from = m.last_frame.swap(to, Relaxed);
    let frames = (to - from).max(1) as f64;
    let mut classes = [(0usize, 0u64); 3];
    let mut fresh = 0;
    let mut rows = Vec::new();
    for (i, &(start, class)) in m.funcs.iter().enumerate() {
        let n = m.window[i].swap(0, Relaxed);
        if n == 0 {
            continue;
        }
        let c = &mut classes[class as usize];
        c.0 += 1;
        c.1 += n;
        if m.first_frame[i].load(Relaxed) > from {
            fresh += 1;
        }
        rows.push((n, start, m.first_frame[i].load(Relaxed) - 1, class));
    }
    let guest: u64 = classes.iter().map(|c| c.1).sum();
    let called: usize = classes.iter().map(|c| c.0).sum();
    let direct = m.direct.swap(0, Relaxed);
    let outside = m.outside.swap(0, Relaxed);
    let via_engine = m.via_engine.swap(0, Relaxed);
    let unattributed = m.unattributed.swap(0, Relaxed);
    println!(
        "[nvn-cov] frames {from}-{to}: {} NVN calls/frame (game {:.0}, engine through the game's pointers {:.0}, engine direct {:.0}, other modules {:.0}, unattributed {:.0}); \
         {called} functions called ({fresh} first seen in this window); traps so far {}",
        ((guest + direct + via_engine + outside + unattributed) as f64 / frames).round(),
        guest as f64 / frames,
        via_engine as f64 / frames,
        direct as f64 / frames,
        outside as f64 / frames,
        unattributed as f64 / frames,
        m.traps.load(Relaxed),
    );
    for (name, c) in ["untouched", "port entry", "called by port"].iter().zip(classes) {
        println!("[nvn-cov]   {name}: {} functions, {:.1} calls/frame", c.0, c.1 as f64 / frames);
    }
    let mut fam: Vec<_> = std::mem::take(&mut *m.families.lock().unwrap()).into_iter().collect();
    fam.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(b.1 .1.cmp(&a.1 .1)));
    let fam: Vec<String> = fam
        .iter()
        .map(|(file, (g, all))| {
            let name = file.rsplit('/').next().unwrap_or(file).trim_end_matches(".rs");
            format!("{name} {:.0}/{:.0}", *g as f64 / frames, *all as f64 / frames)
        })
        .collect();
    println!("[nvn-cov]   by family (game/all per frame): {}", fam.join(", "));
    let mut at: Vec<_> = std::mem::take(&mut *m.unattributed_at.lock().unwrap()).into_iter().collect();
    at.sort_by(|a, b| b.1.cmp(&a.1));
    for &(off, n) in at.iter().take(4) {
        println!("[nvn-cov]   unattributed main+{off:#x}: {:.1} calls/frame", n as f64 / frames);
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    for &(n, start, first, _) in rows.iter().filter(|r| r.3 == 0).take(TOP) {
        println!("[nvn-cov]   unported main+{start:#x}: {:.1} calls/frame (first seen frame {first})", n as f64 / frames);
    }
    if m.port_applied {
        for &(n, start, first, class) in rows.iter().filter(|r| r.3 != 0).take(TOP / 3) {
            println!("[nvn-cov]   covered main+{start:#x} (class {class}) still called by the game: {:.1} calls/frame (first seen frame {first})", n as f64 / frames);
        }
    }
}
