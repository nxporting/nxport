// Real host networking behind nn::socket, so the game's sockets work (Among Us: the local-play listener, and online
// matchmaking over UDP/TCP). The Switch's nn::socket is a FreeBSD-style BSD socket API; this maps it onto the host's
// sockets (Winsock on Windows, libc elsewhere). Guest file descriptors are our own small ints in a table, so a guest
// fd never collides with a host handle (a Winsock SOCKET does not fit in the int the guest uses). Address structures
// and a few constants (option levels, poll flags) differ between the guest's BSD layout and the host, so each is
// translated at the boundary; errno is mapped to the Linux-ish values the games expect (ENETDOWN 100, as before).
//
// Enabled by default. --log-net traces every call and result for the bring-up.

use std::collections::HashMap;
use std::sync::Mutex;

use super::socket::set_socket_errno;

// ---- host socket handle ----

#[cfg(windows)]
mod sys {
    pub type Raw = usize; // SOCKET
    pub const INVALID: Raw = usize::MAX;
    pub const ERROR: i32 = -1;
    extern "system" {
        pub fn WSAStartup(version: u16, data: *mut u8) -> i32;
        pub fn socket(af: i32, ty: i32, proto: i32) -> Raw;
        pub fn bind(s: Raw, addr: *const u8, len: i32) -> i32;
        pub fn connect(s: Raw, addr: *const u8, len: i32) -> i32;
        pub fn listen(s: Raw, backlog: i32) -> i32;
        pub fn accept(s: Raw, addr: *mut u8, len: *mut i32) -> Raw;
        pub fn send(s: Raw, buf: *const u8, len: i32, flags: i32) -> i32;
        pub fn recv(s: Raw, buf: *mut u8, len: i32, flags: i32) -> i32;
        pub fn sendto(s: Raw, buf: *const u8, len: i32, flags: i32, to: *const u8, tolen: i32) -> i32;
        pub fn recvfrom(s: Raw, buf: *mut u8, len: i32, flags: i32, from: *mut u8, fromlen: *mut i32) -> i32;
        pub fn shutdown(s: Raw, how: i32) -> i32;
        pub fn closesocket(s: Raw) -> i32;
        pub fn ioctlsocket(s: Raw, cmd: i32, arg: *mut u32) -> i32;
        pub fn setsockopt(s: Raw, level: i32, opt: i32, val: *const u8, len: i32) -> i32;
        pub fn getsockopt(s: Raw, level: i32, opt: i32, val: *mut u8, len: *mut i32) -> i32;
        pub fn getsockname(s: Raw, addr: *mut u8, len: *mut i32) -> i32;
        pub fn getpeername(s: Raw, addr: *mut u8, len: *mut i32) -> i32;
        pub fn WSAPoll(fds: *mut WsaPollFd, n: u32, timeout: i32) -> i32;
        pub fn WSAGetLastError() -> i32;
        pub fn WSASetLastError(e: i32);
    }
    #[repr(C)]
    pub struct WsaPollFd {
        pub fd: Raw,
        pub events: i16,
        pub revents: i16,
    }
    pub const FIONBIO: i32 = -0x7FFB9982; // 0x8004667E
    // Winsock poll flags (differ from BSD).
    pub const POLLRDNORM: i16 = 0x0100;
    pub const POLLWRNORM: i16 = 0x0010;
    pub const POLLERR: i16 = 0x0001;
    pub const POLLHUP: i16 = 0x0002;
    pub const POLLNVAL: i16 = 0x0004;
    pub fn last_error() -> i32 {
        unsafe { WSAGetLastError() }
    }
    pub fn startup() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let mut data = [0u8; 512];
            unsafe { WSAStartup(0x0202, data.as_mut_ptr()) };
        });
    }
}

#[cfg(not(windows))]
mod sys {
    pub type Raw = i32; // fd
    pub const INVALID: Raw = -1;
    pub const ERROR: i32 = -1;
    use libc::{sockaddr, socklen_t};
    pub unsafe fn socket(af: i32, ty: i32, proto: i32) -> Raw {
        libc::socket(af, ty, proto)
    }
    pub unsafe fn bind(s: Raw, addr: *const u8, len: i32) -> i32 {
        libc::bind(s, addr as *const sockaddr, len as socklen_t)
    }
    pub unsafe fn connect(s: Raw, addr: *const u8, len: i32) -> i32 {
        libc::connect(s, addr as *const sockaddr, len as socklen_t)
    }
    pub unsafe fn listen(s: Raw, backlog: i32) -> i32 {
        libc::listen(s, backlog)
    }
    pub unsafe fn accept(s: Raw, addr: *mut u8, len: *mut i32) -> Raw {
        libc::accept(s, addr as *mut sockaddr, len as *mut socklen_t)
    }
    pub unsafe fn send(s: Raw, buf: *const u8, len: i32, flags: i32) -> i32 {
        libc::send(s, buf as *const libc::c_void, len as usize, flags) as i32
    }
    pub unsafe fn recv(s: Raw, buf: *mut u8, len: i32, flags: i32) -> i32 {
        libc::recv(s, buf as *mut libc::c_void, len as usize, flags) as i32
    }
    pub unsafe fn sendto(s: Raw, buf: *const u8, len: i32, flags: i32, to: *const u8, tolen: i32) -> i32 {
        libc::sendto(s, buf as *const libc::c_void, len as usize, flags, to as *const sockaddr, tolen as socklen_t) as i32
    }
    pub unsafe fn recvfrom(s: Raw, buf: *mut u8, len: i32, flags: i32, from: *mut u8, fromlen: *mut i32) -> i32 {
        libc::recvfrom(s, buf as *mut libc::c_void, len as usize, flags, from as *mut sockaddr, fromlen as *mut socklen_t) as i32
    }
    pub unsafe fn shutdown(s: Raw, how: i32) -> i32 {
        libc::shutdown(s, how)
    }
    pub unsafe fn setsockopt(s: Raw, level: i32, opt: i32, val: *const u8, len: i32) -> i32 {
        libc::setsockopt(s, level, opt, val as *const libc::c_void, len as socklen_t)
    }
    pub unsafe fn getsockopt(s: Raw, level: i32, opt: i32, val: *mut u8, len: *mut i32) -> i32 {
        libc::getsockopt(s, level, opt, val as *mut libc::c_void, len as *mut socklen_t)
    }
    pub unsafe fn getsockname(s: Raw, addr: *mut u8, len: *mut i32) -> i32 {
        libc::getsockname(s, addr as *mut sockaddr, len as *mut socklen_t)
    }
    pub unsafe fn getpeername(s: Raw, addr: *mut u8, len: *mut i32) -> i32 {
        libc::getpeername(s, addr as *mut sockaddr, len as *mut socklen_t)
    }
    pub unsafe fn closesocket(s: Raw) -> i32 {
        libc::close(s)
    }
    pub unsafe fn ioctlsocket(s: Raw, _cmd: i32, arg: *mut u32) -> i32 {
        // Non-blocking via fcntl.
        let f = libc::fcntl(s, libc::F_GETFL);
        if f < 0 {
            return -1;
        }
        let nf = if *arg != 0 { f | libc::O_NONBLOCK } else { f & !libc::O_NONBLOCK };
        libc::fcntl(s, libc::F_SETFL, nf)
    }
    pub unsafe fn WSAPoll(fds: *mut libc::pollfd, n: u32, timeout: i32) -> i32 {
        libc::poll(fds, n as libc::nfds_t, timeout)
    }
    pub type WsaPollFd = libc::pollfd;
    pub const FIONBIO: i32 = 0; // unused on Unix (ioctlsocket uses fcntl)
    pub const POLLRDNORM: i16 = libc::POLLIN;
    pub const POLLWRNORM: i16 = libc::POLLOUT;
    pub const POLLERR: i16 = libc::POLLERR;
    pub const POLLHUP: i16 = libc::POLLHUP;
    pub const POLLNVAL: i16 = libc::POLLNVAL;
    pub fn last_error() -> i32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }
    pub fn startup() {}
}

