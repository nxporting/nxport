// nn::nifm as the game calls it: connected when system.online is set (real host sockets behind nn::socket),
// otherwise never.


/// nifm connection queries without a connection: NoInternetConnection (module 110, description 300, as
/// Ryujinx reports it).
pub(crate) unsafe extern "C" fn no_internet_connection(_out: *mut u8) -> u32 {
    110 | (300 << 9)
}

pub(crate) unsafe extern "C" fn cancel_network_request() {}

/// HandleNetworkRequestErrorResult: false = the error was not resolved.
pub(crate) unsafe extern "C" fn handle_network_request_error_result() -> bool {
    false
}

fn online() -> bool {
    // A configured NSA token means the user wants to go online, so it implies the connection too.
    crate::settings::try_get().is_some_and(|s| s.system.online) || crate::horizon::account::nsa_token().is_some()
}

/// IsNetworkAvailable: with system.online (or a mod that logs its sockets).
pub(crate) unsafe extern "C" fn is_network_available() -> bool {
    online() || crate::settings::try_get().is_some_and(|s| s.files.mod_log_socket)
}

/// GetCurrentProxySetting(ProxySetting*): online, no proxy (the SDK copies 0xaa bytes; all zero = disabled).
pub(crate) unsafe extern "C" fn current_proxy_setting(out: *mut u8) -> u32 {
    if !online() {
        return no_internet_connection(out);
    }
    if !out.is_null() {
        std::ptr::write_bytes(out, 0, 0xaa);
    }
    0
}

/// GetCurrentPrimaryIpAddress(in_addr*): online, the host's address on its default route (network byte order).
pub(crate) unsafe extern "C" fn current_primary_ip_address(out: *mut u8) -> u32 {
    let Some(ip) = online().then(host_ipv4).flatten() else {
        return no_internet_connection(out);
    };
    if !out.is_null() {
        std::ptr::copy_nonoverlapping(ip.as_ptr(), out, 4);
    }
    0
}

/// The local address the host routes internet traffic from: a UDP socket "connected" to a public address (no
/// packet is sent) reports it. Found once and cached: the routed address rarely changes within a run, and a game may
/// poll GetCurrentPrimaryIpAddress, so this stays off the per-call syscall path.
fn host_ipv4() -> Option<[u8; 4]> {
    static IP: std::sync::OnceLock<Option<[u8; 4]>> = std::sync::OnceLock::new();
    *IP.get_or_init(|| {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        s.connect("192.0.2.1:9").ok()?; // TEST-NET-1: routable form, never answered
        match s.local_addr().ok()?.ip() {
            std::net::IpAddr::V4(v) if !v.is_unspecified() => Some(v.octets()),
            _ => None,
        }
    })
}
