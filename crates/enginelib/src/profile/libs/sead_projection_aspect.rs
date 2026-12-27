// Screen shapes other than 16:9 in games whose views are sead projections (Breath of the Wild 1.0.0 / 1.5.0 / 1.9.0,
// Splatoon 3 1.0.0: each gives its `Sites`).
//
// The game's views are sead projections, each made into a matrix by sead::Projection::updateMatrixImpl when its dirty
// flag (+8) is set; every getter of the matrix, of the device matrix and of a point's projection goes through it. With
// an aspect set (`set_aspect`: the launch shape, then the window's as it is resized), the hook there gives every 16:9
// view the screen's shape before its matrix is made, in the projection itself, so the game's own uses of it (the
// shadow cascades are fitted to the world camera's view, a screen point turned back into a camera ray) see the view
// that is drawn:
// - perspective projections take the screen's aspect; narrower than 16:9 tan(fovy / 2) is scaled by 16:9 / aspect,
//   and fovy, sin and cos follow it, so the horizontal view is kept and more is seen vertically (Vert+, as TotK). Their
//   offset (a view moved by a fraction of its width, the inventory's Link drawn to the right) is scaled to stay the
//   same distance in the 16:9 part.
// - frustum projections (some of the HUD's layers) are widened about their centre (narrower: made taller).
// The picture keeps its size and is stretched to the screen (config::display_aspect), so the world shows more to the
// sides, and the HUD's layers, 16:9 views too, keep the HUD's 16:9 layout in the middle.
// What the game set is kept per projection along with what was written, so a projection is not widened twice, the next
// change of shape starts from the game's values, and a value the game sets again is taken as new. set_aspect marks the
// projections it changed dirty, so those the game no longer updates follow too.
//
// Found by Savage Wind (MIT; tools/patches.py, runtime/nvn/output_scale.c: the projections' update, matrix and offset,
// the world camera's widened values written back for its shadows, #103, and its field of view in play only with fovy,
// sine and cosine written too, #162; runtime/hle/framepace.c: the event manager's active event), and checked here
// against the code. Savage Wind takes the world camera to be a projection whose far plane is over 10000; here it is
// the game's own object instead.
//
// The field of view (set_field_of_view, settings botw.enhancements.field_of_view: 70 to 150% of the game's) scales the world
// camera's in play, in the same hook: its fovy and the sine, cosine and tangent of its half are written into that
// projection before the aspect is applied, so the game's copies of it (getFovy / setFovy) and the shadow cascades
// fitted to it see the view drawn. The world camera's projection is the game's own object, not a guess from its
// values: a singleton the game creates once (Sites::world_cameras: the global holding it) keeps a view per screen,
// the first at +0x28, each with its camera's handle (+0xd0) and a PerspectiveProjection at +0x10 that the game sets
// every frame from that camera's fovy (+0x74), near and far (+0x6c / +0x70) and the screen layer's viewport (1.9.0
// main+0x10eda5c, 1.0.0 main+0x10dfd2c); the first view's projection is the world's. During an event (a cutscene, a
// talk, an item fanfare: ksys::evt::Manager's active event, read as its hasActiveEvent does, 1.9.0 main+0x110df98,
// 1.0.0 main+0xc363c8) the game's own value is kept. The factor in use is chosen at each update of the projection,
// which the game makes every frame, so it switches in the frame the event starts or ends.
//
// The hook rewrites instructions in place and calls an HLE function, so it applies natively and to the image that is
// lifted. It is installed for the versions with Sites (1.0.0, 1.5.0, 1.9.0) and keeps the game's own behaviour until
// an aspect or a field of view other than 100% is set.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::profile::readable;