struct Entry {
    host: sys::Raw,
    nonblock: bool,
    /// An nn::socket::EventFd (Some(semaphore mode)), backed by a self-connected loopback UDP socket so it polls
    /// like any socket: each datagram is one 8-byte addend to the counter.
    event: Option<bool>,
}

static TABLE: Mutex<Option<Fds>> = Mutex::new(None);

struct Fds {
    next: i32,
    map: HashMap<i32, Entry>,
}

fn with_fds<R>(f: impl FnOnce(&mut Fds) -> R) -> R {
    let mut g = TABLE.lock().unwrap();
    let fds = g.get_or_insert_with(|| Fds { next: 3, map: HashMap::new() });
    f(fds)
}

fn trace() -> bool {
    crate::settings::try_get().is_some_and(|s| s.log.net)
}

macro_rules! log {
    ($($a:tt)*) => { if trace() { println!("[net] {}", format!($($a)*)); } };
}

fn insert(host: sys::Raw) -> i32 {
    with_fds(|fds| {
        let fd = fds.next;
        fds.next += 1;
        fds.map.insert(fd, Entry { host, nonblock: false, event: None });
        fd
    })
}

fn host_of(fd: i32) -> Option<sys::Raw> {
    with_fds(|fds| fds.map.get(&fd).map(|e| e.host))
}

// ---- errno ----

// Host error -> the Linux-ish Horizon errno the games read (ENETDOWN is 100 here, matching the previous stub).
fn map_errno(host: i32) -> i32 {
    #[cfg(windows)]
    {
        match host {
            10035 => 11,  // WSAEWOULDBLOCK -> EAGAIN/EWOULDBLOCK
            10036 => 115, // WSAEINPROGRESS -> EINPROGRESS
            10037 => 114, // WSAEALREADY -> EALREADY
            10056 => 106, // WSAEISCONN -> EISCONN
            10057 => 107, // WSAENOTCONN -> ENOTCONN
            10061 => 111, // WSAECONNREFUSED -> ECONNREFUSED
            10060 => 110, // WSAETIMEDOUT -> ETIMEDOUT
            10054 => 104, // WSAECONNRESET -> ECONNRESET
            10051 => 101, // WSAENETUNREACH -> ENETUNREACH
            10050 => 100, // WSAENETDOWN -> ENETDOWN
            10048 => 98,  // WSAEADDRINUSE -> EADDRINUSE
            10049 => 99,  // WSAEADDRNOTAVAIL -> EADDRNOTAVAIL
            10040 => 90,  // WSAEMSGSIZE -> EMSGSIZE
            10013 => 13,  // WSAEACCES -> EACCES
            10022 => 22,  // WSAEINVAL -> EINVAL
            10009 => 9,   // WSAEBADF -> EBADF
            _ => 5,       // EIO as a catch-all
        }
    }
    #[cfg(not(windows))]
    {
        // The games read Linux numbers. On Linux/Android the host errno already is one; Apple's BSD numbers differ for
        // most socket errors (EAGAIN 35, EINPROGRESS 36, ECONNREFUSED 61, ...), so map by name.
        match host {
            libc::EAGAIN => 11,
            libc::EINPROGRESS => 115,
            libc::EALREADY => 114,
            libc::EISCONN => 106,
            libc::ENOTCONN => 107,
            libc::ECONNREFUSED => 111,
            libc::ETIMEDOUT => 110,
            libc::ECONNRESET => 104,
            libc::ECONNABORTED => 103,
            libc::ENETUNREACH => 101,
            libc::EHOSTUNREACH => 113,
            libc::ENETDOWN => 100,
            libc::EADDRINUSE => 98,
            libc::EADDRNOTAVAIL => 99,
            libc::EMSGSIZE => 90,
            libc::ENOTSOCK => 88,
            libc::EDESTADDRREQ => 89,
            libc::EPROTOTYPE => 91,
            libc::ENOPROTOOPT => 92,
            libc::EPROTONOSUPPORT => 93,
            libc::EOPNOTSUPP => 95,
            libc::EAFNOSUPPORT => 97,
            libc::ENOBUFS => 105,
            libc::EPIPE => 32,
            libc::EINTR => 4,
            libc::EACCES => 13,
            libc::EINVAL => 22,
            libc::EBADF => 9,
            libc::EMFILE => 24,
            libc::ENFILE => 23,
            libc::EFAULT => 14,
            libc::ENOMEM => 12,
            _ => 5, // EIO, as on Windows
        }
    }
}

