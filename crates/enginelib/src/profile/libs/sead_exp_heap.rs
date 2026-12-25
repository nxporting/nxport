// sead::ExpHeap made over memory the engine gives the game (as a development unit's extra memory): created at an
// address with the game's own create, destroyed with its own destructor.

use crate::guest::memory::read_u64;
use crate::profile::given::{in_main, Given};

/// An ExpHeap over a region of engine memory, which goes when it does.
pub struct ExpHeap {
    heap: u64,
    region: (usize, usize),
}

impl ExpHeap {
    /// A heap of `size` bytes named `name`, over a region of its own.
    pub fn create(size: u64, name: &'static std::ffi::CStr) -> Option<Self> {
        let at = AT.get()?;
        let size = size.next_multiple_of(at.size_granularity);
        // SAFETY: a fresh region, zeroed, of at least `size` bytes.
        let base = unsafe { crate::horizon::os::memory::engine_region(size as usize)? };
        let region = (base, (size as usize).next_multiple_of(crate::horizon::os::memory::REGION_ALIGN));
        let name = name.as_ptr();
        let name = &raw const name as u64;
        // SAFETY: the game's ExpHeap::create(address, size, name, enable lock, ...) on that region.
        let heap = unsafe { crate::guest::call(in_main(at.create_at) as usize, &[base as u64, size, name, 1, 0]) };
        if heap == 0 {
            // SAFETY: the region made above, unused.
            unsafe { crate::horizon::os::memory::release_address_region(region.0, region.1) };
            return None;
        }
        Some(Self { heap, region })
    }

    pub fn ptr(&self) -> u64 {
        self.heap
    }

    /// Its bytes.
    pub fn size(&self) -> u64 {
        self.region.1 as u64
    }

    /// What a heap holding allocations of `sizes` (each with its alignment) needs: its own object and first block
    /// header, then per allocation its size, a block header and at most the alignment's padding.
    pub fn bytes_for(allocations: impl IntoIterator<Item = (u64, u64)>) -> Option<u64> {
        let at = AT.get()?;
        let blocks: u64 = allocations
            .into_iter()
            .map(|(size, alignment)| size.next_multiple_of(at.size_granularity) + at.block_header + alignment.saturating_sub(at.size_granularity))
            .sum();
        Some(at.head + blocks)
    }
}

impl Drop for ExpHeap {
    fn drop(&mut self) {
        // SAFETY: the game's destructor (the vtable's first entry), which disposes what the heap holds; then the
        // region goes.
        unsafe {
            if let Some(dtor) = read_u64(self.heap).and_then(read_u64) {
                crate::guest::call(dtor as usize, &[self.heap]);
            }
            crate::horizon::os::memory::release_address_region(self.region.0, self.region.1);
        }
    }
}

/// Where a version keeps it (main + offset) and its sizes.
pub struct At {
    /// ExpHeap::create(address, size, name, enable lock, ...).
    pub create_at: usize,
    /// The heap's object with its first free block's header (what create leaves out of the free size), a block's
    /// header, and the granularity sizes are rounded to.
    pub head: u64,
    pub block_header: u64,
    pub size_granularity: u64,
}

pub static AT: Given<At> = Given::new();
