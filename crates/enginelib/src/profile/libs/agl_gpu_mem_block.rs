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
    /// aligns its draw-shape buffers, in a memory pool of its own of whole pages. Where the allocation takes the pool's
    /// size, it is the allocation's (0 would take agl's default, shared by later blocks); where agl sizes pools
    /// itself, a pool is the block or agl's default size, whichever is larger (Splatoon 3 1.0.0: main+0x35909bc), and
    /// the block is made as large as that pool. A block filling its pool gets agl's single-block pool object
    /// (main+0xcb2b40 in TotK 1.1.2 makes one with slots for later blocks when the pool has room left; Splatoon 3 1.0.0
    /// a slot more per 512 bytes left).
    pub fn alloc(heap: u64, bytes: u64) -> Option<Self> {
        let at = AT.get()?;
        let bytes = Self::pool_bytes(bytes)?;
        let mut block = Self(vec![0u64; at.size.div_ceil(8)].into_boxed_slice(), bytes);
        let p = block.ptr();
        // SAFETY: the game's constructor and allocation, on memory of the block's size.
        let allocated = unsafe {
            match at.ctor {
                Ctor::Call(ctor) => {
                    crate::guest::call(in_main(ctor) as usize, &[p]);
                }
                // Its members start cleared, as the memory is.
                Ctor::Inline { vtable } => (p as *mut u64).write(in_main(vtable)),
            }
            match at.alloc {
                Alloc::Args(alloc) => {
                    // The allocation arguments, as Phive fills them for its draw shapes (count, heap, alignment and
                    // memory attribute, a name) but with the pool's size; elements of one byte.
                    let name = c"Unknown";
                    let args: [u64; 6] = [bytes, heap, at.alignment, bytes, name.as_ptr() as u64, 0];
                    crate::guest::call(in_main(alloc) as usize, &[p, args.as_ptr() as u64, 1])
                }
                // As Phive's draw shapes call it: their alignment, no memory attribute.
                Alloc::Sized(alloc) => crate::guest::call(in_main(alloc) as usize, &[p, bytes, heap, at.alignment, 0]),
            }
        };
        (allocated & 1 != 0).then_some(block)
    }

    /// What agl takes from a heap for a block of `bytes` (made by alloc): its memory pool's memory (whole pages,
    /// page-aligned) and that pool's object; the first block from a heap also makes agl's record of that heap's pools.
    pub fn heap_allocations(bytes: u64, first: bool) -> Vec<(u64, u64)> {
        let (Some(at), Some(bytes)) = (AT.get(), Self::pool_bytes(bytes)) else { return Vec::new() };
        let mut v = vec![(bytes, at.alignment.next_multiple_of(at.page)), (at.pool_object, at.alignment)];
        if first {
            v.push((at.heap_pools, at.alignment));
        }
        v
    }

    /// The memory pool agl makes for a block of `bytes`: whole pages, at least agl's default size where it has one.
    fn pool_bytes(bytes: u64) -> Option<u64> {
        let at = AT.get()?;
        let bytes = bytes.next_multiple_of(at.page);
        let Some(p) = &at.pool_size else { return Some(bytes) };
        let manager = read_u64(in_main(p.manager)).filter(|&m| m != 0)?;
        Some(bytes.max(read_u64(manager + p.default_size)?.next_multiple_of(at.page)))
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
        match at.addr {
            // SAFETY: the game's ConstGPUMemVoidAddr constructor, on a live block.
            Addr::Call { addr, .. } => unsafe {
                crate::guest::call(in_main(addr) as usize, &[out.as_mut_ptr() as u64, self.ptr(), offset]);
            },
            Addr::Inline { pool_id, .. } => {
                let pool = read_u64(self.ptr() + at.pool)?;
                let id = if pool != 0 { crate::guest::memory::read_u32(pool + pool_id)? } else { 0 };
                let at_offset = (self.byte_offset()? + offset) as u32;
                out = [u64::from(at_offset) | u64::from(id) << 32, pool, self.ptr()];
            }
        }
        Some(out)
    }

    /// The block's byte offset in its pool's memory.
    fn byte_offset(&mut self) -> Option<u64> {
        match AT.get()?.addr {
            // SAFETY: the game's byte offset of a live block.
            Addr::Call { byte_offset, .. } => Some(unsafe { crate::guest::call(in_main(byte_offset) as usize, &[self.ptr()]) }),
            Addr::Inline { memory, pool_heap, heap_base, .. } => {
                let heap = read_u64(self.ptr() + pool_heap)?;
                if heap == 0 {
                    return Some(0);
                }
                Some(read_u64(self.ptr() + memory)?.wrapping_sub(read_u64(heap + heap_base)?))
            }
        }
    }

    /// Where the CPU writes the block: its pool's memory at the block's byte offset.
    pub fn cpu_ptr(&mut self) -> Option<u64> {
        let at = AT.get()?;
        let pool = read_u64(self.ptr() + at.pool).filter(|&p| p != 0)?;
        let base = read_u64(pool + at.pool_memory).filter(|&p| p != 0)?;
        Some(base + self.byte_offset()?)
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

/// Its constructor.
pub enum Ctor {
    Call(usize),
    /// Only inlined: its vtable, its members cleared.
    Inline { vtable: usize },
}

/// How a block is allocated.
pub enum Alloc {
    /// (block, const AllocArg*, element size), the arguments with the pool's size.
    Args(usize),
    /// tryAllocBuffer_(block, size, heap, alignment, memory attribute), pools of agl's own sizes.
    Sized(usize),
}

/// Where its addresses come from.
pub enum Addr {
    /// ConstGPUMemVoidAddr's constructor (out, block, offset) and the block's byte offset in its pool.
    Call { addr: usize, byte_offset: usize },
    /// Only inlined: the address is (byte offset + offset, the pool's id, the pool, the block), the byte offset the
    /// block's memory less the memory of its pool heap (0 without one).
    Inline { memory: u64, pool_heap: u64, heap_base: u64, pool_id: u64 },
}

/// Where agl sizes pools itself: its pool manager (main + offset) and the manager's default pool size.
pub struct PoolSize {
    pub manager: usize,
    pub default_size: u64,
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its size, constructor, allocation, destructor.
    pub size: usize,
    pub ctor: Ctor,
    pub alloc: Alloc,
    pub dtor: usize,
    /// The alignment Phive's draw shapes are allocated with.
    pub alignment: u64,
    pub addr: Addr,
    /// The block's memory pool, and that pool's memory.
    pub pool: u64,
    pub pool_memory: u64,
    /// The page a pool's memory is rounded and aligned to, a pool's object (for a pool the block fills), and agl's
    /// object for a heap's pools.
    pub page: u64,
    pub pool_object: u64,
    pub heap_pools: u64,
    pub pool_size: Option<PoolSize>,
}

pub static AT: Given<At> = Given::new();