// ---- MSG_* flags ----
// Guest (FreeBSD) send/recv flag bits. OOB / PEEK / DONTROUTE are the same everywhere; WAITALL and DONTWAIT are not
// (Linux 0x100 / 0x40, Winsock 0x8 / none). Bits with no meaning for these calls on a host (EOR, TRUNC, CTRUNC,
// NOSIGNAL, ...) are dropped. Horizon has no signals, so a send to a closed peer must never raise SIGPIPE: Linux sends
// carry MSG_NOSIGNAL, Apple sockets get SO_NOSIGPIPE when made (no_sigpipe), Windows has no SIGPIPE.
const G_MSG_OOB: i32 = 0x1;
const G_MSG_PEEK: i32 = 0x2;
const G_MSG_DONTROUTE: i32 = 0x4;
const G_MSG_WAITALL: i32 = 0x40;
const G_MSG_DONTWAIT: i32 = 0x80;

/// Guest MSG_* -> (host flags, emulate DONTWAIT). Winsock has no MSG_DONTWAIT, so there the caller makes the one call
/// non-blocking itself; elsewhere the host flag does it.
fn host_msg_flags(g: i32, send: bool) -> (i32, bool) {
    #[cfg(windows)]
    let (oob, peek, dontroute, waitall, dontwait) = (0x1, 0x2, 0x4, 0x8, 0);
    #[cfg(not(windows))]
    let (oob, peek, dontroute, waitall, dontwait) =
        (libc::MSG_OOB, libc::MSG_PEEK, libc::MSG_DONTROUTE, libc::MSG_WAITALL, libc::MSG_DONTWAIT);
    let mut h = 0;
    if g & G_MSG_OOB != 0 {
        h |= oob;
    }
    if g & G_MSG_DONTROUTE != 0 {
        h |= dontroute;
    }
    if !send {
        // PEEK and WAITALL are receive flags; a host may reject them on a send.
        if g & G_MSG_PEEK != 0 {
            h |= peek;
        }
        if g & G_MSG_WAITALL != 0 {
            h |= waitall;
        }
    }
    h |= if g & G_MSG_DONTWAIT != 0 { dontwait } else { 0 };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if send {
        h |= libc::MSG_NOSIGNAL;
    }
    (h, cfg!(windows) && g & G_MSG_DONTWAIT != 0)
}

/// Run one send/recv-family call with the guest's MSG_* flags translated. None: `fd` is not a socket.
unsafe fn with_msg_flags(fd: i32, guest: i32, send: bool, call: impl FnOnce(sys::Raw, i32) -> i32) -> Option<i32> {
    let (h, nonblock) = with_fds(|fds| fds.map.get(&fd).map(|e| (e.host, e.nonblock)))?;
    #[allow(unused_mut)]
    let (mut flags, emulate_dontwait) = host_msg_flags(guest, send);
    #[cfg(windows)]
    {
        // FreeBSD returns one datagram for WAITALL on a datagram socket; Winsock fails it (WSAEOPNOTSUPP). SO_TYPE
        // is read only on this rare path.
        if flags & 0x8 != 0 {
            let (mut ty, mut len) = (0i32, 4i32);
            if sys::getsockopt(h, 0xffff, 0x1008, &mut ty as *mut i32 as *mut u8, &mut len) == 0 && ty == 2 {
                flags &= !0x8;
            }
        }
        if emulate_dontwait && !nonblock {
            // Non-blocking for this call only, then back to blocking; a call already waiting on another thread is
            // not affected (Winsock applies the mode to calls made after it).
            let mut on = 1u32;
            sys::ioctlsocket(h, sys::FIONBIO, &mut on);
            let r = call(h, flags);
            let e = sys::last_error();
            let mut off = 0u32;
            sys::ioctlsocket(h, sys::FIONBIO, &mut off);
            sys::WSASetLastError(e);
            return Some(r);
        }
    }
    let _ = (emulate_dontwait, nonblock);
    Some(call(h, flags))
}

/// Apple: a socket must not raise SIGPIPE (see MSG_* flags above).
#[allow(unused_variables)]
unsafe fn no_sigpipe(h: sys::Raw) {
    #[cfg(target_vendor = "apple")]
    {
        let one: libc::c_int = 1;
        libc::setsockopt(h, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, &one as *const _ as *const libc::c_void, 4);
    }
}

fn fail_errno() -> i32 {
    let e = map_errno(sys::last_error());
    set_socket_errno(e);
    e
}

// ---- sockaddr translation ----
// Guest BSD sockaddr_in: u8 sin_len; u8 sin_family(AF_INET=2); u16 sin_port(net order); u32 sin_addr(net order);
// u8 sin_zero[8]. 16 bytes. Host sockaddr_in: u16 sin_family; u16 sin_port(net); u32 sin_addr(net); u8 zero[8].

const AF_INET: u8 = 2;

