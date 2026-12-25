// Newlib runtime hooks for mods built with devkitA64 / libnx. Their newlib calls these for its locks,
// condition variables, per-thread reent and thread-local keys. The types follow libnx: _LOCK_T is a Mutex (u32),
// _LOCK_RECURSIVE_T an RMutex { Mutex lock; u32 thread_tag; u32 counter }, _COND_T a CondVar (u32). The words live in
// the mod's memory; here a mutex holds its owner's tag (0 = free) and a condition variable a wake-up counter. Waits
// spin briefly, then sleep in short steps: mod code takes these locks rarely.

/// Nonzero tag of the calling thread.
fn lock_tag() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(1);
    thread_local! { static TAG: u32 = NEXT.fetch_add(1, Ordering::Relaxed); }
    TAG.with(|t| *t)
}

unsafe fn word<'a>(p: *mut u32) -> &'a std::sync::atomic::AtomicU32 {
    &*(p as *const std::sync::atomic::AtomicU32)
}

/// Waits until `done` holds, or until `deadline` (then false).
fn wait_until(deadline: Option<std::time::Instant>, mut done: impl FnMut() -> bool) -> bool {
    let mut spins = 0u32;
    while !done() {
        if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return false;
        }
        spins += 1;
        if spins < 64 {
            std::hint::spin_loop();
        } else if spins < 256 {
            std::thread::yield_now();
        } else {
            std::thread::sleep(std::time::Duration::from_micros(50));
        }
    }
    true
}

