// HUD layouts at screen shapes other than 16:9, for games whose picture keeps its 16:9 size and is stretched to the
// screen (sead_projection_aspect.rs widens the views, not the layouts). Each layout's root pane is narrowed by 1 / F
// (F = screen aspect / 16:9; narrower than 16:9: made shorter by f instead), so the HUD keeps its proportions in a 16:9
// band in the middle of the screen; panes as large as their layout (fades, backgrounds drawn over the whole screen) are
// widened back by F, so they still fill it. The layout library calculates every layout once per frame
// (nn::ui2d::Layout::Calculate, and the same code in the game's layout class): a hook right after its prologue calls
// `calculate`, which writes the panes' scale and marks them for recalculation. A value the game or an animation wrote
// since becomes the new base. Panes a game's edge table names (EDGES: elements at the screen's sides, top or bottom)
// move outward by k * (F - 1) layout units (k = 960 keeps their distance to the side; narrower than 16:9, k * (1 / f -
// 1) up or down, k = 540), as TotK's tables do.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::profile::libs::nn_ui2d::layout::{self, Field, Pane};

/// Where one version's code is (offsets in main): the layout calculations right after their prologue
/// (`ldr x8, [x0, #0x18]`), the library's (CODE_LIBRARY) and the game's layout class's (CODE_GAME).
pub struct Sites {
    pub library: usize,
    pub game: usize,
}

const CODE_LIBRARY: [u32; 9] = [
    0xf940_0c08, // ldr x8, [x0, #0x18]
    0xb400_0008, // cbz x8, <return>
    0xaa00_03f5, // mov x21, x0
    0x2a02_03f4, // mov w20, w2
    0x3900_a3ff, // strb wzr, [sp, #0x28]
    0x9100_03e0, // mov x0, sp
    0xaa15_03e2, // mov x2, x21
    0xf900_03ff, // str xzr, [sp]
    0xaa01_03f3, // mov x19, x1
];
const CODE_GAME: [u32; 7] = [
    0xf940_0c08, // ldr x8, [x0, #0x18]
    0xb400_0008, // cbz x8, <return>
    0xaa00_03f4, // mov x20, x0
    0x2a02_03f5, // mov w21, w2
    0x9100_23e0, // add x0, sp, #8
    0xaa14_03e2, // mov x2, x20
    0xaa01_03f3, // mov x19, x1
];

/// A layout's panes this adjusts: its root pane (narrowed) and those as large as the layout (widened back).
struct Layout {
    name_ptr: usize,
    root: Pane,
    narrowed: [Field; 2],
    filling: Vec<(Pane, [Field; 2])>,
    /// Panes moved to the edges: the pane, its x or y translation, k, whether y.
    edges: Vec<(Pane, Field, f32, bool)>,
}

/// A game's edge elements: (layout, pane, k) moved sideways (x) or up and down (y, narrower than 16:9).
pub struct Edges {
    pub x: &'static [(&'static str, &'static str, f32)],
    pub y: &'static [(&'static str, &'static str, f32)],
}

pub static EDGES: crate::profile::given::Given<Edges> = crate::profile::given::Given::new();

static LAYOUTS: Mutex<Option<HashMap<usize, Layout>>> = Mutex::new(None);

/// The code to put at each layout calculation (`Sites::library`, then `Sites::game`), None where the call of the hook
/// goes: the arguments into the callee-saved registers the prologue freed, the call (x0, x1) -> (its root pane, x1),
/// then the game's check of the root (cbz x0 now, moved) and the rest of the code it displaced.
#[cfg(nx_runtime)]
pub unsafe fn plan(base: usize, s: &Sites) -> Result<[(usize, Vec<Option<u32>>); 2], String> {
    let words = |at: usize, n: usize| (0..n).map(|k| std::ptr::read((base + at + 4 * k) as *const u32)).collect::<Vec<u32>>();
    // Compared without the cbz's offset.
    let same = |w: &[u32], e: &[u32]| w.iter().zip(e).all(|(w, e)| if e & 0x7e00_0000 == 0x3400_0000 { w & 0xff00_001f == e & 0xff00_001f } else { w == e });
    let (a, b) = (words(s.library, CODE_LIBRARY.len()), words(s.game, CODE_GAME.len()));
    if !same(&a, &CODE_LIBRARY) || !same(&b, &CODE_GAME) {
        return Err(format!("unexpected layout code at main+{:#x} / main+{:#x}", s.library, s.game));
    }
    let cbz_x0 = |w: u32, at: usize| {
        let (from, to) = (base + at + 4, base + at + 16);
        let off = (((w >> 5) & 0x7ffff) << 13) as i32 >> 13;
        let d = (from as i64 + off as i64 * 4 - to as i64) / 4;
        (d.abs() < 1 << 18).then(|| w & 0xff00_0000 | ((d as u32 & 0x7ffff) << 5)).ok_or_else(|| format!("main+{at:#x}: cbz out of range"))
    };
    Ok([
        (s.library, vec![Some(a[2]), Some(a[3]), Some(a[8]), None, Some(cbz_x0(a[1], s.library)?), Some(a[4]), Some(a[5]), Some(a[6]), Some(a[7])]),
        (s.game, vec![Some(b[2]), Some(b[3]), Some(b[6]), None, Some(cbz_x0(b[1], s.game)?), Some(b[4]), Some(b[5])]),
    ])
}

