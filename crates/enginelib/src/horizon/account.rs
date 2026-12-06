// nn::account as the game calls it: user accounts and the preselected user.

use super::nn::*;

pub(crate) unsafe extern "C" fn initialize() -> i32 {
    println!("[+] HLE: nn::account::Initialize() called");
    0
}

pub(crate) unsafe extern "C" fn try_open_preselected_user(out_handle: *mut u128) -> bool {
    println!("[+] HLE: nn::account::TryOpenPreselectedUser called");
    if !out_handle.is_null() {
        *out_handle = 1;
    }
    true
}

pub(crate) unsafe extern "C" fn open_preselected_user(out_handle: *mut u128) -> i32 {
    println!("[+] HLE: nn::account::OpenPreselectedUser called");
    if !out_handle.is_null() {
        *out_handle = 1;
    }
    0
}

pub(crate) unsafe extern "C" fn get_user_id(
    out_uid: *mut NnAccountUid,
    _handle: *const (),
) -> i32 {
    println!("[+] HLE: nn::account::GetUserId called");
    if !out_uid.is_null() {
        (*out_uid).high = 0x0123456789ABCDEF;
        (*out_uid).low = 0xFEDCBA9876543210;
    }
    0
}

pub(crate) unsafe extern "C" fn get_last_opened_user(out_uid: *mut NnAccountUid) -> i32 {
    println!("[+] HLE: nn::account::GetLastOpenedUser called");
    if !out_uid.is_null() {
        (*out_uid).high = 0x0123456789ABCDEF;
        (*out_uid).low = 0xFEDCBA9876543210;
    }
    0
}

pub(crate) unsafe extern "C" fn get_nickname(
    out_nick: *mut [u8; 32],
    _uid: *const NnAccountUid,
) -> i32 {
    println!("[+] HLE: nn::account::GetNickname called");
    if !out_nick.is_null() {
        let name = b"Link\0";
        libc::memset(out_nick as *mut libc::c_void, 0, 32);
        libc::memcpy(
            out_nick as *mut libc::c_void,
            name.as_ptr() as *const libc::c_void,
            name.len(),
        );
    }
    0
}

pub(crate) unsafe extern "C" fn close_user(_handle: *const ()) {
    println!("[+] HLE: nn::account::CloseUser called");
}

