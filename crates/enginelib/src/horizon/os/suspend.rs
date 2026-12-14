// nn::os thread suspension and contexts: SuspendThread, ResumeThread, GetThreadSuspendCount, GetThreadContext.
//
// Garbage collectors stop the world with them (Unity's IL2CPP: suspend every other thread, read its registers and
// stack pointer, scan its stack). Each guest thread registers its host thread and guest stack when it starts running
// guest code (thread_stack::run). A thread stopped inside an HLE call runs on its host stack (thread_stack.rs): its
// context then reports the bottom of its guest stack as sp, so a scan covers the whole guest stack (conservative: it
// may keep dead objects alive, it never misses a root on the stack). Callee-saved registers of such a thread are the
// host's values at that moment.

use super::threads::NnThreadType;
use std::sync::Mutex;

struct HostThread {
    port: u32,
    lo: usize,
    hi: usize,
    suspends: i32,
    #[cfg(not(nx_native))]
    state: std::sync::Arc<safepoint::State>,
}

static THREADS: Mutex<Vec<(usize, HostThread)>> = Mutex::new(Vec::new());

/// The calling host thread runs `thread`'s guest code on the stack [lo, hi).
pub(crate) fn register_current(thread: *mut NnThreadType, lo: usize, hi: usize) {
    if thread.is_null() {
        return;
    }
    #[cfg(all(nx_native, target_vendor = "apple"))]
    // The thread's port without a new reference (mach_thread_self adds one per call, and this runs at every entry).
    let port = unsafe { libc::pthread_mach_thread_np(libc::pthread_self()) };
    #[cfg(not(all(nx_native, target_vendor = "apple")))]
    let port = 0;
    let mut t = THREADS.lock().unwrap();
    t.retain(|e| e.0 != thread as usize);
    #[cfg(not(nx_native))]
    let state = safepoint::register_current(crate::guest::exec::lifted::thread_cpu());
    t.push((thread as usize, HostThread { port, lo, hi, suspends: 0, #[cfg(not(nx_native))] state }));
}

#[cfg(all(nx_native, target_vendor = "apple"))]
mod mach {
    pub const ARM_THREAD_STATE64: i32 = 6;
    pub const ARM_THREAD_STATE64_COUNT: u32 = 68;
    pub const ARM_NEON_STATE64: i32 = 17;
    pub const ARM_NEON_STATE64_COUNT: u32 = 130;
    #[repr(C)]
    #[derive(Default)]
    pub struct ThreadState {
        pub x: [u64; 29],
        pub fp: u64,
        pub lr: u64,
        pub sp: u64,
        pub pc: u64,
        pub cpsr: u32,
        pub pad: u32,
    }
    #[repr(C, align(16))]
    pub struct NeonState {
        pub v: [u128; 32],
        pub fpsr: u32,
        pub fpcr: u32,
    }
    extern "C" {
        pub fn thread_suspend(thread: u32) -> i32;
        pub fn thread_resume(thread: u32) -> i32;
        pub fn thread_get_state(thread: u32, flavor: i32, state: *mut u32, count: *mut u32) -> i32;
    }
}

#[cfg(all(nx_native, not(target_vendor = "apple")))]
fn not_supported(what: &str) {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| println!("[!] HLE: nn::os::{what}: thread suspension is not implemented on this host"));
}

/// nn::os::SuspendThread(ThreadType*): the thread stops until as many ResumeThread calls.
pub(crate) unsafe extern "C" fn suspend_thread(thread: *mut NnThreadType) {
    let mut t = THREADS.lock().unwrap();
    let Some(e) = t.iter_mut().find(|e| e.0 == thread as usize) else {
        return;
    };
    #[cfg(all(nx_native, target_vendor = "apple"))]
    {
        if mach::thread_suspend(e.1.port) == 0 {
            e.1.suspends += 1;
        }
    }
    #[cfg(not(nx_native))]
    {
        let s = e.1.state.clone();
        e.1.suspends += 1;
        drop(t); // the wait below must not hold the registry
        safepoint::suspend(&s);
    }
    #[cfg(all(nx_native, not(target_vendor = "apple")))]
    {
        let _ = e;
        not_supported("SuspendThread");
    }
}

/// nn::os::ResumeThread(ThreadType*): undoes one SuspendThread.
pub(crate) unsafe extern "C" fn resume_thread(thread: *mut NnThreadType) {
    let mut t = THREADS.lock().unwrap();
    let Some(e) = t.iter_mut().find(|e| e.0 == thread as usize) else {
        return;
    };
    if e.1.suspends <= 0 {
        return;
    }
    #[cfg(all(nx_native, target_vendor = "apple"))]
    {
        if mach::thread_resume(e.1.port) == 0 {
            e.1.suspends -= 1;
        }
    }
    #[cfg(not(nx_native))]
    {
        e.1.suspends -= 1;
        safepoint::resume(&e.1.state);
    }
    #[cfg(all(nx_native, not(target_vendor = "apple")))]
    not_supported("ResumeThread");
}

/// nn::os::GetThreadSuspendCount(const ThreadType*).
pub(crate) unsafe extern "C" fn get_thread_suspend_count(thread: *const NnThreadType) -> i32 {
    let t = THREADS.lock().unwrap();
    t.iter().find(|e| e.0 == thread as usize).map_or(0, |e| e.1.suspends)
}

/// nn::os::GetThreadContext(ThreadContextInfoAarch64*, const ThreadType*) of a suspended thread. The layout is the
/// kernel's thread context (the SDK copies it through): x0-x28 at 0, fp 0xe8, lr 0xf0, sp 0xf8, pc 0x100, pstate
/// (u32) 0x108, v0-v31 at 0x110, fpcr 0x310, fpsr 0x314.
pub(crate) unsafe extern "C" fn get_thread_context(out: *mut u8, thread: *const NnThreadType) {
    if out.is_null() {
        return;
    }
    std::ptr::write_bytes(out, 0, 0x318);
    let t = THREADS.lock().unwrap();
    let Some(e) = t.iter().find(|e| e.0 == thread as usize) else {
        return;
    };
    #[cfg(all(nx_native, target_vendor = "apple"))]
    {
        let mut s = mach::ThreadState::default();
        let mut n = mach::ARM_THREAD_STATE64_COUNT;
        if mach::thread_get_state(e.1.port, mach::ARM_THREAD_STATE64, &mut s as *mut _ as *mut u32, &mut n) != 0 {
            return;
        }
        let w = |off: usize, v: u64| std::ptr::write_unaligned(out.add(off) as *mut u64, v);
        for (k, x) in s.x.iter().enumerate() {
            w(k * 8, *x);
        }
        let on_guest_stack = (s.sp as usize) >= e.1.lo && (s.sp as usize) < e.1.hi;
        w(0xe8, s.fp);
        w(0xf0, s.lr);
        // In an HLE call (host stack): the whole guest stack is live as far as a scan knows.
        w(0xf8, if on_guest_stack { s.sp } else { e.1.lo as u64 });
        w(0x100, s.pc);
        std::ptr::write_unaligned(out.add(0x108) as *mut u32, s.cpsr);
        let mut v: mach::NeonState = std::mem::zeroed();
        let mut n = mach::ARM_NEON_STATE64_COUNT;
        if mach::thread_get_state(e.1.port, mach::ARM_NEON_STATE64, &mut v as *mut _ as *mut u32, &mut n) == 0 {
            std::ptr::copy_nonoverlapping(v.v.as_ptr() as *const u8, out.add(0x110), 0x200);
            std::ptr::write_unaligned(out.add(0x310) as *mut u32, v.fpcr);
            std::ptr::write_unaligned(out.add(0x314) as *mut u32, v.fpsr);
        }
    }
    // Lifted: the Cpu of a thread stopped at a safepoint is its exact guest state.
    #[cfg(not(nx_native))]
    {
        if e.1.state.suspends.load(std::sync::atomic::Ordering::Acquire) <= 0 {
            return;
        }
        let c = &*e.1.state.cpu;
        let w = |off: usize, v: u64| std::ptr::write_unaligned(out.add(off) as *mut u64, v);
        for k in 0..31 {
            w(k * 8, c.x[k]);
        }
        w(0xf8, c.sp);
        w(0x100, c.pc);
        std::ptr::write_unaligned(out.add(0x108) as *mut u32, c.nzcv as u32);
        std::ptr::copy_nonoverlapping(c.v.as_ptr() as *const u8, out.add(0x110), 0x200);
        std::ptr::write_unaligned(out.add(0x310) as *mut u32, c.fpcr as u32);
        std::ptr::write_unaligned(out.add(0x314) as *mut u32, c.fpsr as u32);
    }
    #[cfg(all(nx_native, not(target_vendor = "apple")))]
    {
        let _ = e;
        not_supported("GetThreadContext");
    }
}

// Lifted hosts: a guest thread is stopped at a safepoint, never at an arbitrary instruction. Lifted code keeps guest
// registers in host locals between calls and stores them all to its Cpu before any call into the engine (the lifter's
// SPILL), so while a thread is in engine code its Cpu is its exact guest state. SuspendThread waits until the thread
// is in engine code (it gets there at its next HLE call or svc; a blocked thread already is), and the thread does not
// return to guest code while it is suspended: it parks on the way out. The thread keeps running engine code meanwhile
// (a wait that completes), so it holds no lock the suspender could need.
//
// The two sides form an asymmetric Dekker pair: the thread writes `in_guest` then reads `suspends` with plain accesses
// (no fence on its hot path); the suspender writes `suspends`, then FlushProcessWriteBuffers makes every thread's
// pending writes visible before it reads `in_guest`.
// Native hosts register no safepoint state: the transitions do nothing there.
#[cfg_attr(nx_native, allow(dead_code))]
pub(crate) mod safepoint {
    use nxport_lifterlib::abi::Cpu;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::sync::Arc;

    pub(crate) struct State {
        in_guest: AtomicBool,
        pub(super) suspends: AtomicI32,
        thread: std::thread::Thread,
        pub(super) cpu: *mut Cpu,
    }
    unsafe impl Send for State {}
    unsafe impl Sync for State {}

    thread_local! {
        static ME: std::cell::Cell<*const State> = const { std::cell::Cell::new(std::ptr::null()) };
        static KEEP: std::cell::RefCell<Option<Arc<State>>> = const { std::cell::RefCell::new(None) };
    }

    /// The calling thread runs guest code in `cpu` from now on.
    pub(crate) fn register_current(cpu: *mut Cpu) -> Arc<State> {
        let s = Arc::new(State { in_guest: AtomicBool::new(false), suspends: AtomicI32::new(0), thread: std::thread::current(), cpu });
        ME.with(|m| m.set(Arc::as_ptr(&s)));
        KEEP.with(|k| *k.borrow_mut() = Some(s.clone()));
        s
    }

    /// Guest code calls engine code: its registers are in its Cpu.
    #[inline]
    pub(crate) fn enter_host() {
        let s = ME.with(|m| m.get());
        if !s.is_null() {
            unsafe { (*s).in_guest.store(false, Ordering::Release) };
        }
    }

    /// Engine code returns to (or calls) guest code: parks first while the thread is suspended.
    #[inline]
    pub(crate) fn enter_guest() {
        let s = ME.with(|m| m.get());
        if s.is_null() {
            return;
        }
        let s = unsafe { &*s };
        loop {
            s.in_guest.store(true, Ordering::Relaxed);
            #[cfg(not(windows))]
            std::sync::atomic::fence(Ordering::SeqCst);
            #[cfg(windows)]
            std::sync::atomic::compiler_fence(Ordering::SeqCst);
            if s.suspends.load(Ordering::Acquire) <= 0 {
                return;
            }
            s.in_guest.store(false, Ordering::Release);
            while s.suspends.load(Ordering::Acquire) > 0 {
                std::thread::park();
            }
        }
    }

    /// Engine code that writes guest memory the way guest code does (memcpy, memmove, memset: they move the garbage
    /// collector's references) runs as guest code: a thread suspended in engine code would otherwise go on moving them
    /// while the collector marks. It parks before it starts, holding no lock; the guard returns it to engine code.
    #[must_use]
    pub(crate) struct Running;

    impl Drop for Running {
        #[inline]
        fn drop(&mut self) {
            enter_host();
        }
    }

    #[inline]
    pub(crate) fn running() -> Running {
        enter_guest();
        Running
    }

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn FlushProcessWriteBuffers();
    }

    /// Stops `s` at its next safepoint (now, if it is in engine code); returns once it is there.
    pub(super) fn suspend(s: &State) {
        s.suspends.fetch_add(1, Ordering::SeqCst);
        if std::ptr::eq(s, ME.with(|m| m.get())) {
            return;
        }
        let start = std::time::Instant::now();
        let mut logged = false;
        loop {
            #[cfg(windows)]
            unsafe {
                FlushProcessWriteBuffers()
            };
            #[cfg(not(windows))]
            std::sync::atomic::fence(Ordering::SeqCst);
            if !s.in_guest.load(Ordering::Acquire) {
                return;
            }
            if !logged && start.elapsed().as_secs() >= 1 {
                logged = true;
                println!("[!] HLE: nn::os::SuspendThread: a thread has run game code for 1 s without a call into the engine");
            }
            std::thread::yield_now();
        }
    }

    pub(super) fn resume(s: &State) {
        if s.suspends.fetch_sub(1, Ordering::SeqCst) == 1 {
            s.thread.unpark();
        }
    }
}
