// agl::VertexBuffer: an NVN buffer over GPU memory, read as vertices of a stride.

use crate::profile::given::{in_main, Given};
use crate::profile::libs::agl::common::gpu_mem_block::GpuMemAddr;

/// An agl::VertexBuffer, in memory of ours.
pub struct VertexBuffer(Box<[u64]>);

impl VertexBuffer {
    pub fn new() -> Option<Self> {
        let at = AT.get()?;
        let mut vb = Self(vec![0u64; at.size.div_ceil(8)].into_boxed_slice());
        // SAFETY: the game's constructor, on memory of the object's size.
        unsafe { crate::guest::call(in_main(at.ctor) as usize, &[vb.ptr()]) };
        Some(vb)
    }

    pub fn ptr(&mut self) -> u64 {
        self.0.as_mut_ptr() as u64
    }

    // Methods.

    /// setUpBuffer: `size` bytes at `addr`, vertices `stride` bytes apart.
    pub fn set_up_buffer(&mut self, addr: &GpuMemAddr, stride: u64, size: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's function, on a constructed buffer.
        unsafe { crate::guest::call(in_main(at.set_up_buffer) as usize, &[self.ptr(), addr.as_ptr() as u64, stride, size]) };
    }

    // Members.

    /// Its NVN buffer and its size, as VertexAttribute::activate binds it.
    pub fn nvn_buffer(&mut self) -> Option<(u64, u64)> {
        let at = AT.get()?;
        let p = self.ptr();
        // SAFETY: its own member.
        Some((p + at.nvn_buffer, u64::from(unsafe { crate::guest::memory::load::<u32>(p + at.buffer_size) })))
    }
}

impl Drop for VertexBuffer {
    fn drop(&mut self) {
        if let Some(at) = AT.get() {
            // SAFETY: the game's destructor, which finalizes the NVN buffer.
            unsafe { crate::guest::call(in_main(at.dtor) as usize, &[self.ptr()]) };
        }
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its size, constructor, setUpBuffer(addr, stride, size), destructor.
    pub size: usize,
    pub ctor: usize,
    pub set_up_buffer: usize,
    pub dtor: usize,
    /// Its NVN buffer and its size in bytes.
    pub nvn_buffer: u64,
    pub buffer_size: u64,
}

pub static AT: Given<At> = Given::new();
