// nn::nsd: the names of Nintendo's servers for this console's environment. Resolving one is a substitution the service
// makes locally (no network): the `%` in a name stands for the environment, production's "lp1" on retail consoles.

/// Fqdn: a NUL-terminated name in 256 bytes.
const FQDN_LEN: usize = 256;
const ENVIRONMENT: &[u8] = b"lp1";

/// nn::nsd::ResolveEx(Fqdn* out, const Fqdn& name) -> Result. Among Us (and its EOS NRO) resolve server names with it.
pub(crate) unsafe extern "C" fn resolve_ex(out: *mut u8, name: *const u8) -> u32 {
    if out.is_null() || name.is_null() {
        return 0;
    }
    let src = std::slice::from_raw_parts(name, FQDN_LEN);
    let src = &src[..src.iter().position(|&c| c == 0).unwrap_or(FQDN_LEN)];
    let mut resolved = Vec::with_capacity(FQDN_LEN);
    for &c in src {
        if c == b'%' {
            resolved.extend_from_slice(ENVIRONMENT);
        } else {
            resolved.push(c);
        }
    }
    resolved.truncate(FQDN_LEN - 1);
    std::ptr::write_bytes(out, 0, FQDN_LEN);
    std::ptr::copy_nonoverlapping(resolved.as_ptr(), out, resolved.len());
    crate::horizon::nn::RESULT_SUCCESS
}