unsafe fn try_lock(lock: *mut u32) -> bool {
    use std::sync::atomic::Ordering;
    word(lock)
        .compare_exchange(0, lock_tag(), Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
}

pub unsafe extern "C" fn sys_lock_acquire(lock: *mut u32) {
    if !lock.is_null() {
        wait_until(None, || try_lock(lock));
    }
}

pub unsafe extern "C" fn sys_lock_try_acquire(lock: *mut u32) -> i32 {
    // newlib: 0 when the lock was taken.
    if !lock.is_null() && try_lock(lock) {
        0
    } else {
        1
    }
}

pub unsafe extern "C" fn sys_lock_release(lock: *mut u32) {
    if !lock.is_null() {
        word(lock).store(0, std::sync::atomic::Ordering::Release);
    }
}

/// RMutex: lock word, owner tag, recursion count.
pub unsafe extern "C" fn sys_lock_acquire_recursive(l: *mut u32) {
    if l.is_null() {
        return;
    }
    if *l.add(1) == lock_tag() {
        *l.add(2) += 1;
        return;
    }
    sys_lock_acquire(l);
    *l.add(1) = lock_tag();
    *l.add(2) = 1;
}

pub unsafe extern "C" fn sys_lock_try_acquire_recursive(l: *mut u32) -> i32 {
    if l.is_null() {
        return 1;
    }
    if *l.add(1) == lock_tag() {
        *l.add(2) += 1;
        return 0;
    }
    if !try_lock(l) {
        return 1;
    }
    *l.add(1) = lock_tag();
    *l.add(2) = 1;
    0
}

pub unsafe extern "C" fn sys_lock_release_recursive(l: *mut u32) {
    if l.is_null() || *l.add(1) != lock_tag() {
        return;
    }
    *l.add(2) -= 1;
    if *l.add(2) == 0 {
        *l.add(1) = 0;
        sys_lock_release(l);
    }
}

pub unsafe extern "C" fn sys_cond_signal(cond: *mut u32) -> i32 {
    // Waking every waiter is allowed for a signal (spurious wake-ups).
    sys_cond_broadcast(cond)
}

pub unsafe extern "C" fn sys_cond_broadcast(cond: *mut u32) -> i32 {
    if !cond.is_null() {
        word(cond).fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    0
}

const NEWLIB_ETIMEDOUT: i32 = 116;

unsafe fn cond_wait(
    cond: *mut u32,
    timeout_ns: u64,
    release: impl FnOnce(),
    reacquire: impl FnOnce(),
) -> i32 {
    if cond.is_null() {
        return 0;
    }
    let seen = word(cond).load(std::sync::atomic::Ordering::Acquire);
    release();
    let deadline = (timeout_ns != u64::MAX)
        .then(|| std::time::Instant::now() + std::time::Duration::from_nanos(timeout_ns));
    let woken = wait_until(deadline, || {
        word(cond).load(std::sync::atomic::Ordering::Acquire) != seen
    });
    reacquire();
    if woken {
        0
    } else {
        NEWLIB_ETIMEDOUT
    }
}

pub unsafe extern "C" fn sys_cond_wait(cond: *mut u32, lock: *mut u32, timeout_ns: u64) -> i32 {
    cond_wait(
        cond,
        timeout_ns,
        || sys_lock_release(lock),
        || sys_lock_acquire(lock),
    )
}

pub unsafe extern "C" fn sys_cond_wait_recursive(
    cond: *mut u32,
    l: *mut u32,
    timeout_ns: u64,
) -> i32 {
    // The whole recursion is released and restored, as libnx does.
    let depth = if l.is_null() { 0 } else { *l.add(2) };
    cond_wait(
        cond,
        timeout_ns,
        || {
            if !l.is_null() {
                *l.add(1) = 0;
                *l.add(2) = 0;
                sys_lock_release(l);
            }
        },
        || {
            if !l.is_null() {
                sys_lock_acquire(l);
                *l.add(1) = lock_tag();
                *l.add(2) = depth;
            }
        },
    )
}

/// One zeroed reent per thread (newlib keeps errno and stdio state there).
pub unsafe extern "C" fn sys_getreent() -> *mut libc::c_void {
    #[repr(C, align(64))]
    struct Reent([u8; 4096]);
    thread_local! { static REENT: *mut Reent = Box::into_raw(Box::new(Reent([0; 4096]))); }
    REENT.with(|r| *r as *mut libc::c_void)
}

pub unsafe extern "C" fn sys_exit(code: i32) {
    println!("[mod] __syscall_exit({}): exiting", code);
    std::process::exit(code);
}

/// The mods' thread-local keys: small indices onto host keys.
static TLS_KEYS: std::sync::Mutex<Vec<crate::platform::os::TlsKey>> = std::sync::Mutex::new(Vec::new());

fn tls_key(key: i32) -> Option<crate::platform::os::TlsKey> {
    usize::try_from(key)
        .ok()
        .and_then(|i| TLS_KEYS.lock().unwrap().get(i).copied())
}

pub unsafe extern "C" fn sys_tls_create(
    key_out: *mut i32,
    dtor: Option<unsafe extern "C" fn(*mut libc::c_void)>,
) -> i32 {
    // The destructor is guest code: the host calls it directly only where guest code runs natively. A lifted runtime
    // needs a host destructor that calls it through guest::call.
    #[cfg(not(nx_native))]
    let dtor = {
        let _ = dtor;
        None
    };
    let Ok(k) = crate::platform::os::tls_create(dtor) else {
        return -1;
    };
    let mut keys = TLS_KEYS.lock().unwrap();
    keys.push(k);
    if !key_out.is_null() {
        *key_out = (keys.len() - 1) as i32;
    }
    0
}

pub unsafe extern "C" fn sys_tls_delete(key: i32) {
    if let Some(k) = tls_key(key) {
        crate::platform::os::tls_delete(k);
    }
}

pub unsafe extern "C" fn sys_tls_get(key: i32) -> *mut libc::c_void {
    tls_key(key).map_or(std::ptr::null_mut(), crate::platform::os::tls_get)
}

pub unsafe extern "C" fn sys_tls_set(key: i32, val: *mut libc::c_void) -> i32 {
    tls_key(key).map_or(-1, |k| crate::platform::os::tls_set(k, val).map_or(-1, |()| 0))
}

#[cfg(test)]
mod newlib_tests {
    use super::*;

    #[test]
    fn locks_and_condition_variables() {
        unsafe {
            let mut m = [0u32; 3];
            sys_lock_acquire_recursive(m.as_mut_ptr());
            sys_lock_acquire_recursive(m.as_mut_ptr());
            assert_eq!(m[2], 2);
            sys_lock_release_recursive(m.as_mut_ptr());
            assert_ne!(m[0], 0);
            sys_lock_release_recursive(m.as_mut_ptr());
            assert_eq!(m, [0, 0, 0]);

            // A waiter wakes on broadcast; a timed wait without one times out, both with the lock held again.
            static mut LOCK: u32 = 0;
            static mut COND: u32 = 0;
            static mut FLAG: u32 = 0;
            let (lock, cond, flag) = (&raw mut LOCK, &raw mut COND, &raw mut FLAG);
            sys_lock_acquire(lock);
            assert_eq!(sys_cond_wait(cond, lock, 1_000_000), NEWLIB_ETIMEDOUT);
            assert_ne!(*lock, 0);
            let (lp, cp, fp) = (lock as usize, cond as usize, flag as usize);
            let t = std::thread::spawn(move || {
                sys_lock_acquire(lp as *mut u32);
                *(fp as *mut u32) = 1;
                sys_cond_broadcast(cp as *mut u32);
                sys_lock_release(lp as *mut u32);
            });
            while *flag == 0 {
                assert_eq!(sys_cond_wait(cond, lock, u64::MAX), 0);
            }
            sys_lock_release(lock);
            t.join().unwrap();
            assert_eq!(sys_lock_try_acquire(lock), 0);
            assert_eq!(sys_lock_try_acquire(lock), 1);
        }
    }
}