/// Where one version's code is (offsets in main).
pub struct Sites {
    /// Every check of a projection's dirty flag before its matrix is made (Update). 1.9.0 has one, in
    /// sead::Projection::updateMatrixImpl; 1.5.0 inlines it into the three functions that read the matrix.
    pub updates: &'static [Update],
    /// sead::PerspectiveProjection's vtable, and its matrix function (the vtable's entry +0x58).
    pub perspective: (usize, usize),
    /// sead::FrustumProjection's vtable and matrix function.
    pub frustum: (usize, usize),
    /// The global holding the singleton of the screens' views (the world camera's projection at +0x38); None: the field
    /// of view stays the game's.
    pub world_cameras: Option<usize>,
    /// The global holding ksys::evt::Manager (its active event at +0x1d2b8); None: the field of view stays the game's.
    pub event_manager: Option<usize>,
    /// Calls of the perspective matrix function (`bl`) on a projection the game builds for the moment, without its
    /// dirty check: the view's own field of view with the aspect of the target it is drawn into, written straight into
    /// a view's matrices. Each takes the screen's shape on the way (direct_update).
    pub direct: &'static [usize],
    /// The dirty check is inlined wherever a matrix is read (too many places to patch), each calling the matrix function
    /// through the vtable: the vtables' matrix entries take the screen's shape on the way instead.
    pub matrix_entries: bool,
    /// Where the game writes a view's aspect from the shape of what it draws into (the camera update): see ScreenView.
    pub screen_views: &'static [ScreenView],
}

/// A store of a projection's aspect (`str sN, [xM, #off]`, the camera in x19, the projection at x19 + 0x220) that the
/// hook follows with a call telling which kind of view it is: `screen` when the aspect comes from the screen layer's
/// rect (the camera's Main view, which the display's resize reshapes by a factor), else the view draws into a target of
/// its own shape.
pub struct ScreenView {
    pub at: usize,
    pub expected: u32,
    pub screen: bool,
}

/// One dirty-flag check: the code the game has at `at` (the flag's `ldrb w8, [xN, #8]`, the moves around it, `cbz w8,
/// <clean>`) and what replaces it: the same moves, `bl <projection_update>` (word `call`, x0 = the projection) and
/// `cbz w0, <clean>` in the same place, so the branch's offset stays.
pub struct Update {
    pub at: usize,
    pub expected: &'static [u32],
    pub code: &'static [u32],
    pub call: usize,
}

const SIXTEEN_NINTHS: f32 = 16.0 / 9.0;
/// The narrowest shape (9:21).
const NARROWEST: f32 = 9.0 / 21.0;

// sead::Projection: the matrix's dirty flag +8. PerspectiveProjection: fovy +0xa0, sin / cos / tan of fovy / 2
// +0xa4 / +0xa8 / +0xac, aspect +0xb0, offset +0xb4 / +0xb8 (fractions of the view's width and height).
// FrustumProjection: top +0xa0, bottom +0xa4, left +0xa8, right +0xac.
const PROJ_DIRTY: usize = 8;
const PROJ_FIELDS: usize = 0xa0;
const PERSPECTIVE_FIELDS: usize = 7;
const FRUSTUM_FIELDS: usize = 4;
/// The screens' views: the first view (+0x28)'s PerspectiveProjection (+0x10).
const WORLD_PROJECTION: usize = 0x38;
/// ksys::evt::Manager: the event running now (null: none).
const ACTIVE_EVENT: usize = 0x1d2b8;

/// The field of view's range, percent of the game's (Savage Wind's Video > Field of view).
pub const FIELD_OF_VIEW: std::ops::RangeInclusive<u32> = 70..=150;
/// The field of view in play, percent of the game's (100: the game's own).
static FOV: AtomicU32 = AtomicU32::new(100);
/// The two globals (absolute; 0: this version has none), once installed.
static WORLD_CAMERAS: AtomicUsize = AtomicUsize::new(0);
static EVENT_MANAGER: AtomicUsize = AtomicUsize::new(0);
/// Whether the world camera's last update was in an event (for the log).
static IN_EVENT: AtomicBool = AtomicBool::new(false);

