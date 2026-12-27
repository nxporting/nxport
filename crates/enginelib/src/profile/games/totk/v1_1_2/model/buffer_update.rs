// A uniform element's CPU parameter update (main+0x76924, TotK 1.1.2): maps the element's buffer, stores the 3x4
// matrix transposed, a flag word and a block of floats, flushes the mapped range. Called from main+0x744b58.

use super::draw::Port;

pub(super) const SITE: usize = 0x76924;
pub(super) const SITE_INSTRUCTION: u32 = 0xa9bd7bfd; // stp x29, x30, [sp, #-0x30]!
/// GOT slots holding the addresses of the nvnBufferMap / nvnBufferFlushMappedRange pointer variables.
const GOT_BUFFER_MAP: usize = 0x4613b50;
const GOT_BUFFER_FLUSH: usize = 0x4613b58;

/// sub_76924(element, frame, matrix, index): false when the game's function is to run.
pub(super) unsafe fn update(p: &Port, element: usize, frame: i32, matrix: usize, index: i32) -> bool {
    let r8 = |a: usize| *(a as *const u8);
    let r64 = |a: usize| *(a as *const usize);
    if r8(element + 0xe) == 0 {
        return true;
    }
    // The flag at +8 bit 0 clear gives a null buffer, which the game's call then faults on.
    if r8(element + 0x8) & 1 == 0 || r64(element + 0x20) == 0 {
        return false;
    }
    let size = (((r64(element + 0x58) as i64) << 30) >> 30) & !3;
    if size < 0 {
        return false;
    }
    let mut index = index;
    if r8(element + 0xd) != 0 {
        index = (r8(element + 0xf) as i32).wrapping_mul(frame).wrapping_add(index);
    }
    let buffer = (r64(element + 0x20) as i64 + index as i64 * 0x48) as usize;
    let map = r64(r64(p.base + GOT_BUFFER_MAP));
    let flush = r64(r64(p.base + GOT_BUFFER_FLUSH));
    let dst = p.query(map, &[r64(buffer + 8) as u64]) as usize as *mut u32;
    let s = matrix as *const u32;
    for row in 0..3 {
        for col in 0..4 {
            *dst.add(row * 4 + col) = *s.add(col * 4 + row);
        }
    }
    *dst.add(12) = r8(r64(element) + 0x5a) as u32;
    std::ptr::copy(r64(element + 0x50) as *const u8, dst.add(16) as *mut u8, size as usize);
    if r8(buffer + 1) >> 1 & 1 != 0 {
        p.query(flush, &[r64(buffer + 8) as u64, 0, 0x100]);
    }
    true
}
