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

pub(crate) unsafe extern "C" fn inet_htonl(v: u32) -> u32 {
    v.to_be()
}

pub(crate) unsafe extern "C" fn inet_ntohl(v: u32) -> u32 {
    u32::from_be(v)
}

pub(crate) unsafe extern "C" fn inet_ntohs(v: u16) -> u16 {
    u16::from_be(v)
}

// Address families as nn::socket numbers them.
const AF_INET: i32 = 2;
const AF_INET6: i32 = 28;

/// nn::socket::InetPton(family, text, out): 1 and the address in network order, 0 for text that is not one, -1 for
/// another family.
pub(crate) unsafe extern "C" fn inet_pton(family: i32, src: *const std::ffi::c_char, dst: *mut u8) -> i32 {
    if src.is_null() || dst.is_null() {
        return 0;
    }
    let Ok(s) = std::ffi::CStr::from_ptr(src).to_str() else { return 0 };
    match family {
        AF_INET => s.parse::<std::net::Ipv4Addr>().map_or(0, |a| {
            std::ptr::copy_nonoverlapping(a.octets().as_ptr(), dst, 4);
            1
        }),
        AF_INET6 => s.parse::<std::net::Ipv6Addr>().map_or(0, |a| {
            std::ptr::copy_nonoverlapping(a.octets().as_ptr(), dst, 16);
            1
        }),
        _ => -1,
    }
}

/// nn::socket::InetNtop(family, address, out, size): `out`, or null when the family is unknown or `size` too small.
pub(crate) unsafe extern "C" fn inet_ntop(family: i32, src: *const u8, dst: *mut u8, size: u32) -> *mut u8 {
    if src.is_null() || dst.is_null() {
        return std::ptr::null_mut();
    }
    let text = match family {
        AF_INET => std::net::Ipv4Addr::from(*(src as *const [u8; 4])).to_string(),
        AF_INET6 => std::net::Ipv6Addr::from(*(src as *const [u8; 16])).to_string(),
        _ => return std::ptr::null_mut(),
    };
    if text.len() + 1 > size as usize {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), dst, text.len());
    *dst.add(text.len()) = 0;
    dst
}

/// nnsocketGetHostByNameWithOptions (gethostbyname): a hostent*, null when the name is not found (no network).
pub(crate) unsafe extern "C" fn get_host_by_name() -> *mut u8 {
    std::ptr::null_mut()
}

/// nnsocketSetLastErrno(errno).
pub(crate) unsafe extern "C" fn set_last_errno(e: i32) {
    set_socket_errno(e);
}