/// Guest sockaddr -> host sockaddr_in bytes (16). Returns None if not AF_INET.
unsafe fn guest_to_host_addr(addr: *const u8, len: i32) -> Option<[u8; 16]> {
    if addr.is_null() || len < 8 {
        return None;
    }
    // FreeBSD sockaddr_in is {sin_len, sin_family, ...} (family in byte 1); a Linux-style u16 family would put it in
    // byte 0. Either way the port and address are at the same offsets, so accept AF_INET in either byte.
    let b0 = *addr.add(0);
    let b1 = *addr.add(1);
    if b1 != AF_INET && b0 != AF_INET {
        log!("addr: unsupported family (bytes {b0},{b1})");
        return None;
    }
    let port = [*addr.add(2), *addr.add(3)];
    let ip = [*addr.add(4), *addr.add(5), *addr.add(6), *addr.add(7)];
    let mut h = [0u8; 16];
    #[cfg(target_vendor = "apple")]
    {
        h[0] = 16; // BSD sockaddr_in: {sin_len, sin_family}
        h[1] = libc::AF_INET as u8;
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        h[0] = AF_INET; // Winsock/Linux: u16 little-endian sin_family
        h[1] = 0;
    }
    h[2] = port[0];
    h[3] = port[1];
    h[4..8].copy_from_slice(&ip);
    Some(h)
}

/// Host sockaddr_in bytes -> guest sockaddr at `out`, writing *outlen. 16-byte guest layout.
unsafe fn host_to_guest_addr(host: &[u8; 16], out: *mut u8, outlen: *mut i32) {
    if out.is_null() {
        return;
    }
    let cap = if outlen.is_null() { 16 } else { (*outlen).max(0) as usize };
    let mut g = [0u8; 16];
    g[0] = 16; // sin_len
    g[1] = AF_INET;
    g[2] = host[2]; // port (net order, same bytes)
    g[3] = host[3];
    g[4..8].copy_from_slice(&host[4..8]); // addr
    let n = cap.min(16);
    std::ptr::copy_nonoverlapping(g.as_ptr(), out, n);
    if !outlen.is_null() {
        *outlen = 16;
    }
}

// ---- option level/name translation (guest BSD -> host) ----

fn host_level(level: i32) -> i32 {
    // BSD/Winsock SOL_SOCKET = 0xffff; Linux = 1. IPPROTO_* are the same (IP=0, TCP=6, UDP=17).
    #[cfg(not(windows))]
    {
        if level == 0xffff {
            return libc::SOL_SOCKET;
        }
    }
    level
}

fn host_sockopt(level: i32, opt: i32) -> i32 {
    let _ = level;
    // On Linux the SO_* names under SOL_SOCKET differ from BSD; translate the common ones. On Windows they match BSD.
    #[cfg(not(windows))]
    {
        if level == 0xffff {
            return match opt {
                0x0004 => libc::SO_REUSEADDR,
                0x0020 => libc::SO_BROADCAST,
                0x0200 => libc::SO_REUSEPORT,
                0x0080 => libc::SO_LINGER,
                0x0100 => libc::SO_KEEPALIVE,
                0x1001 => libc::SO_SNDBUF,
                0x1002 => libc::SO_RCVBUF,
                0x1007 => libc::SO_ERROR,
                0x1008 => libc::SO_TYPE,
                _ => opt,
            };
        }
    }
    opt
}

// ---- poll flag translation ----

fn host_poll_events(guest: i16) -> i16 {
    // Guest BSD: POLLIN=0x1, POLLPRI=0x2, POLLOUT=0x4.
    let mut h = 0i16;
    if guest & 0x1 != 0 {
        h |= sys::POLLRDNORM;
    }
    if guest & 0x4 != 0 {
        h |= sys::POLLWRNORM;
    }
    h
}

fn guest_poll_revents(host: i16) -> i16 {
    let mut g = 0i16;
    if host & sys::POLLRDNORM != 0 {
        g |= 0x1; // POLLIN
    }
    if host & sys::POLLWRNORM != 0 {
        g |= 0x4; // POLLOUT
    }
    if host & sys::POLLERR != 0 {
        g |= 0x8; // POLLERR
    }
    if host & sys::POLLHUP != 0 {
        g |= 0x10; // POLLHUP
    }
    if host & sys::POLLNVAL != 0 {
        g |= 0x20; // POLLNVAL
    }
    g
}

// ---- operations ----

pub unsafe extern "C" fn socket(domain: i32, ty: i32, proto: i32) -> i32 {
    sys::startup();
    // AF_INET=2, SOCK_STREAM=1, SOCK_DGRAM=2 match the host. Pass through.
    let h = sys::socket(domain, ty, proto);
    if h == sys::INVALID {
        let e = fail_errno();
        log!("socket(dom={domain}, ty={ty}, proto={proto}) -> fail errno {e}");
        return -1;
    }
    no_sigpipe(h);
    let fd = insert(h);
    log!("socket(dom={domain}, ty={ty}, proto={proto}) -> fd {fd}");
    fd
}

pub unsafe extern "C" fn bind(fd: i32, addr: *const u8, len: i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    let Some(ha) = guest_to_host_addr(addr, len) else {
        set_socket_errno(22);
        log!("bind(fd={fd}) bad addr");
        return -1;
    };
    let r = sys::bind(h, ha.as_ptr(), 16);
    if r == sys::ERROR {
        let e = fail_errno();
        log!("bind(fd={fd}) -> fail errno {e}");
        return -1;
    }
    log!("bind(fd={fd}, {}.{}.{}.{}:{}) -> ok", ha[4], ha[5], ha[6], ha[7], u16::from_be_bytes([ha[2], ha[3]]));
    0
}

pub unsafe extern "C" fn connect(fd: i32, addr: *const u8, len: i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    let Some(ha) = guest_to_host_addr(addr, len) else {
        set_socket_errno(22);
        return -1;
    };
    let r = sys::connect(h, ha.as_ptr(), 16);
    if r == sys::ERROR {
        let e = fail_errno();
        log!("connect(fd={fd}, {}.{}.{}.{}:{}) -> errno {e}", ha[4], ha[5], ha[6], ha[7], u16::from_be_bytes([ha[2], ha[3]]));
        return -1;
    }
    log!("connect(fd={fd}) -> ok");
    0
}

