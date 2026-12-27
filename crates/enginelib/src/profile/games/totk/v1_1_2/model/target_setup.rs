// The depth target view object's setup (main+0x2a2f5b8, TotK 1.1.2): derives the texture builder the object's fields
// describe and stores the device's value for integer 0x36 at +0xd4 and the builder's ZCull storage size at +0xd0.

use super::draw::Port;

pub(super) const SETUP_DEPTH: usize = 0x2a2f5b8;
const SETTINGS: usize = 0x462bbf0;
const DEVICE_HOLDER: usize = 0x462bbe8;
/// Format list (u32 each, 0x5d entries) and the per-format table (0x14 bytes each, byte 0 = texel size).
const FORMATS: usize = 0x3841208;
const FORMAT_INFO: usize = 0x3840958;
const PFN_DEVICE_GET_INTEGER: usize = 0x466d410;
const PFN_SET_DEVICE: usize = 0x466d850;
const PFN_SET_DEFAULTS: usize = 0x466d858;
const PFN_SET_FLAGS: usize = 0x466d860;
const PFN_SET_TARGET: usize = 0x466d868;
const PFN_SET_WIDTH: usize = 0x466d870;
const PFN_SET_HEIGHT: usize = 0x466d878;
const PFN_SET_DEPTH: usize = 0x466d880;
const PFN_SET_LEVELS: usize = 0x466d8a0;
const PFN_SET_FORMAT: usize = 0x466d8a8;
const PFN_SET_SAMPLES: usize = 0x466d8b0;
const PFN_SET_SWIZZLE: usize = 0x466d8b8;
const PFN_SET_DEPTH_STENCIL_MODE: usize = 0x466d8c0;
const PFN_SET_STRIDE: usize = 0x466d8f8;
const PFN_ZCULL_SIZE: usize = 0x466d990;

/// The target object's setup virtual `f` run on `obj`: natively for the depth one, else the game's function.
pub(super) unsafe fn run(p: &Port, f: usize, obj: usize) {
    if f == SETUP_DEPTH {
        return setup_depth(p, obj);
    }
    p.query(p.base + f, &[obj as u64]);
}

unsafe fn setup_depth(p: &Port, obj: usize) {
    let r8 = |o: usize| *((obj + o) as *const u8) as u64;
    let r16 = |o: usize| *((obj + o) as *const u16) as u64;
    let device = p.m.r64(p.m.r64(p.m.r64(p.base + DEVICE_HOLDER)) + 0x30) as u64;
    let mut b = [0u64; 17];
    let bp = b.as_mut_ptr() as u64;
    let mut out = 0u32;
    let get_int = |what: u64, out: &mut u32| p.query(p.pfn(PFN_DEVICE_GET_INTEGER), &[device, what, out as *mut u32 as u64]);
    get_int(0x36, &mut out);
    *((obj + 0xd4) as *mut u32) = out;
    p.query(p.pfn(PFN_SET_DEVICE), &[bp, device]);
    p.query(p.pfn(PFN_SET_DEFAULTS), &[bp]);
    let format = r16(0x3e);
    p.query(p.pfn(PFN_SET_TARGET), &[bp, r16(0x42)]);
    p.query(p.pfn(PFN_SET_WIDTH), &[bp, r16(0x38)]);
    p.query(p.pfn(PFN_SET_HEIGHT), &[bp, r16(0x3a)]);
    p.query(p.pfn(PFN_SET_DEPTH), &[bp, r16(0x3c)]);
    p.query(p.pfn(PFN_SET_LEVELS), &[bp, r8(0x41)]);
    p.query(p.pfn(PFN_SET_FORMAT), &[bp, format]);
    p.query(p.pfn(PFN_SET_SWIZZLE), &[bp, r8(0x58), r8(0x59), r8(0x5a), r8(0x5b)]);
    p.query(p.pfn(PFN_SET_SAMPLES), &[bp, r8(0x40)]);
    p.query(p.pfn(PFN_SET_DEPTH_STENCIL_MODE), &[bp, 0]);
    let mut bits = r8(0x5c) as u32;
    let mut flags = 0u32;
    if bits & 1 != 0 {
        let mut stride = r16(0x5e) as u32;
        if stride == 0 {
            let found = (0..0x5d).find(|&k| p.m.r32(p.base + FORMATS + 4 * k) as u64 == format).unwrap_or(0);
            let texel = p.m.r8(p.base + FORMAT_INFO + found * 0x14) as u32;
            let mut align = 0u32;
            get_int(0x39, &mut align);
            stride = (align.wrapping_add(texel * r16(0x38) as u32).wrapping_sub(1)) & align.wrapping_neg();
        }
        p.query(p.pfn(PFN_SET_STRIDE), &[bp, stride as i32 as i64 as u64]);
        bits = r8(0x5c) as u32;
        flags = 0x40;
    }
    if bits >> 4 & 1 != 0 {
        flags |= 0x20;
    }
    if bits >> 5 & 1 != 0 {
        flags |= 4;
    }
    let depth_format = (format as u32).wrapping_sub(0x32);
    let mut high = (bits & 4) << 7;
    if bits >> 3 & 1 != 0 {
        high |= 2;
    }
    let mut low = high | 8;
    if depth_format > 4 && bits & 2 == 0 {
        low = high;
    }
    let mut all = low;
    if depth_format < 5 {
        high |= 8;
        let settings = p.m.r64(p.m.r64(p.base + SETTINGS));
        let caps = p.m.r32(settings + 0x800);
        if caps >> 10 & 1 != 0 {
            high = low | 0x80;
        }
        all = high;
        if caps >> 11 & 1 != 0 && format == 0x32 {
            all |= 0x100;
        }
    }
    p.query(p.pfn(PFN_SET_FLAGS), &[bp, (all | flags) as u64]);
    *((obj + 0xd0) as *mut u32) = p.query(p.pfn(PFN_ZCULL_SIZE), &[bp]) as u32;
}
