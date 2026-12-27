// The chunk records of one draw batch (main+0x8e33c0, TotK 1.1.2; called from main+0x8e13d8): for each batch of the
// range, one 0x30-byte record per chunk (buffer address from the chunk's memory pool, level-of-detail scale and
// packed sizes) and one 0x18-byte record per chunk with its index parameters.

use super::draw::Port;

pub(super) const SITE: usize = 0x8e33c0;
pub(super) const SITE_INSTRUCTION: u32 = 0xd10403ff; // sub sp, sp, #0x100
/// GOT slot holding the address of the nvnMemoryPoolGetBufferAddress pointer variable.
const GOT_POOL_GET_BUFFER_ADDRESS: usize = 0x4614028;

/// main+0x8e33c0(info, _, a, _, b, _, c, stack): `stack` points at the caller's stack arguments (x7 is not used by the
/// function). Always handled.
pub(super) unsafe fn fill(p: &Port, info: usize, a: usize, b: usize, c: usize, stack: usize) {
    let s = |k: usize| *((stack + k) as *const usize);
    let (p10, p11, p12) = (s(0x8), s(0x10), s(0x18) as u32);
    let (p14, p15, p16, p17) = (s(0x28), s(0x30), s(0x38), s(0x40));
    let (p18, p19) = (s(0x48) as i32, s(0x50) as i32);
    let (p20, p21) = (s(0x58), s(0x60));
    if p18 >= p19 {
        return;
    }
    let r32 = |a: usize| *(a as *const u32);
    let r16 = |a: usize| *(a as *const u16) as u32;
    let o0 = r32(info);
    let o1 = r32(info + 4);
    let last = o0.wrapping_sub(1);
    let shifts = o1.wrapping_add(last).wrapping_sub(1);
    let f = |v: u32| (1u32.wrapping_shl(v & 31) as i32) as f32;
    let range = f32::from_bits(r32(info + 0x64)) - f32::from_bits(r32(info + 0x58));
    let s8 = range / f(shifts);
    let lod = *((p11 + 0x18) as *const usize);
    let get_address = **((p.base + GOT_POOL_GET_BUFFER_ADDRESS) as *const *const usize);
    let mut i = p18 as i64;
    loop {
        let rec = (*(p17 as *const usize) as i64 + i * 0x20) as usize;
        *(rec as *mut u32) = p12;
        let w8 = r32(rec + 8) as i32;
        let w21 = r32(rec + 0xc);
        let row = w8 as i64 as usize;
        *((rec + 4) as *mut u32) = r32(p14 + *((c + row) as *const u8) as usize * 4);
        *((rec + 0x14) as *mut u32) = r32(p16 + 0xc);
        let x12 = a + row * 8;
        let w11 = r16(x12 + 6);
        let diff = w11.wrapping_sub(o0) as i32;
        let w10 = if diff < 0 { w11 } else { last };
        let w13 = if diff < 0 { 0 } else { (diff as u32).wrapping_add(1) };
        let x8 = b + row * 8;
        let (w14, w9) = (r32(x8), r32(x8 + 4));
        let first = (w14 & 0xfff_ffff) as u64;
        if (first as u32 as i32) < w9 as i32 {
            let n = w9 as u64 - first;
            let ca = r16(x12) >> (w13 & 31);
            let cb = r16(x12 + 2) >> (w13 & 31);
            let cc = r16(x12 + 4) >> (w13 & 31);
            let w12 = w11.wrapping_sub(w13);
            let mut x20 = p10 + first as usize * 6;
            let d = w10.wrapping_sub(w11);
            let w13b = d.wrapping_add(o1);
            let sh = d.wrapping_neg();
            let dd = (6u32.wrapping_shl(sh & 31)).wrapping_shl(sh & 31);
            let hi = o0.wrapping_add(!w10) & 0xffff | w13b << 16;
            let e = hi.wrapping_sub(0x10000);
            let s9 = (s8 * f(shifts.wrapping_sub(w12 & 0xffff))) * f32::from_bits(0x3680_0000);
            for _ in 0..n {
                let w8 = r16(x20) & 0x1fff;
                let count = (p15 + 0xc) as *mut u32;
                let x23 = *count as i32 as i64;
                let list = *(p15 as *const usize);
                *count = (x23 as u32).wrapping_add(1);
                let x8 = *((lod + w8 as usize * 4) as *const i32) as i64;
                let x19 = (x8 * 0x48 + p20 as i64) as usize;
                let x0 = p.query(get_address, &[*((x19 + 0x18) as *const u64)]);
                let o = (list as i64 + x23 * 0x30) as usize;
                *(o as *mut u64) = x0.wrapping_add(r32(x19 + 0x10) as u64);
                *((o + 8) as *mut u64) = *((x19 + 0x38) as *const u64);
                *((o + 0x2c) as *mut f32) = s9;
                *((o + 0x10) as *mut u64) = *((x19 + 0x40) as *const u64);
                *((o + 0x18) as *mut u32) = e;
                *((o + 0x1c) as *mut u32) = w21;
                *((o + 0x20) as *mut u32) = ca;
                *((o + 0x24) as *mut u32) = cb;
                *((o + 0x28) as *mut u32) = cc;
                let k = (p16 + 0xc) as *mut u32;
                let x8 = *k as i32 as i64;
                *k = (x8 as u32).wrapping_add(1);
                let q = (*(p16 as *const usize) as i64 + x8 * 0x18) as usize;
                *(q as *mut u32) = dd.wrapping_mul(r16(x20 + 4));
                *((q + 4) as *mut u32) = r32((p21 as i64 + (sh as i32 as i64) * 4) as usize);
                *((q + 8) as *mut u32) = r16(x20 + 2) << 10;
                *((q + 0xc) as *mut u32) = r16(x20) >> 13;
                *((q + 0x10) as *mut u64) = *((x19 + 0x30) as *const u64);
                x20 += 6;
            }
        }
        i += 1;
        *((rec + 0x18) as *mut u32) = r32(p16 + 0xc);
        if i as i32 == p19 {
            break;
        }
    }
}