pub unsafe extern "C" fn listen(fd: i32, backlog: i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    if sys::listen(h, backlog) == sys::ERROR {
        let e = fail_errno();
        log!("listen(fd={fd}) -> errno {e}");
        return -1;
    }
    log!("listen(fd={fd}, {backlog}) -> ok");
    0
}

pub unsafe extern "C" fn accept(fd: i32, addr: *mut u8, addrlen: *mut i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    let mut hb = [0u8; 16];
    let mut hl = 16i32;
    let nh = sys::accept(h, hb.as_mut_ptr(), &mut hl);
    if nh == sys::INVALID {
        let e = fail_errno();
        log!("accept(fd={fd}) -> errno {e}");
        return -1;
    }
    if !addr.is_null() {
        host_to_guest_addr(&hb, addr, addrlen);
    }
    no_sigpipe(nh);
    let nfd = insert(nh);
    log!("accept(fd={fd}) -> fd {nfd}");
    nfd
}

pub unsafe extern "C" fn send(fd: i32, buf: *const u8, len: usize, flags: i32) -> isize {
    let Some(r) = with_msg_flags(fd, flags, true, |h, f| sys::send(h, buf, len as i32, f)) else {
        set_socket_errno(9);
        return -1;
    };
    if r == sys::ERROR {
        let e = fail_errno();
        log!("send(fd={fd}, {len}) -> errno {e}");
        return -1;
    }
    log!("send(fd={fd}, {len}) -> {r}");
    r as isize
}

pub unsafe extern "C" fn recv(fd: i32, buf: *mut u8, len: usize, flags: i32) -> isize {
    let Some(r) = with_msg_flags(fd, flags, false, |h, f| sys::recv(h, buf, len as i32, f)) else {
        set_socket_errno(9);
        return -1;
    };
    if r == sys::ERROR {
        let e = fail_errno();
        log!("recv(fd={fd}, {len}) -> errno {e}");
        return -1;
    }
    log!("recv(fd={fd}, {len}) -> {r}");
    r as isize
}

pub unsafe extern "C" fn sendto(fd: i32, buf: *const u8, len: usize, flags: i32, to: *const u8, tolen: i32) -> isize {
    let ha = guest_to_host_addr(to, tolen);
    let (p, l) = match &ha {
        Some(a) => (a.as_ptr(), 16),
        None => (std::ptr::null(), 0),
    };
    let Some(r) = with_msg_flags(fd, flags, true, |h, f| sys::sendto(h, buf, len as i32, f, p, l)) else {
        set_socket_errno(9);
        return -1;
    };
    if r == sys::ERROR {
        let e = fail_errno();
        log!("sendto(fd={fd}, {len}) -> errno {e}");
        return -1;
    }
    log!("sendto(fd={fd}, {len}) -> {r}");
    r as isize
}

pub unsafe extern "C" fn recvfrom(fd: i32, buf: *mut u8, len: usize, flags: i32, from: *mut u8, fromlen: *mut i32) -> isize {
    let mut hb = [0u8; 16];
    let mut hl = 16i32;
    let Some(r) = with_msg_flags(fd, flags, false, |h, f| sys::recvfrom(h, buf, len as i32, f, hb.as_mut_ptr(), &mut hl)) else {
        set_socket_errno(9);
        return -1;
    };
    if r == sys::ERROR {
        let e = fail_errno();
        log!("recvfrom(fd={fd}, {len}) -> errno {e}");
        return -1;
    }
    if !from.is_null() {
        host_to_guest_addr(&hb, from, fromlen);
    }
    log!("recvfrom(fd={fd}, {len}) -> {r}");
    r as isize
}

pub unsafe extern "C" fn shutdown(fd: i32, how: i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    if sys::shutdown(h, how) == sys::ERROR {
        fail_errno();
        return -1;
    }
    0
}

pub unsafe extern "C" fn close(fd: i32) -> i32 {
    let host = with_fds(|fds| fds.map.remove(&fd).map(|e| e.host));
    match host {
        Some(h) => {
            sys::closesocket(h);
            log!("close(fd={fd})");
            0
        }
        None => {
            set_socket_errno(9);
            -1
        }
    }
}

pub unsafe extern "C" fn setsockopt(fd: i32, level: i32, opt: i32, val: *const u8, len: i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    // Winsock has no SO_REUSEPORT (BSD 0x200); its SO_REUSEADDR already lets sockets share a port, which is what
    // the guest asks for, so the option is accepted as set.
    #[cfg(windows)]
    if level == 0xffff && opt == 0x200 {
        log!("setsockopt(fd={fd}, SO_REUSEPORT) -> ok (Winsock: covered by SO_REUSEADDR)");
        return 0;
    }
    if sys::setsockopt(h, host_level(level), host_sockopt(level, opt), val, len) == sys::ERROR {
        let e = fail_errno();
        log!("setsockopt(fd={fd}, lvl={level:#x}, opt={opt:#x}) -> errno {e}");
        return -1;
    }
    log!("setsockopt(fd={fd}, lvl={level:#x}, opt={opt:#x}) -> ok");
    0
}

pub unsafe extern "C" fn getsockopt(fd: i32, level: i32, opt: i32, val: *mut u8, len: *mut i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    if sys::getsockopt(h, host_level(level), host_sockopt(level, opt), val, len) == sys::ERROR {
        fail_errno();
        return -1;
    }
    // SO_ERROR (guest SOL_SOCKET 0xffff / SO_ERROR 0x1007) returns the socket's pending error as an int; the host
    // writes a HOST error code, but the game reads it as a Horizon errno, so translate the value in place.
    if level == 0xffff && opt == 0x1007 && !val.is_null() && !len.is_null() && *len >= 4 {
        let host_err = i32::from_ne_bytes(*(val as *const [u8; 4]));
        let mapped = if host_err == 0 { 0 } else { map_errno(host_err) };
        std::ptr::copy_nonoverlapping(mapped.to_ne_bytes().as_ptr(), val, 4);
    }
    0
}