/// The aspect the game renders at (f32 bits); 0 until one is set: the hook then keeps the game's own views.
static ASPECT: AtomicU32 = AtomicU32::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Whether the hook is in (installed with the version's hooks, before the window opens).
pub fn installed() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}
/// The two vtables (absolute), once installed.
static PERSPECTIVE_VT: AtomicUsize = AtomicUsize::new(0);
static FRUSTUM_VT: AtomicUsize = AtomicUsize::new(0);

/// A projection the hook changed: its vtable, the values the game set and those written over them.
struct Changed {
    vtable: usize,
    set: [u32; PERSPECTIVE_FIELDS],
    wrote: [u32; PERSPECTIVE_FIELDS],
}

static CHANGED: Mutex<Option<HashMap<usize, Changed>>> = Mutex::new(None);
/// Whether CHANGED holds any projection (the hook's quick way out while the game keeps its own shape).
static ANY_CHANGED: AtomicBool = AtomicBool::new(false);

/// The aspect the game renders at, once one is set.
pub fn rendered_aspect() -> Option<f64> {
    let bits = ASPECT.load(Ordering::Relaxed);
    (bits != 0).then(|| f32::from_bits(bits) as f64)
}

/// Changes the aspect the game renders at: the projections it changed are marked dirty and take it at their next
/// update. No-op if not installed.
pub fn set_aspect(aspect: f64) {
    if !INSTALLED.load(Ordering::Relaxed) {
        return;
    }
    let a = (aspect as f32).max(NARROWEST);
    // The game's own shape: no aspect, so that every view gets the game's values back.
    let bits = if a == SIXTEEN_NINTHS { 0 } else { a.to_bits() };
    if ASPECT.swap(bits, Ordering::Relaxed) == bits {
        return;
    }
    let mut changed = CHANGED.lock().unwrap();
    if let Some(map) = changed.as_mut() {
        map.retain(|&p, c| unsafe {
            let live = readable(p, PROJ_FIELDS + 4 * PERSPECTIVE_FIELDS) && *(p as *const usize) == c.vtable;
            if live {
                *((p + PROJ_DIRTY) as *mut u8) = 1;
            }
            live
        });
    }
}

/// The field of view in play, percent of the game's.
pub fn field_of_view() -> u32 {
    FOV.load(Ordering::Relaxed)
}

/// Whether this version's field of view can be changed (the hook is installed and both globals are known).
pub fn has_field_of_view() -> bool {
    INSTALLED.load(Ordering::Relaxed) && WORLD_CAMERAS.load(Ordering::Relaxed) != 0 && EVENT_MANAGER.load(Ordering::Relaxed) != 0
}

/// Changes the field of view in play (percent of the game's, kept in FIELD_OF_VIEW); the world camera's projection
/// takes it at its next update.
pub fn set_field_of_view(percent: u32) {
    if !has_field_of_view() {
        return;
    }
    let percent = percent.clamp(*FIELD_OF_VIEW.start(), *FIELD_OF_VIEW.end());
    if FOV.swap(percent, Ordering::Relaxed) == percent {
        return;
    }
    if let Some(p) = unsafe { world_projection() } {
        // (also when the game does not set it again now: paused)
        unsafe { *((p + PROJ_DIRTY) as *mut u8) = 1 };
    }
}

/// The world camera's projection, once the game has made it.
unsafe fn world_projection() -> Option<usize> {
    let g = WORLD_CAMERAS.load(Ordering::Relaxed);
    if g == 0 {
        return None;
    }
    let cams = *(g as *const usize);
    let p = cams.checked_add(WORLD_PROJECTION).filter(|_| cams != 0)?;
    (readable(p, PROJ_FIELDS + 4 * PERSPECTIVE_FIELDS) && *(p as *const usize) == PERSPECTIVE_VT.load(Ordering::Relaxed)).then_some(p)
}

