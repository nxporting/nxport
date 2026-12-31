// hkMemoryRouter: each thread has one, and every Havok allocation goes through the allocator it names for a kind of memory (the
// heap kind is the one general allocations use). Phive's is a pool of a fixed size, which all physics shares.

use crate::guest::memory::{method, read_u64, readable};
use crate::profile::given::{in_main, Given};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

// Added methods.

/// Runs `f` on the calling thread, one of the game's, with its router's heap kind in this process's memory: for work that takes
/// more of it than the pool has to spare. What `f` allocates it also frees, or a later run does. None where the thread has no
/// router and gets none.
pub fn with_own_heap<R>(f: impl FnOnce() -> R) -> Option<R> {
    let at = AT.get()?;
    let object = OBJECT.load(Ordering::Relaxed);
    if object == 0 {
        return None;
    }
    let _one = RUNNING.lock().unwrap();
    let thread = crate::guest::tls::thread_block() as u64;
    let router = read_u64(thread + at.router_in_thread)?;
    let router = match router {
        // SAFETY: the game's own creation of the thread's router, as its first allocation makes it.
        0 => unsafe { crate::guest::call(in_main(at.create_router as usize) as usize, &[]) },
        router => router,
    };
    let original = read_u64(router + at.allocators).filter(|&table| router != 0 && readable(table, at.table_size))?;
    // The router's table of allocators, copied, with the heap kind's entry ours: only this thread sees the copy.
    let mut copy: Vec<u64> = (0..at.table_size / 8).map(|i| read_u64(original + i * 8).unwrap_or(0)).collect();
    let heap = (at.heap_allocator / 8) as usize;
    GAME_ALLOCATOR.store(copy[heap], Ordering::Relaxed);
    copy[heap] = object;
    let table = (router + at.allocators) as *mut u64;
    // SAFETY: the member that was just read, of a router only this thread uses.
    unsafe { table.write(copy.as_ptr() as u64) };
    let result = f();
    // SAFETY: as above.
    unsafe { table.write(original) };
    Some(result)
}

/// The blocks of this process's memory that Havok has.
static BLOCKS: Mutex<Option<HashSet<u64>>> = Mutex::new(None);
/// The allocator the game's router names, for frees of blocks that are not ours.
static GAME_ALLOCATOR: AtomicU64 = AtomicU64::new(0);
/// An allocator (an hkMemoryAllocator) whose methods are the ones here.
static OBJECT: AtomicU64 = AtomicU64::new(0);
static RUNNING: Mutex<()> = Mutex::new(());

unsafe extern "C" fn block_alloc(_this: u64, size: u64) -> u64 {
    let block = libc::malloc((*(size as *const u64) as usize).max(16)) as u64;
    if block != 0 {
        BLOCKS.lock().unwrap().get_or_insert_default().insert(block);
    }
    block
}

unsafe extern "C" fn block_free(_this: u64, block: u64, size: u64) {
    if BLOCKS.lock().unwrap().get_or_insert_default().remove(&block) {
        libc::free(block as *mut libc::c_void);
        return;
    }
    // One the game's allocator made before the run.
    let game = GAME_ALLOCATOR.load(Ordering::Relaxed);
    if let Some(free) = AT.get().and_then(|at| method(game, at.block_free)) {
        crate::guest::call(free, &[game, block, size]);
    }
}

/// The router's allocations use no other method.
unsafe extern "C" fn unused_method(_this: u64) -> u64 {
    0
}

/// Makes the allocator, before the game's code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    let mut table = vec![mem_space.make_hle_trampoline(crate::hle!(unused_method(_))) as u64; at.methods];
    table[(at.block_alloc / 8) as usize] = mem_space.make_hle_trampoline(crate::hle!(block_alloc(_, _))) as u64;
    table[(at.block_free / 8) as usize] = mem_space.make_hle_trampoline(crate::hle!(block_free(_, _, _))) as u64;
    let table: &'static [u64] = table.leak();
    let object: &'static [u64; 4] = Box::leak(Box::new([table.as_ptr() as u64, 0, 0, 0]));
    OBJECT.store(object.as_ptr() as u64, Ordering::Relaxed);
    AT.give(at);
}

/// Where a version keeps it (main + offset).
pub struct At {
    /// The member of a thread's block that points to its router, and the function that makes one.
    pub router_in_thread: u64,
    pub create_router: u64,
    /// In a router: the pointer to its table of allocators. In that: the heap kind's; its size.
    pub allocators: u64,
    pub heap_allocator: u64,
    pub table_size: u64,
    /// An allocator's methods: blockAlloc (the size by pointer), blockFree, and how many it has.
    pub block_alloc: u64,
    pub block_free: u64,
    pub methods: usize,
}

pub static AT: Given<At> = Given::new();
