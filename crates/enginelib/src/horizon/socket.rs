// nn::socket helpers that need no host socket: errno, byte order, address strings, and failing stubs.


pub(crate) unsafe extern "C" fn fail() -> i32 {
    -1
}

pub(crate) unsafe extern "C" fn get_last_errno() -> i32 {
    SOCKET_ERRNO.with(|c| c.get())
}

// Operations not backed by host sockets (crate::horizon::net) fail with Errno::ENetDown (100). Falling through to
// the sdk module would not fail cleanly: its IPC requests are written to the thread's Horizon IPC buffer, which is
// Darwin's TLS on this host (the reply port in slot 2 gets overwritten).
pub(crate) const SOCKET_ENETDOWN: i32 = 100;

thread_local! {
    pub(crate) static SOCKET_ERRNO: std::cell::Cell<i32> = const { std::cell::Cell::new(SOCKET_ENETDOWN) };
}

/// The errno the calling thread's next nn::socket::GetLastErrno returns.
pub(crate) fn set_socket_errno(e: i32) {
    SOCKET_ERRNO.with(|c| c.set(e));
}

/// A failed operation that returns a byte count (ssize_t): -1 in all of x0.
pub(crate) unsafe extern "C" fn fail_size() -> isize {
    -1
}

/// nn::socket::GetNameInfo: no names without a network (EAI_FAIL).
pub(crate) unsafe extern "C" fn get_name_info() -> i32 {
    4
}

/// nnsocketGetHostByNameWithOptions (gethostbyname): a hostent*, null when the name is not found (no network).
pub(crate) unsafe extern "C" fn get_host_by_name() -> *mut u8 {
    std::ptr::null_mut()
}

/// nnsocketSetLastErrno(errno).
pub(crate) unsafe extern "C" fn set_last_errno(e: i32) {
    set_socket_errno(e);
}

/// nn::socket::Initialize(const Config&): host sockets need no setup.
pub(crate) unsafe extern "C" fn initialize(_cfg: *const ()) -> u32 {
    0
}

/// nn::socket::Initialize(void* pool, size_t, size_t, int): the pool is the game's; host sockets do not use it.
pub(crate) unsafe extern "C" fn initialize_pool(
    _pool: *mut libc::c_void,
    _pool_size: usize,
    _alloc_pool_size: usize,
    _concurrency: i32,
) -> u32 {
    0
}

pub(crate) unsafe extern "C" fn finalize() -> u32 {
    0
}