/// Whether `p`, a projection being updated, is the world camera's.
unsafe fn is_world_projection(p: usize) -> bool {
    let g = WORLD_CAMERAS.load(Ordering::Relaxed);
    g != 0 && {
        let cams = *(g as *const usize);
        cams != 0 && cams.wrapping_add(WORLD_PROJECTION) == p
    }
}

/// An event is running (ksys::evt::Manager::hasActiveEvent).
unsafe fn in_event() -> bool {
    let g = EVENT_MANAGER.load(Ordering::Relaxed);
    if g == 0 {
        return true;
    }
    let m = *(g as *const usize);
    m != 0 && readable(m + ACTIVE_EVENT, 8) && *((m + ACTIVE_EVENT) as *const usize) != 0
}

/// A perspective projection's values with its fovy scaled by `percent` / 100 (fovy, then the sine, cosine and tangent
/// of its half, as setFovy makes them), or None if they stay (100%, or a view that would reach 180 degrees).
fn scaled_fovy(game: &[u32; PERSPECTIVE_FIELDS], percent: u32) -> Option<[u32; PERSPECTIVE_FIELDS]> {
    if percent == 100 {
        return None;
    }
    let fovy = f32::from_bits(game[0]) * percent as f32 / 100.0;
    if !(fovy > 0.0 && fovy < std::f32::consts::PI) {
        return None;
    }
    let half = fovy / 2.0;
    let mut out = *game;
    out[0] = fovy.to_bits();
    out[1] = half.sin().to_bits();
    out[2] = half.cos().to_bits();
    out[3] = half.tan().to_bits();
    Some(out)
}

/// The perspective projections whose aspect the game last wrote from the screen layer's shape (the display's resize
/// multiplies that shape by a factor: the view is the screen's, whatever its shape).
static SCREEN_VIEWS: Mutex<Option<std::collections::HashSet<usize>>> = Mutex::new(None);

/// A camera wrote its projection's aspect (ScreenView): remembers whether it is the screen's view.
pub unsafe extern "C" fn aspect_written(projection: usize, screen: u64) {
    // A fresh value of the game's own: what was written over the last one is no longer there to be multiplied.
    if let Some(map) = CHANGED.lock().unwrap().as_mut() {
        map.remove(&projection);
        ANY_CHANGED.store(!map.is_empty(), Ordering::Relaxed);
    }
    let mut set = SCREEN_VIEWS.lock().unwrap();
    let set = set.get_or_insert_with(Default::default);
    if screen != 0 {
        set.insert(projection);
    } else {
        set.remove(&projection);
    }
}

fn is_screen_view(p: usize) -> bool {
    SCREEN_VIEWS.lock().unwrap().as_ref().is_some_and(|s| s.contains(&p))
}

/// The shape of the game's 16:9 views as the game computes it: 16 / 9 in float.
fn is_sixteen_ninths(v: f32) -> bool {
    v == SIXTEEN_NINTHS
}

/// What a projection of `n` fields with the game's values `game` becomes at the screen's aspect `a`, or None if it keeps
/// them (not 16:9, or the screen is 16:9).
///
/// A `screen` view (perspective only) is the screen's whatever its own shape: the game's reshape of the display makes it
/// 16:9 times a factor, and it takes the screen's shape times that factor.
fn widened(perspective: bool, game: &[u32; PERSPECTIVE_FIELDS], a: f32, screen: bool) -> Option<[u32; PERSPECTIVE_FIELDS]> {
    let f = |k: usize| f32::from_bits(game[k]);
    let mut out = *game;
    if perspective {
        let own = f(4);
        if !(screen || is_sixteen_ninths(own)) || a == SIXTEEN_NINTHS {
            return None;
        }
        let s = a / SIXTEEN_NINTHS;
        out[4] = (own * s).to_bits();
        if s > 1.0 {
            out[5] = (f(5) / s).to_bits();
        } else {
            // Vert+: the horizontal view kept.
            let tan = f(3) / s;
            let cos = 1.0 / (1.0 + tan * tan).sqrt();
            out[0] = (2.0 * tan.atan()).to_bits();
            out[1] = (tan * cos).to_bits();
            out[2] = cos.to_bits();
            out[3] = tan.to_bits();
            out[6] = (f(6) * s).to_bits();
        }
    } else {
        let (top, bottom, left, right) = (f(0), f(1), f(2), f(3));
        if top == bottom || !is_sixteen_ninths((right - left) / (top - bottom)) {
            return None;
        }
        let s = a / SIXTEEN_NINTHS;
        if s > 1.0 {
            let c = (left + right) / 2.0;
            out[2] = (c + (left - c) * s).to_bits();
            out[3] = (c + (right - c) * s).to_bits();
        } else {
            let c = (top + bottom) / 2.0;
            out[0] = (c + (top - c) / s).to_bits();
            out[1] = (c + (bottom - c) / s).to_bits();
        }
    }
    Some(out)
}

