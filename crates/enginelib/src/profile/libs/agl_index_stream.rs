// agl::IndexStream: an NVN buffer of vertex indices and the primitives they draw.

use crate::profile::given::{in_main, Given};
use crate::profile::libs::agl_gpu_mem_block::GpuMemAddr;

/// An agl::IndexStream, in memory of ours.
pub struct IndexStream(Box<[u64]>);

/// IndexStreamFormat: 32-bit indices.
pub const FORMAT_U32: u64 = 2;
/// NVN's line list.
pub const PRIMITIVE_LINES: u32 = 1;

impl IndexStream {
    pub fn new() -> Option<Self> {
        let at = AT.get()?;
        let mut is = Self(vec![0u64; at.size.div_ceil(8)].into_boxed_slice());
        // SAFETY: the game's constructor, on memory of the object's size.
        unsafe { crate::guest::call(in_main(at.ctor) as usize, &[is.ptr()]) };
        Some(is)
    }

    fn ptr(&mut self) -> u64 {
        self.0.as_mut_ptr() as u64
    }

    // Methods.

    /// setUpStream: `count` indices of `format` at `addr`.
    pub fn set_up_stream(&mut self, addr: &GpuMemAddr, format: u64, count: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's function, on a constructed stream.
        unsafe { crate::guest::call(in_main(at.set_up_stream) as usize, &[self.ptr(), addr.as_ptr() as u64, format, count]) };
    }

    // Members.

    /// The primitives it draws.
    pub fn set_primitive(&mut self, primitive: u32) {
        let Some(at) = AT.get() else { return };
        let p = (self.ptr() + at.primitive) as *mut u32;
        // SAFETY: a member of the stream.
        unsafe { p.write(primitive) };
    }

    /// draw: its primitives, once.
    pub fn draw(&mut self, ctx: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's function, on a set-up stream.
        unsafe { crate::guest::call(in_main(at.draw) as usize, &[self.ptr(), ctx, 1]) };
    }
}

impl Drop for IndexStream {
    fn drop(&mut self) {
        if let Some(at) = AT.get() {
            // SAFETY: the game's destructor, which finalizes the NVN buffer.
            unsafe { crate::guest::call(in_main(at.dtor) as usize, &[self.ptr()]) };
        }
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its size, constructor, setUpStream_(addr, format, count), draw(context, instances), destructor; its primitive type.
    pub size: usize,
    pub ctor: usize,
    pub set_up_stream: usize,
    pub draw: usize,
    pub dtor: usize,
    pub primitive: u64,
}

pub static AT: Given<At> = Given::new();