pub unsafe extern "C" fn getsockname(fd: i32, addr: *mut u8, addrlen: *mut i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    let mut hb = [0u8; 16];
    let mut hl = 16i32;
    if sys::getsockname(h, hb.as_mut_ptr(), &mut hl) == sys::ERROR {
        let e = fail_errno();
        log!("getsockname(fd={fd}) -> errno {e}");
        return -1;
    }
    host_to_guest_addr(&hb, addr, addrlen);
    log!("getsockname(fd={fd}) -> {}.{}.{}.{}:{}", hb[4], hb[5], hb[6], hb[7], u16::from_be_bytes([hb[2], hb[3]]));
    0
}

/// GetPeerName(fd, sockaddr*, socklen_t*): the address a connected socket's peer has.
pub unsafe extern "C" fn getpeername(fd: i32, addr: *mut u8, addrlen: *mut i32) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    let mut hb = [0u8; 16];
    let mut hl = 16i32;
    if sys::getpeername(h, hb.as_mut_ptr(), &mut hl) == sys::ERROR {
        let e = fail_errno();
        log!("getpeername(fd={fd}) -> errno {e}");
        return -1;
    }
    host_to_guest_addr(&hb, addr, addrlen);
    0
}

/// Fcntl(fd, cmd, arg): only F_GETFL (3) / F_SETFL (4) with O_NONBLOCK (0x4), as the games use.
pub unsafe extern "C" fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32 {
    let host = with_fds(|fds| fds.map.get(&fd).map(|e| (e.host, e.nonblock)));
    let Some((h, nb)) = host else {
        set_socket_errno(9);
        return -1;
    };
    match cmd {
        3 => {
            // F_GETFL: report O_NONBLOCK if set.
            if nb {
                0x4
            } else {
                0
            }
        }
        4 => {
            let want = arg & 0x4 != 0;
            let mut on: u32 = want as u32;
            if sys::ioctlsocket(h, sys::FIONBIO, &mut on) == sys::ERROR {
                let e = fail_errno();
                log!("fcntl set nonblock -> errno {e}");
                return -1;
            }
            with_fds(|fds| {
                if let Some(e) = fds.map.get_mut(&fd) {
                    e.nonblock = want;
                }
            });
            log!("fcntl(fd={fd}) nonblock={want}");
            0
        }
        _ => {
            // Only F_GETFL / F_SETFL exist for nn::socket::Fcntl.
            log!("fcntl(fd={fd}, cmd={cmd}) -> EINVAL");
            set_socket_errno(22);
            -1
        }
    }
}

/// Read(fd, buf, len): recv with no flags.
pub unsafe extern "C" fn read(fd: i32, buf: *mut u8, len: usize) -> isize {
    recv(fd, buf, len, 0)
}

/// Write(fd, buf, len): send with no flags.
pub unsafe extern "C" fn write(fd: i32, buf: *const u8, len: usize) -> isize {
    send(fd, buf, len, 0)
}