/// Whether the game's own writes of a view's aspect are seen (Sites::screen_views): each drops what is kept of the
/// projection (aspect_written).
static ASPECT_WRITES_KNOWN: AtomicBool = AtomicBool::new(false);

/// The game's values of a changed projection of `n` fields that now holds `cur`: those kept for what still is as it was
/// written, the game's new ones for the rest. An aspect other than the one written is a new one too, unless the game's
/// own writes of it are seen (`writes_known`): then it is the one written, multiplied by the layer's reshape
/// (agl::lyr::Layer::calc_, main+0x36191e8 in Splatoon 3 1.0.0), and the game's is its kept one multiplied the same.
fn game_values(c: &Changed, cur: &[u32; PERSPECTIVE_FIELDS], n: usize, writes_known: bool) -> [u32; PERSPECTIVE_FIELDS] {
    if writes_known && n == PERSPECTIVE_FIELDS && cur[4] != c.wrote[4] && (0..n).all(|k| k == 4 || c.wrote[k] == cur[k]) {
        let k = f32::from_bits(cur[4]) / f32::from_bits(c.wrote[4]);
        let mut g = c.set;
        g[4] = (f32::from_bits(c.set[4]) * k).to_bits();
        return g;
    }
    let mut g = *cur;
    for k in 0..n {
        if cur[k] == c.wrote[k] {
            g[k] = c.set[k];
        }
    }
    g
}

/// sead::Projection::updateMatrixImpl's check of the dirty flag (x0 = the projection): a dirty 16:9 view takes the
/// screen's shape before its matrix is made. Returns the flag.
pub unsafe extern "C" fn projection_update(p: usize) -> u64 {
    let dirty = *((p + PROJ_DIRTY) as *const u8);
    let a = ASPECT.load(Ordering::Relaxed);
    let fov = FOV.load(Ordering::Relaxed);
    if dirty == 0 || (a == 0 && fov == 100 && !ANY_CHANGED.load(Ordering::Relaxed)) {
        return dirty as u64;
    }
    let vt = *(p as *const usize);
    let n = if vt == PERSPECTIVE_VT.load(Ordering::Relaxed) {
        PERSPECTIVE_FIELDS
    } else if vt == FRUSTUM_VT.load(Ordering::Relaxed) {
        FRUSTUM_FIELDS
    } else {
        return dirty as u64;
    };
    let fields = (p + PROJ_FIELDS) as *mut u32;
    let mut cur = [0u32; PERSPECTIVE_FIELDS];
    for (k, c) in cur.iter_mut().enumerate().take(n) {
        *c = *fields.add(k);
    }
    let mut changed = CHANGED.lock().unwrap();
    let map = changed.get_or_insert_with(HashMap::new);
    // The game's values: those kept when the projection still holds what was written, else its own.
    let game = match map.get(&p) {
        Some(c) if c.vtable == vt => game_values(c, &cur, n, ASPECT_WRITES_KNOWN.load(Ordering::Relaxed)),
        _ => cur,
    };
    // The field of view first (the world camera in play), then the screen's shape.
    let mut want = game;
    if n == PERSPECTIVE_FIELDS && fov != 100 && is_world_projection(p) {
        let event = in_event();
        if IN_EVENT.swap(event, Ordering::Relaxed) != event {
            println!("[+] Aspect: {}", if event { "an event: the game's field of view" } else { "in play: the field of view set" });
        }
        if !event {
            want = scaled_fovy(&game, fov).unwrap_or(game);
        }
    }
    if a != 0 {
        want = widened(n == PERSPECTIVE_FIELDS, &want, f32::from_bits(a), n == PERSPECTIVE_FIELDS && is_screen_view(p)).unwrap_or(want);
    }
    let out = (want != game).then_some(want);
    let write = out.unwrap_or(game);
    if write != cur {
        for (k, w) in write.iter().enumerate().take(n) {
            *fields.add(k) = *w;
        }
    }
    match out {
        Some(wrote) => {
            map.insert(p, Changed { vtable: vt, set: game, wrote });
        }
        None => {
            map.remove(&p);
        }
    }
    ANY_CHANGED.store(!map.is_empty(), Ordering::Relaxed);
    dirty as u64
}


