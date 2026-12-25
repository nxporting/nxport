// agl::GPUMemBlockBase: GPU-visible memory agl allocates from a sead heap (a memory pool of its own), and the address
// of a place in it that buffers are set up with (ConstGPUMemVoidAddr).

use crate::guest::memory::read_u64;
use crate::profile::given::{in_main, Given};

/// An agl::GPUMemBlockBase, in memory of ours.
pub struct GpuMemBlock(Box<[u64]>, u64);

/// A ConstGPUMemVoidAddr: offset, size, memory pool, block.
pub type GpuMemAddr = [u64; 3];

impl GpuMemBlock {
    /// A block of `bytes` from `heap` (any sead heap: agl keeps its GPU memory pools per heap), aligned as the game
    /// aligns its draw-shape buffers, in a memory pool of its own of whole pages. The pool's size is the allocation's
    /// (0 would take agl's default, shared by later blocks), and a block filling it gets agl's single-block pool object
    /// (main+0xcb2b40 in TotK 1.1.2 makes one with slots for later blocks when the pool has room left).
    pub fn alloc(heap: u64, bytes: u64) -> Option<Self> {
        let at = AT.get()?;
        let bytes = bytes.next_multiple_of(at.page);
        let mut block = Self(vec![0u64; at.size.div_ceil(8)].into_boxed_slice(), bytes);
        // The allocation arguments, as Phive fills them for its draw shapes (count, heap, alignment and memory
        // attribute, a name) but with the pool's size; elements of one byte.
        let name = c"Unknown";
        let args: [u64; 6] = [bytes, heap, at.alignment, bytes, name.as_ptr() as u64, 0];
        // SAFETY: the game's constructor and allocation, on memory of the block's size.
        unsafe {
            crate::guest::call(in_main(at.ctor) as usize, &[block.ptr()]);
            if crate::guest::call(in_main(at.alloc) as usize, &[block.ptr(), args.as_ptr() as u64, 1]) & 1 == 0 {
                return None;
            }
        }
        Some(block)
    }

    /// What agl takes from a heap for a block of `bytes` (made by alloc): its memory pool's memory (whole pages,
    /// page-aligned) and that pool's object; the first block from a heap also makes agl's manager of that heap's pools.
    pub fn heap_allocations(bytes: u64, first: bool) -> Vec<(u64, u64)> {
        let Some(at) = AT.get() else { return Vec::new() };
        let mut v = vec![(bytes.next_multiple_of(at.page), at.alignment.next_multiple_of(at.page)), (at.pool_object, at.alignment)];
        if first {
            v.push((at.heap_pools, at.alignment));
        }
        v
    }

    /// The bytes it was allocated with.
    pub fn bytes(&self) -> u64 {
        self.1
    }

    fn ptr(&mut self) -> u64 {
        self.0.as_mut_ptr() as u64
    }

    // Members.

    /// The address of byte `offset` of the block, for setting buffers up.
    pub fn addr(&mut self, offset: u64) -> Option<GpuMemAddr> {
        let at = AT.get()?;
        let mut out: GpuMemAddr = [0; 3];
        // SAFETY: the game's ConstGPUMemVoidAddr constructor, on a live block.
        unsafe { crate::guest::call(in_main(at.addr) as usize, &[out.as_mut_ptr() as u64, self.ptr(), offset]) };
        Some(out)
    }

    /// Where the CPU writes the block: its pool's memory at the block's byte offset.
    pub fn cpu_ptr(&mut self) -> Option<u64> {
        let at = AT.get()?;
        let pool = read_u64(self.ptr() + at.pool).filter(|&p| p != 0)?;
        let base = read_u64(pool + at.pool_memory).filter(|&p| p != 0)?;
        // SAFETY: the game's byte offset of a live block.
        let offset = unsafe { crate::guest::call(in_main(at.byte_offset) as usize, &[self.ptr()]) };
        Some(base + offset)
    }
}

impl Drop for GpuMemBlock {
    fn drop(&mut self) {
        if let Some(at) = AT.get() {
            // SAFETY: the game's destructor, which frees the block's memory.
            unsafe { crate::guest::call(in_main(at.dtor) as usize, &[self.ptr()]) };
        }
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its size, constructor, allocation (block, arguments, element size), destructor.
    pub size: usize,
    pub ctor: usize,
    pub alloc: usize,
    pub dtor: usize,
    /// The alignment Phive's draw shapes are allocated with.
    pub alignment: u64,
    /// ConstGPUMemVoidAddr's constructor (out, block, offset) and the block's byte offset in its pool.
    pub addr: usize,
    pub byte_offset: usize,
    /// The block's memory pool, and that pool's memory.
    pub pool: u64,
    pub pool_memory: u64,
    /// The page a pool's memory is rounded and aligned to, a pool's object, and agl's object for a heap's pools.
    pub page: u64,
    pub pool_object: u64,
    pub heap_pools: u64,
}

pub static AT: Given<At> = Given::new();