/// Installs the hooks (both or none). They keep the game's layouts until an aspect is set.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, s: &Sites) {
    let plans = match plan(base, s) {
        Ok(p) => p,
        Err(e) => return println!("[!] HUD: {e}; layouts stay 16:9"),
    };
    let mut writes = Vec::new();
    for (at, code) in &plans {
        let tramp = mem_space.make_hle_trampoline(crate::hle!(calculated(_, _))) as usize;
        let call = base + at + 12;
        let d = tramp as i64 - call as i64;
        if d.abs() >= 1 << 27 {
            return println!("[!] HUD: main+{at:#x} out of branch range; layouts stay 16:9");
        }
        let code: Vec<u32> = code.iter().map(|w| w.unwrap_or(0x9400_0000 | ((d >> 2) as u32 & 0x03ff_ffff))).collect();
        writes.push((base + at, code));
    }
    for (site, code) in writes {
        for (i, w) in code.iter().enumerate() {
            std::ptr::write((site + 4 * i) as *mut u32, *w);
        }
        crate::platform::os::flush_icache(site, 4 * code.len());
    }
    println!("[+] HUD: layouts follow the screen's shape");
}

/// A layout calculation's start: its panes adjusted. Returns its root pane (the game's code checks it next) and the
/// calculation's second argument (x1, which the code passes on after the call).
#[cfg(nx_runtime)]
unsafe extern "C" fn calculated(layout: usize, arg: u64) -> crate::guest::exec::hle_abi::U64Pair {
    calculate(layout);
    let root = layout::Layout(layout).root().map_or(0, |p| p.0);
    crate::guest::exec::hle_abi::U64Pair(root as u64, arg)
}

/// Adjusts `layout`'s panes to the screen's shape (the game's own values while it is 16:9).
fn calculate(layout: usize) {
    let f = crate::profile::libs::sead::gfx::projection_aspect::rendered_aspect().map_or(1.0, |a| (a * 9.0 / 16.0) as f32);
    let ui = layout::Layout(layout);
    let (Some(root), Some(name_ptr), Some(size)) = (ui.root(), ui.name_ptr(), ui.size()) else { return };
    if root.0 == 0 {
        return;
    }
    // SAFETY: the game's layout and its panes, on the thread that calculates it.
    unsafe {
        // Only layouts of the picture's own 16:9 shape are shown over it; others are drawn into textures of their own
        // (a capture's frame, a sign's text) and keep theirs.
        let [w, h] = *size;
        if h <= 0.0 || (w * 9.0 - h * 16.0).abs() > 0.5 {
            return;
        }
        let mut layouts = LAYOUTS.lock().unwrap();
        let layouts = layouts.get_or_insert_with(HashMap::new);
        let stale = layouts.get(&layout).is_none_or(|l| (l.name_ptr, l.root) != (name_ptr, root));
        if stale {
            let Some(rs) = root.scale() else { return };
            let mut filling = Vec::new();
            let mut todo = root.children();
            while let Some(p) = todo.pop() {
                if let (Some(ps), Some(sc)) = (p.size(), p.scale()) {
                    let (pw, ph) = (*(ps[0] as *const f32), *(ps[1] as *const f32));
                    if pw >= w && ph >= h {
                        filling.push((p, [Field::new(sc[0]), Field::new(sc[1])]));
                        continue;
                    }
                }
                todo.extend(p.children());
            }
            let mut edges = Vec::new();
            if let Some(e) = EDGES.get() {
                let name = ui.name().to_vec();
                for (table, is_y) in [(e.x, false), (e.y, true)] {
                    for &(_, pane, k) in table.iter().filter(|t| t.0.as_bytes() == name.as_slice()) {
                        let Some(p) = root.find(pane.as_bytes()) else { continue };
                        let Some(t) = p.translate() else { continue };
                        edges.push((p, Field::new(t[is_y as usize]), k, is_y));
                    }
                }
            }
            layouts.insert(layout, Layout { name_ptr, root, narrowed: [Field::new(rs[0]), Field::new(rs[1])], filling, edges });
        }
        let l = layouts.get_mut(&layout).unwrap();
        // Wider than 16:9: x by F; narrower: y by f (each factor 1 for the other shape).
        let (fx, fy) = if f >= 1.0 { (f, 1.0) } else { (1.0, f) };
        if l.narrowed[0].set(|v| v / fx) | l.narrowed[1].set(|v| v * fy) {
            root.mark_dirty();
        }
        for (p, s) in &mut l.filling {
            if s[0].set(|v| v * fx) | s[1].set(|v| v / fy) {
                p.mark_dirty();
            }
        }
        for (p, t, k, is_y) in &mut l.edges {
            let d = if *is_y { *k * (1.0 / fy - 1.0) } else { *k * (fx - 1.0) };
            if t.set(|v| v + d) {
                p.mark_dirty();
            }
        }
    }
}