/// A perspective projection made into a matrix without the dirty check (Sites::direct; x0 the projection, x1 where the
/// matrix goes): a 16:9 one takes the screen's shape first, as projection_update gives it, then the game's matrix
/// function runs on it.
pub unsafe extern "C" fn direct_update(p: usize, out: usize) {
    let a = ASPECT.load(Ordering::Relaxed);
    if a != 0 && *(p as *const usize) == PERSPECTIVE_VT.load(Ordering::Relaxed) {
        let fields = (p + PROJ_FIELDS) as *mut u32;
        let mut game = [0u32; PERSPECTIVE_FIELDS];
        for (k, g) in game.iter_mut().enumerate() {
            *g = *fields.add(k);
        }
        let w = widened(true, &game, f32::from_bits(a), false);
        if let Some(want) = w {
            for (k, w) in want.iter().enumerate() {
                *fields.add(k) = *w;
            }
        }
    }
    crate::guest::call(PERSPECTIVE_MATRIX.load(Ordering::Relaxed), &[p as u64, out as u64]);
}

/// The perspective matrix function (main + Sites::perspective.1), and the frustum's.
static PERSPECTIVE_MATRIX: AtomicUsize = AtomicUsize::new(0);
static FRUSTUM_MATRIX: AtomicUsize = AtomicUsize::new(0);

/// The perspective projection's matrix entry (Sites::matrix_entries; x0 the projection, x1 where the matrix goes),
/// reached from a dirty check: the projection takes the screen's shape as projection_update gives it, then the game's
/// matrix function runs.
pub unsafe extern "C" fn perspective_matrix(p: usize, out: usize) {
    projection_update(p);
    crate::guest::call(PERSPECTIVE_MATRIX.load(Ordering::Relaxed), &[p as u64, out as u64]);
}

/// The frustum projection's, the same.
pub unsafe extern "C" fn frustum_matrix(p: usize, out: usize) {
    projection_update(p);
    crate::guest::call(FRUSTUM_MATRIX.load(Ordering::Relaxed), &[p as u64, out as u64]);
}

