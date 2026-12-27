// The model scene's texture handle table refresh (main+0xa3c2e8, TotK 1.1.2): for each of the scene's 30 texture
// slots (once per table position unless the slot says otherwise) applies the slot's pending update word (sampler id,
// texture view registration) and stores the device's texture handle in the handle array of the current frame.

use super::draw::Port;

pub(super) const SITE: usize = 0xa3c2e8;
pub(super) const SITE_INSTRUCTION: u32 = 0xd10343ff; // sub sp, sp, #0xd0
const DEVICE_HOLDER: usize = 0x462bbe8;
const SETTINGS: usize = 0x462bbf0;
/// GOT slots holding the addresses of the nvn pointer variables.
const GOT_GET_TEXTURE_HANDLE: usize = 0x4613cd0;
const GOT_VIEW_SET_DEFAULTS: usize = 0x4613c60;
const GOT_VIEW_SET_SWIZZLE: usize = 0x4614270;
const LOCK: usize = 0x2b15370;
const UNLOCK: usize = 0x2b15380;
/// main+0x7f64dc(settings, state + 0xb8, state's word +0xb0): the sampler id; main+0x74e390(state, 0, 0);
/// main+0xa52b64: the texture state registration.
const SAMPLER_ID: usize = 0x7f64dc;
const RELEASE_VIEW: usize = 0x74e390;
const REGISTER: usize = 0xa52b64;

/// main+0xa3c2e8(scene, index): false when the game's function is to run (a slot update claimed by another thread, a
/// lost race on a slot's update word; the slots done so far are done again by it).
pub(super) unsafe fn refresh(p: &Port, scene: usize, index: u32) -> bool {
    use std::sync::atomic::{AtomicU32, Ordering::*};
    let r8 = |a: usize| *(a as *const u8);
    let r16 = |a: usize| *(a as *const i16);
    let r32 = |a: usize| *(a as *const u32);
    let r64 = |a: usize| *(a as *const usize);
    let got = |slot: usize| r64(r64(p.base + slot));
    let index = if r32(scene + 0x460) > index { index as usize } else { 0 };
    let entry = r64(scene + 0x468) + index * 0x18;
    let k = r8(entry + 0x10) as usize;
    let k = if r32(entry) > k as u32 { k } else { 0 };
    let handles = r64(r64(entry + 8) + k * 8);
    let mut seen = [false; 0x80];
    for slot in 0..0x1e {
        let rec = scene + slot * 0x10;
        let b = r8(rec + 0x189) as usize;
        if b >= 0x80 || (seen[b] && r8(rec + 0x188) & 1 != 0) {
            continue;
        }
        let tex = r64(scene + 0x20 + slot * 8);
        let word = &*((tex + 0xe4) as *const AtomicU32);
        let w = word.load(Acquire);
        if w != 0 {
            if (w as i32) < 0 || word.compare_exchange(w, w | 0x8000_0000, AcqRel, Acquire).is_err() {
                return false;
            }
            update(p, tex, w, &r8, &r16, &r32, &r64, &got);
            word.store(0, Release);
        }
        if r32(tex + 0x58) != u32::MAX && r16(tex + 0xea) != -1 {
            let device = r64(r64(r64(p.base + DEVICE_HOLDER)) + 0x30);
            let h = p.query(got(GOT_GET_TEXTURE_HANDLE), &[device as u64, r32(tex + 0x58) as u64, r16(tex + 0xea) as i32 as u32 as u64]);
            *((handles + b * 8) as *mut u64) = h;
        }
        seen[b] = true;
    }
    *((entry + 0x11) as *mut u8) |= 1;
    true
}

/// The update `w` (the claimed word's old value) of a texture state.
#[allow(clippy::too_many_arguments)]
unsafe fn update(
    p: &Port,
    tex: usize,
    w: u32,
    r8: &dyn Fn(usize) -> u8,
    r16: &dyn Fn(usize) -> i16,
    r32: &dyn Fn(usize) -> u32,
    r64: &dyn Fn(usize) -> usize,
    got: &dyn Fn(usize) -> usize,
) {
    if w & 0x3e != 0 {
        let settings = r64(r64(p.base + SETTINGS));
        let sampler = p.query(p.base + SAMPLER_ID, &[settings as u64, (tex + 0xb8) as u64, r64(tex + 0xb0) as u64]) as u16;
        if r16(tex + 0xea) != -1 {
            let settings = r64(r64(p.base + SETTINGS));
            let lock = settings + 0x718;
            p.query(p.base + LOCK, &[lock as u64]);
            let i = (r16(tex + 0xea) as i32).wrapping_sub(*((settings + 0x758) as *const u16) as i32) as u32;
            let i = if r32(settings + 0x738) > i { i } else { 0 };
            let e = r64(settings + 0x740) + ((i as i32 as i64) << 7) as usize;
            let c = (*((e + 0x76) as *const u16)).wrapping_sub(1);
            *((e + 0x76) as *mut u16) = c;
            if c == 0 {
                let n = (settings + 0x75c) as *mut u16;
                *n = (*n).wrapping_sub(1);
            }
            p.query(p.base + UNLOCK, &[lock as u64]);
        }
        *((tex + 0xea) as *mut u16) = sampler;
    }
    if w & 1 != 0 {
        let flags = r8(tex + 0xe8);
        if flags & 2 == 0 {
            if flags & 0x40 != 0 {
                p.query(p.base + RELEASE_VIEW, &[tex as u64, 0, 0]);
                *((tex + 0xe8) as *mut u8) = r8(tex + 0xe8) & 0xbf;
            }
        } else {
            let mut view = [0u64; 5];
            let v = view.as_mut_ptr() as u64;
            p.query(got(GOT_VIEW_SET_DEFAULTS), &[v]);
            p.query(got(GOT_VIEW_SET_SWIZZLE), &[v, r8(tex + 0xe0) as u64, r8(tex + 0xe1) as u64, r8(tex + 0xe2) as u64, r8(tex + 0xe3) as u64]);
            let format = r8(tex + 0xa0);
            let flag = r8(tex + 0x54) & 2 != 0 && format > 0x11 && (format as u32).wrapping_sub(0x2f) > 0x29;
            let mut head = [0u64; 3];
            std::ptr::copy_nonoverlapping(tex as *const u8, head.as_mut_ptr() as *mut u8, 0x18);
            p.query(p.base + REGISTER, &[(tex + 0x58) as u64, head.as_ptr() as u64, (tex + 0x30) as u64, v, r64(tex + 0xa8) as u64, flag as u64, 0]);
            *((tex + 0xe8) as *mut u8) = r8(tex + 0xe8) | 0x40;
        }
    }
}