pub(crate) unsafe extern "C" fn get_user_existence(out: *mut bool, _uid: *const u8) -> u32 {
    if !out.is_null() {
        *out = true;
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn list_users(out_count: *mut i32, out: *mut [u64; 2], max: i32) -> u32 {
    let n = if max > 0 && !out.is_null() {
        *out = USER_UID;
        1
    } else {
        0
    };
    if !out_count.is_null() {
        *out_count = n;
    }
    RESULT_SUCCESS
}

/// ListPushedOpenUsers(Uid*, int): users a previous program of a multi-program application kept open with
/// PushOpenUsers. The engine runs one program, so there are none.
pub(crate) unsafe extern "C" fn list_pushed_open_users(_out: *mut [u64; 2], _max: i32) -> i32 {
    0
}

/// PopOpenUsers(int*, UserHandle*, int): the handles of users kept open by PushOpenUsers in a previous program; none
/// without one ("no program can get the UserHandle, but an error does not occur"). A user reported here sends Super
/// Mario Party Jamboree down its "returned from another program" path, where player 1 is never seated.
pub(crate) unsafe extern "C" fn pop_open_users(out_count: *mut i32, _out: *mut u128, _max: i32) -> u32 {
    if !out_count.is_null() {
        *out_count = 0;
    }
    RESULT_SUCCESS
}

/// Store / DeleteSaveDataThumbnailImage: the picture the system's data management shows for a save. Nothing reads it here.
pub(crate) unsafe extern "C" fn save_data_thumbnail_ok() -> u32 {
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn get_user_count(out: *mut i32) -> u32 {
    if !out.is_null() {
        *out = 1;
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn open_user(out_handle: *mut u128, _uid: *const u8) -> u32 {
    if !out_handle.is_null() {
        *out_handle = 1; // as TryOpenPreselectedUser
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn show_user_selector(
    out_uid: *mut [u64; 2],
    _settings: *const u8,
) -> u32 {
    if !out_uid.is_null() {
        *out_uid = USER_UID;
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn load_profile_image(out_size: *mut usize) -> u32 {
    if !out_size.is_null() {
        *out_size = 0;
    }
    124 | (100 << 9) // an account-module failure: the user has no profile image
}

// The network-service-account ID token the user exported from their own Switch (settings.system.nsa_token): a JWT the
// game passes to its online service (e.g. EOS) as its Nintendo credential. Loaded once; trimmed of surrounding
// whitespace. None if no file is set or it cannot be read.
pub(crate) fn nsa_token() -> Option<&'static [u8]> {
    static TOKEN: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    TOKEN
        .get_or_init(|| {
            let path = crate::settings::try_get()?.system.nsa_token.as_ref()?;
            match std::fs::read(path) {
                Ok(bytes) => {
                    let token = bytes.trim_ascii().to_vec();
                    if token.is_empty() {
                        eprintln!("[!] nsa_token: {} is empty", path.display());
                        None
                    } else {
                        if !looks_like_jwt(&token) {
                            eprintln!(
                                "[!] nsa_token: {} does not look like a JWT (expected three base64url parts split by \
                                 '.'); serving it anyway, but the sign-in will fail if it is not the id token. Export \
                                 the network-service-account ID token from your Switch.",
                                path.display()
                            );
                        }
                        println!("[+] nn::account: network service account ID token loaded ({} bytes)", token.len());
                        Some(token)
                    }
                }
                Err(e) => {
                    eprintln!("[!] nsa_token: {}: {e}", path.display());
                    None
                }
            }
        })
        .as_deref()
}

/// Whether `t` has the shape of a JWT: three non-empty base64url segments separated by '.'. A network-service-account
/// ID token is a JWT, so a file that is not one is almost certainly the wrong thing.
fn looks_like_jwt(t: &[u8]) -> bool {
    let parts: Vec<&[u8]> = t.split(|&b| b == b'.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty() && p.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// IsNetworkServiceAccountAvailable(bool* out, UserHandle): available when a token is configured.
pub(crate) unsafe extern "C" fn is_nsa_available(out: *mut bool, _user: *const u8) -> u32 {
    if !out.is_null() {
        *out = nsa_token().is_some();
    }
    RESULT_SUCCESS
}

/// EnsureNetworkServiceAccountAvailable(UserHandle): the token is the cached account, so success when it is present.
pub(crate) unsafe extern "C" fn ensure_nsa_available(_user: *const u8) -> u32 {
    if nsa_token().is_some() {
        RESULT_SUCCESS
    } else {
        ACCOUNT_NSA_UNAVAILABLE
    }
}

pub(crate) unsafe extern "C" fn nsa_unavailable_1(_a: *mut u8) -> u32 {
    ACCOUNT_NSA_UNAVAILABLE
}

pub(crate) unsafe extern "C" fn nsa_unavailable_2(_a: *mut u8, _b: *const u8) -> u32 {
    ACCOUNT_NSA_UNAVAILABLE
}

pub(crate) unsafe extern "C" fn nsa_unavailable_4(_a: *mut u8, _b: *const u8, _c: *mut u8, _d: usize) -> u32 {
    ACCOUNT_NSA_UNAVAILABLE
}

/// GetNetworkServiceAccountId(NetworkServiceAccountId* out, UserHandle): the 64-bit account id. The id is the token's
/// `sub`/`bs:did`, but the online service authenticates on the token itself; a stable non-zero id derived from the
/// token is enough for a game that reads the id for display. Unavailable when no token is set.
pub(crate) unsafe extern "C" fn get_nsa_id(out: *mut u64, _user: *const u8) -> u32 {
    let Some(token) = nsa_token() else {
        return ACCOUNT_NSA_UNAVAILABLE;
    };
    if !out.is_null() {
        // FNV-1a over the token: stable per token, non-zero.
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in token {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        *out = h | 1;
    }
    RESULT_SUCCESS
}

/// EnsureNetworkServiceAccountIdTokenCacheAsync(AsyncContext* ctx, UserHandle): the token is already "cached", so the
/// async op starts (and completes) successfully; its result comes from async_get_result below. Unavailable with no
/// token.
pub(crate) unsafe extern "C" fn ensure_nsa_token_async(_ctx: *mut u8, _user: *const u8) -> u32 {
    if nsa_token().is_some() {
        RESULT_SUCCESS
    } else {
        ACCOUNT_NSA_UNAVAILABLE
    }
}

/// LoadNetworkServiceAccountIdTokenCache(size_t* out_size, char* buf, size_t buf_size, UserHandle): write the token
/// into buf (NUL-terminated), out_size = its length. Unavailable when no token is set.
pub(crate) unsafe extern "C" fn load_nsa_id_token_cache(
    out_size: *mut usize,
    buf: *mut u8,
    size: usize,
    _user: *const u8,
) -> u32 {
    let Some(token) = nsa_token() else {
        if !out_size.is_null() {
            *out_size = 0;
        }
        return ACCOUNT_NSA_UNAVAILABLE;
    };
    if buf.is_null() || size == 0 {
        if !out_size.is_null() {
            *out_size = token.len();
        }
        return RESULT_SUCCESS;
    }
    // Keep room for a terminating NUL, as the account service writes a C string.
    let n = token.len().min(size - 1);
    std::ptr::copy_nonoverlapping(token.as_ptr(), buf, n);
    *buf.add(n) = 0;
    if !out_size.is_null() {
        *out_size = n;
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn async_has_done(_this: *mut u8, out: *mut bool) -> u32 {
    if !out.is_null() {
        *out = true;
    }
    0
}

pub(crate) unsafe extern "C" fn async_get_result(_this: *mut u8) -> u32 {
    // The only async nn::account op the games here start is the NSA id-token refresh: it succeeds when a token is
    // configured (it is already "cached"), otherwise the account is unavailable.
    if nsa_token().is_some() {
        RESULT_SUCCESS
    } else {
        ACCOUNT_NSA_UNAVAILABLE
    }
}

pub(crate) unsafe extern "C" fn async_cancel(_this: *mut u8) -> u32 {
    0
}

pub(crate) unsafe extern "C" fn async_get_system_event(_this: *mut u8, out_event: *mut u8) -> u32 {
    if !out_event.is_null() {
        crate::horizon::os::objects::hle_system_event_register_signaled(out_event as usize);
    }
    0
}
#[repr(C)]
pub(crate) struct NnAccountUid {
    pub high: u64,
    pub low: u64,
}
// ── nn::account: one local user (the uid TryOpenPreselectedUser / GetUserId report, horizon/hle.rs), no network account ──────
pub(crate) const USER_UID: [u64; 2] = [0x0123456789ABCDEF, 0xFEDCBA9876543210];

// nn::account network service account: the user has none linked / no network,
// ResultNetworkServiceAccountUnavailable (module 124, description 200). An AsyncContext the
// failed calls never started reports done with that result; its event is signaled.
pub(crate) const ACCOUNT_NSA_UNAVAILABLE: u32 = 124 | (200 << 9);

#[cfg(test)]
mod tests {
    use super::looks_like_jwt;

    #[test]
    fn jwt_shape() {
        // Three base64url segments: looks like a JWT.
        assert!(looks_like_jwt(b"eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.ZHVtbXlfc2ln"));
        assert!(looks_like_jwt(b"aA0-_.bB1-_.cC2-_"));
        // Wrong shape.
        assert!(!looks_like_jwt(b"")); // empty
        assert!(!looks_like_jwt(b"notajwt")); // no dots
        assert!(!looks_like_jwt(b"only.two")); // two parts
        assert!(!looks_like_jwt(b"a.b.c.d")); // four parts
        assert!(!looks_like_jwt(b"a..c")); // empty middle part
        assert!(!looks_like_jwt(b"a.b+c.d")); // '+' is base64, not base64url
        assert!(!looks_like_jwt(b"a.b.c=")); // padding '=' not in base64url token
    }
}