/// Replaces the store at the site by a block that calls aspect_written with the camera's projection (every register
/// kept), then runs the store.
#[cfg(nx_runtime)]
unsafe fn install_screen_view(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, v: &ScreenView) -> Result<(), &'static str> {
    let site = (base + v.at) as *mut u32;
    if std::ptr::read(site) != v.expected {
        return Err("unexpected code");
    }
    let tramp = mem_space.make_hle_trampoline(crate::hle!(aspect_written(_, _))) as usize;
    let block = mem_space.make_code_block(40) as *mut u32;
    let b = |from: usize, to: usize, link: bool| -> Result<u32, &'static str> {
        let d = to as i64 - from as i64;
        (d.abs() < 1 << 27).then(|| (if link { 0x9400_0000 } else { 0x1400_0000 }) | ((d >> 2) as u32 & 0x03ff_ffff)).ok_or("out of branch range")
    };
    let code: [u32; 37] = [
        0xd105_03ff, // sub sp, sp, #0x140
        0xa900_07e0, 0xa901_0fe2, 0xa902_17e4, 0xa903_1fe6, 0xa904_27e8, 0xa905_2fea, 0xa906_37ec, 0xa907_3fee, 0xa908_47f0, // stp x0..x17
        0xd53b_4209, // mrs x9, nzcv
        0xa909_27fe, // stp x30, x9, [sp, #0x90]
        0xad05_07e0, 0xad06_0fe2, 0xad07_17e4, 0xad08_1fe6, // stp q0..q7
        0x9108_8260, // add x0, x19, #0x220
        0xd280_0001 | (v.screen as u32) << 5, // mov x1, #screen
        b(block as usize + 18 * 4, tramp, true)?, // bl aspect_written
        0xad48_1fe6, 0xad47_17e4, 0xad46_0fe2, 0xad45_07e0, // ldp q6..q0
        0xa949_27fe, // ldp x30, x9
        0xd51b_4209, // msr nzcv, x9
        0xa948_47f0, 0xa947_3fee, 0xa946_37ec, 0xa945_2fea, 0xa944_27e8, 0xa943_1fe6, 0xa942_17e4, 0xa941_0fe2, 0xa940_07e0, // ldp x16..x0
        0x9105_03ff, // add sp, sp, #0x140
        v.expected, // the store
        b(block as usize + 36 * 4, site as usize + 4, false)?,
    ];
    let to_block = b(site as usize, block as usize, false)?;
    for (k, c) in code.iter().enumerate() {
        std::ptr::write(block.add(k), *c);
    }
    std::ptr::write(site, to_block);
    crate::platform::os::flush_icache(block as usize, 40 * 4);
    crate::platform::os::flush_icache(site as usize, 4);
    Ok(())
}