/// Poll(pollfd* {int fd; i16 events; i16 revents}, nfds, timeout_ms).
pub unsafe extern "C" fn poll(fds_ptr: *mut u8, nfds: usize, timeout: i32) -> i32 {
    if fds_ptr.is_null() || nfds == 0 {
        return 0;
    }
    let n = nfds.min(1024);
    // POSIX: an entry with a negative fd is ignored (revents 0); an fd that is not an open socket reports POLLNVAL
    // (BSD 0x20) and counts as ready. Only real sockets go to the host poll.
    let mut host: Vec<sys::WsaPollFd> = Vec::with_capacity(n);
    let mut slot: Vec<usize> = Vec::with_capacity(n);
    let stride = 8usize; // int fd(4) + i16 events(2) + i16 revents(2)
    let mut invalid = 0i32;
    for i in 0..n {
        let base = fds_ptr.add(i * stride);
        let gfd = i32::from_ne_bytes(*(base as *const [u8; 4]));
        let events = i16::from_ne_bytes(*(base.add(4) as *const [u8; 2]));
        let rev: i16 = if gfd < 0 {
            0
        } else if let Some(hh) = host_of(gfd) {
            host.push(sys::WsaPollFd { fd: hh, events: host_poll_events(events), revents: 0 });
            slot.push(i);
            0
        } else {
            invalid += 1;
            log!("poll: fd {gfd} (events {events:#x}) is not an open socket -> POLLNVAL");
            0x20
        };
        std::ptr::copy_nonoverlapping(rev.to_ne_bytes().as_ptr(), base.add(6), 2);
    }
    if host.is_empty() {
        // Nothing to wait on: wait out the timeout unless an entry is already invalid, as a host poll would.
        if invalid == 0 && timeout != 0 {
            if timeout < 0 {
                // An infinite wait on no sockets never returns.
                log!("poll(n={n}, no sockets, infinite timeout): blocks for good");
                loop {
                    std::thread::park();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(timeout as u64));
        }
        log!("poll(n={n}, no sockets, timeout={timeout}) -> {invalid}");
        return invalid;
    }
    let r = sys::WSAPoll(host.as_mut_ptr(), host.len() as u32, if invalid > 0 { 0 } else { timeout });
    if r == sys::ERROR {
        let e = fail_errno();
        log!("poll(n={n}) -> errno {e}");
        return -1;
    }
    for (h, &i) in host.iter().zip(&slot) {
        let base = fds_ptr.add(i * stride);
        let rev = guest_poll_revents(h.revents);
        std::ptr::copy_nonoverlapping(rev.to_ne_bytes().as_ptr(), base.add(6), 2);
    }
    let r = r + invalid;
    log!("poll(n={n}, timeout={timeout}) -> {r}");
    r
}

// ---- nn::socket::EventFd ----
// A counter the guest polls next to its sockets (Unity wakes its socket poll with one). Backed by a UDP socket bound
// to 127.0.0.1 and connected to itself: EventFdWrite sends the addend as one 8-byte datagram, so POLLIN means a
// nonzero counter. EventFdRead takes one datagram (waiting unless non-blocking) and, outside semaphore mode, every
// other one already queued, returning the sum; in semaphore mode it returns 1 and sends back the rest.

const EVENTFD_SEMAPHORE: u32 = 1;

unsafe fn loopback_self_socket() -> Option<sys::Raw> {
    let h = sys::socket(AF_INET as i32, 2, 17);
    if h == sys::INVALID {
        return None;
    }
    let guest_lo = [16u8, AF_INET, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    let ha = guest_to_host_addr(guest_lo.as_ptr(), 16)?;
    let mut bound = [0u8; 16];
    let mut blen = 16i32;
    if sys::bind(h, ha.as_ptr(), 16) == sys::ERROR
        || sys::getsockname(h, bound.as_mut_ptr(), &mut blen) == sys::ERROR
        || sys::connect(h, bound.as_ptr(), blen) == sys::ERROR
    {
        sys::closesocket(h);
        return None;
    }
    Some(h)
}

unsafe fn readable_now(h: sys::Raw) -> bool {
    let mut p = sys::WsaPollFd { fd: h, events: sys::POLLRDNORM, revents: 0 };
    sys::WSAPoll(&mut p, 1, 0) > 0 && p.revents & sys::POLLRDNORM != 0
}

/// EventFd(initval, flags) -> fd.
pub unsafe extern "C" fn event_fd(init: u64, flags: u32) -> i32 {
    sys::startup();
    let Some(h) = loopback_self_socket() else {
        let e = fail_errno();
        log!("eventfd(init={init}, flags={flags:#x}) -> fail errno {e}");
        return -1;
    };
    if init != 0 {
        sys::send(h, init.to_ne_bytes().as_ptr(), 8, 0);
    }
    let semaphore = flags & EVENTFD_SEMAPHORE != 0;
    // Non-blocking is O_NONBLOCK (0x4), as for fcntl; reads check it before waiting (the socket stays blocking).
    let nonblock = flags & 0x4 != 0;
    let fd = with_fds(|fds| {
        let fd = fds.next;
        fds.next += 1;
        fds.map.insert(fd, Entry { host: h, nonblock, event: Some(semaphore) });
        fd
    });
    log!("eventfd(init={init}, flags={flags:#x}) -> fd {fd}");
    fd
}

/// EventFdWrite(fd, value) -> 0 or -1.
pub unsafe extern "C" fn event_fd_write(fd: i32, value: u64) -> i32 {
    let Some(h) = host_of(fd) else {
        set_socket_errno(9);
        return -1;
    };
    if value == 0 {
        return 0;
    }
    if sys::send(h, value.to_ne_bytes().as_ptr(), 8, 0) != 8 {
        let e = fail_errno();
        log!("eventfd_write(fd={fd}) -> errno {e}");
        return -1;
    }
    0
}

/// EventFdRead(fd, *value) -> 0 or -1 (EAGAIN when non-blocking and the counter is zero).
pub unsafe extern "C" fn event_fd_read(fd: i32, out: *mut u64) -> i32 {
    let Some((h, nonblock, semaphore)) =
        with_fds(|fds| fds.map.get(&fd).and_then(|e| e.event.map(|s| (e.host, e.nonblock, s))))
    else {
        set_socket_errno(9);
        return -1;
    };
    let mut buf = [0u8; 8];
    // The socket itself stays blocking unless the guest made the fd non-blocking (fcntl sets FIONBIO on it).
    if nonblock && !readable_now(h) {
        set_socket_errno(11);
        return -1;
    }
    if sys::recv(h, buf.as_mut_ptr(), 8, 0) != 8 {
        let e = fail_errno();
        log!("eventfd_read(fd={fd}) -> errno {e}");
        return -1;
    }
    let mut total = u64::from_ne_bytes(buf);
    if semaphore {
        if total > 1 {
            sys::send(h, (total - 1).to_ne_bytes().as_ptr(), 8, 0);
        }
        total = 1;
    } else {
        while readable_now(h) && sys::recv(h, buf.as_mut_ptr(), 8, 0) == 8 {
            total = total.wrapping_add(u64::from_ne_bytes(buf));
        }
    }
    if !out.is_null() {
        *out = total;
    }
    0
}

// ---- name lookup (nn::socket::GetAddrInfo) ----
// Guest addrinfo (FreeBSD layout, aarch64): i32 flags, family, socktype, protocol; u32 addrlen; (pad 4);
// char* canonname @24; sockaddr* addr @32; addrinfo* next @40. 48 bytes. Guest pointers are host pointers here.
// Results are IPv4 only (the socket layer translates AF_INET only). Each node is one allocation: the 48-byte header
// followed by its 16-byte sockaddr_in, so FreeAddrInfo frees the chain node by node.

const AI_SIZE: usize = 48;
const AI_NODE: usize = AI_SIZE + 16;
const EAI_NONAME: i32 = 8; // FreeBSD
const EAI_FAMILY: i32 = 5;

unsafe fn cstr(p: *const u8) -> Option<String> {
    if p.is_null() {
        return None;
    }
    Some(std::ffi::CStr::from_ptr(p as *const std::ffi::c_char).to_string_lossy().into_owned())
}

pub unsafe extern "C" fn get_addr_info(node: *const u8, svc: *const u8, hints: *const u8, out: *mut *mut u8) -> i32 {
    if out.is_null() {
        return EAI_NONAME;
    }
    *out = std::ptr::null_mut();
    let (mut family, mut socktype, mut protocol, mut flags) = (0i32, 0i32, 0i32, 0i32);
    if !hints.is_null() {
        let h = hints as *const i32;
        flags = *h;
        family = *h.add(1);
        socktype = *h.add(2);
        protocol = *h.add(3);
    }
    if family != 0 && family != AF_INET as i32 {
        log!("getaddrinfo: family {family} -> EAI_FAMILY");
        return EAI_FAMILY;
    }
    let host = cstr(node);
    let port: u16 = cstr(svc).and_then(|s| s.parse().ok()).unwrap_or(0);
    const AI_PASSIVE: i32 = 1;
    let ips: Vec<[u8; 4]> = match &host {
        None => vec![if flags & AI_PASSIVE != 0 { [0, 0, 0, 0] } else { [127, 0, 0, 1] }],
        Some(h) => {
            use std::net::ToSocketAddrs;
            match (h.as_str(), port).to_socket_addrs() {
                Ok(it) => it
                    .filter_map(|a| match a {
                        std::net::SocketAddr::V4(v) => Some(v.ip().octets()),
                        _ => None,
                    })
                    .collect(),
                Err(e) => {
                    log!("getaddrinfo({h}) -> {e}");
                    Vec::new()
                }
            }
        }
    };
    if ips.is_empty() {
        return EAI_NONAME;
    }
    // One entry per address and socket type (a zero socktype gives stream+dgram, as libc does).
    let kinds: Vec<(i32, i32)> = if socktype != 0 { vec![(socktype, protocol)] } else { vec![(1, 6), (2, 17)] };
    let mut head: *mut u8 = std::ptr::null_mut();
    let mut tail: *mut u8 = std::ptr::null_mut();
    for ip in &ips {
        for &(st, pr) in &kinds {
            let layout = std::alloc::Layout::from_size_align(AI_NODE, 8).unwrap();
            let p = std::alloc::alloc_zeroed(layout);
            let w = p as *mut i32;
            *w.add(1) = AF_INET as i32;
            *w.add(2) = st;
            *w.add(3) = pr;
            *(p.add(16) as *mut u32) = 16;
            let sa = p.add(AI_SIZE);
            *sa = 16;
            *sa.add(1) = AF_INET;
            std::ptr::copy_nonoverlapping(port.to_be_bytes().as_ptr(), sa.add(2), 2);
            std::ptr::copy_nonoverlapping(ip.as_ptr(), sa.add(4), 4);
            *(p.add(32) as *mut *mut u8) = sa;
            if tail.is_null() {
                head = p;
            } else {
                *(tail.add(40) as *mut *mut u8) = p;
            }
            tail = p;
        }
    }
    log!("getaddrinfo({:?}, port {port}) -> {:?}", host, ips);
    *out = head;
    0
}

pub unsafe extern "C" fn free_addr_info(mut ai: *mut u8) {
    let layout = std::alloc::Layout::from_size_align(AI_NODE, 8).unwrap();
    while !ai.is_null() {
        let next = *(ai.add(40) as *const *mut u8);
        std::alloc::dealloc(ai, layout);
        ai = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msg_flags_translate() {
        assert_eq!(host_msg_flags(0, false), (0, false));
        let (peek, _) = host_msg_flags(G_MSG_PEEK, false);
        assert_eq!(peek, 0x2);
        // PEEK / WAITALL are receive-only; DONTWAIT is native except on Windows.
        assert_eq!(host_msg_flags(G_MSG_PEEK | G_MSG_WAITALL, true).0 & 0x2, 0);
        #[cfg(windows)]
        {
            assert_eq!(host_msg_flags(G_MSG_WAITALL, false), (0x8, false));
            assert_eq!(host_msg_flags(G_MSG_DONTWAIT, false), (0, true));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(host_msg_flags(G_MSG_WAITALL, false).0, libc::MSG_WAITALL);
            assert_eq!(host_msg_flags(G_MSG_DONTWAIT, false), (libc::MSG_DONTWAIT, false));
        }
    }

    #[test]
    fn errno_would_block_is_linux_eagain() {
        #[cfg(windows)]
        assert_eq!(map_errno(10035), 11);
        #[cfg(not(windows))]
        assert_eq!(map_errno(libc::EAGAIN), 11);
    }

    /// A connected TCP socket reports its peer's address (here a host listener on loopback).
    #[test]
    fn tcp_peer_name() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port().to_be_bytes();
        unsafe {
            let fd = socket(2, 1, 0);
            assert!(fd >= 0);
            let a = [16u8, 2, port[0], port[1], 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(connect(fd, a.as_ptr(), 16), 0);
            let (mut peer, mut len) = ([0u8; 16], 16i32);
            assert_eq!(getpeername(fd, peer.as_mut_ptr(), &mut len), 0);
            assert_eq!(&peer[1..8], &a[1..8]);
            assert_eq!(close(fd), 0);
            assert_eq!(getpeername(fd, peer.as_mut_ptr(), &mut len), -1);
        }
    }

    /// Loopback UDP through the guest entry points: PEEK leaves the datagram queued, DONTWAIT on an empty blocking
    /// socket fails with EAGAIN (11) instead of blocking.
    #[test]
    fn udp_peek_and_dontwait() {
        unsafe {
            let fd = socket(2, 2, 0);
            assert!(fd >= 0);
            let mut a = [16u8, 2, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(bind(fd, a.as_ptr(), 16), 0);
            let mut alen = 16i32;
            assert_eq!(getsockname(fd, a.as_mut_ptr(), &mut alen), 0);
            assert_eq!(sendto(fd, b"hi!".as_ptr(), 3, 0, a.as_ptr(), 16), 3);
            let mut buf = [0u8; 8];
            assert_eq!(recv(fd, buf.as_mut_ptr(), 8, G_MSG_PEEK), 3);
            assert_eq!(recv(fd, buf.as_mut_ptr(), 8, 0), 3);
            assert_eq!(&buf[..3], b"hi!");
            assert_eq!(recv(fd, buf.as_mut_ptr(), 8, G_MSG_DONTWAIT), -1);
            assert_eq!(super::super::socket::get_last_errno(), 11);
            // WAITALL on a datagram socket returns the one datagram (FreeBSD), not an error.
            assert_eq!(sendto(fd, b"x".as_ptr(), 1, 0, a.as_ptr(), 16), 1);
            assert_eq!(recv(fd, buf.as_mut_ptr(), 8, G_MSG_WAITALL), 1);
            assert_eq!(close(fd), 0);
        }
    }
}