/// Installs the hook and, with the dynamic aspect ratio setting on, starts at the launch aspect (--launch-aspect, else
/// 16:9). With it off the game keeps its own shape until set_aspect is called.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, s: &Sites) {
    let vt_ok = |(vt, matrix): (usize, usize)| *((base + vt + 0x58) as *const usize) == base + matrix;
    if !vt_ok(s.perspective) || !vt_ok(s.frustum) {
        return println!("[!] Aspect: unexpected projection vtables; the picture stays 16:9");
    }
    for u in s.updates {
        let hle = crate::hle!(projection_update(_));
        if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, u.at, u.expected, u.code.to_vec(), u.call, hle) {
            return println!("[!] Aspect: main+{:#x}: {e}; the picture stays 16:9", u.at);
        }
    }
    PERSPECTIVE_MATRIX.store(base + s.perspective.1, Ordering::Relaxed);
    FRUSTUM_MATRIX.store(base + s.frustum.1, Ordering::Relaxed);
    if s.matrix_entries {
        for ((vt, matrix), hle) in [(s.perspective, crate::hle!(perspective_matrix(_, _))), (s.frustum, crate::hle!(frustum_matrix(_, _)))] {
            match crate::guest::hook::Override::new(base, mem_space, vt + 0x58, matrix, hle) {
                Ok(o) => o.set(true),
                Err(e) => return println!("[!] Aspect: main+{:#x}: {e}; the picture stays 16:9", vt + 0x58),
            }
        }
    }
    for v in s.screen_views {
        if let Err(e) = install_screen_view(base, mem_space, v) {
            return println!("[!] Aspect: main+{:#x}: {e}; the picture stays 16:9", v.at);
        }
    }
    ASPECT_WRITES_KNOWN.store(!s.screen_views.is_empty(), Ordering::Relaxed);
    for &at in s.direct {
        let bl = 0x9400_0000 | (((base + s.perspective.1) as i64 - (base + at) as i64) >> 2) as u32 & 0x03ff_ffff;
        let hle = crate::hle!(direct_update(_, _));
        if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, at, &[bl], vec![0x9400_0000], 0, hle) {
            return println!("[!] Aspect: main+{at:#x}: {e}; the picture stays 16:9");
        }
    }
    PERSPECTIVE_VT.store(base + s.perspective.0, Ordering::Relaxed);
    FRUSTUM_VT.store(base + s.frustum.0, Ordering::Relaxed);
    WORLD_CAMERAS.store(s.world_cameras.map_or(0, |g| base + g), Ordering::Relaxed);
    EVENT_MANAGER.store(s.event_manager.map_or(0, |g| base + g), Ordering::Relaxed);
    INSTALLED.store(true, Ordering::Relaxed);
    let settings = crate::settings::get();
    if has_field_of_view() {
        set_field_of_view(settings.botw.enhancements.field_of_view);
        if field_of_view() != 100 {
            println!("[+] Aspect: the world camera's field of view in play is {}% of the game's", field_of_view());
        }
    } else if settings.botw.enhancements.field_of_view != 100 {
        println!("[!] Aspect: no field of view setting for this version; the game's is kept");
    }
    if settings.totk.enhancements.dynamic_aspect_ratio {
        let a = settings.display.launch_aspect;
        set_aspect(a.map_or(16.0 / 9.0, |a| a.ratio()));
        match a {
            Some(a) => println!("[+] Aspect: the game renders at the screen's shape, starting at {a}"),
            None => println!("[+] Aspect: the game renders at the screen's shape"),
        }
    } else {
        println!("[+] Aspect: hook installed; the game keeps its 16:9 shape (the dynamic aspect ratio setting is off)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 21.0 / 9.0;

    fn perspective(fovy: f32, aspect: f32) -> [u32; PERSPECTIVE_FIELDS] {
        let half = fovy / 2.0;
        [fovy, half.sin(), half.cos(), half.tan(), aspect, 0.0, 0.0].map(f32::to_bits)
    }

    fn widened_from(set: [u32; PERSPECTIVE_FIELDS]) -> Changed {
        Changed { vtable: 0, set, wrote: widened(true, &set, WIDE, false).unwrap() }
    }

    /// A game that sets its view's aspect to 16:9 again and leaves the rest gets the same view each time.
    #[test]
    fn an_aspect_set_again_is_the_games() {
        let set = perspective(0.8, SIXTEEN_NINTHS);
        let c = widened_from(set);
        let mut cur = c.wrote;
        cur[4] = SIXTEEN_NINTHS.to_bits();
        let game = game_values(&c, &cur, PERSPECTIVE_FIELDS, false);
        assert_eq!(game, set);
        assert_eq!(widened(true, &game, WIDE, false), Some(c.wrote));
    }

    #[test]
    fn fields_left_as_written_are_the_kept_ones() {
        let c = widened_from(perspective(0.8, SIXTEEN_NINTHS));
        for known in [false, true] {
            assert_eq!(game_values(&c, &c.wrote, PERSPECTIVE_FIELDS, known), c.set);
            // Another field of view, the aspect left.
            let mut cur = perspective(0.9, 0.0);
            cur[4] = c.wrote[4];
            assert_eq!(game_values(&c, &cur, PERSPECTIVE_FIELDS, known), perspective(0.9, SIXTEEN_NINTHS));
        }
    }

    /// Where the game's own writes are seen, any other change of the aspect is the layer's factor.
    #[test]
    fn a_reshape_multiplies_the_games_aspect() {
        let c = widened_from(perspective(0.8, SIXTEEN_NINTHS));
        let mut cur = c.wrote;
        cur[4] = (f32::from_bits(c.wrote[4]) * 0.5).to_bits();
        assert_eq!(f32::from_bits(game_values(&c, &cur, PERSPECTIVE_FIELDS, true)[4]), SIXTEEN_NINTHS * 0.5);
    }
}
