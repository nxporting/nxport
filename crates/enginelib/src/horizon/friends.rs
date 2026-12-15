// nn::friends as the game calls it: no friends, no presence.

use super::nn::*;

// ── nn::friends: an offline user with an empty friend list (the SDK's own Initialize opens friend:u itself, whose IPC
// is not emulated) ──────────────────────────────────────────────────────────────────────────
pub(crate) unsafe extern "C" fn void() {}

pub(crate) unsafe extern "C" fn ok() -> u32 {
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn get_system_event(event: *mut ()) -> u32 {
    if !event.is_null() {
        crate::horizon::os::objects::hle_system_event_register_signaled(event as usize);
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn out_true(out: *mut bool) -> u32 {
    if !out.is_null() {
        *out = true;
    }
    RESULT_SUCCESS
}

/// AsyncContext::GetSystemEvent(os::SystemEvent* out) (this in x0): the completion event, signaled at once (nothing
/// runs asynchronously offline).
pub(crate) unsafe extern "C" fn async_get_system_event(_this: *mut u8, event: *mut ()) -> u32 {
    get_system_event(event)
}

/// AsyncContext::HasDone(bool* out) (this in x0): nothing runs asynchronously offline, so every operation is done.
pub(crate) unsafe extern "C" fn async_has_done(_this: *mut u8, out: *mut bool) -> u32 {
    if !out.is_null() {
        *out = true;
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn get_friend_list(out_count: *mut i32) -> u32 {
    if !out_count.is_null() {
        *out_count = 0;
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn get_play_history_key(out_key: *mut u8) -> u32 {
    if !out_key.is_null() {
        std::ptr::write_bytes(out_key, 0, 0x40); // PlayHistoryRegistrationKey
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn zero() -> u64 {
    0
}

pub(crate) unsafe extern "C" fn not_found() -> u32 {
    121 | (1 << 9) // a friends-module failure: there is no friend to have an image
}

/// TryPopFriendInvitationNotificationInfo(Uid*, u64*, void*, size_t): pops a pending friend invitation; there are none
/// offline. The SDK's own version reads the friends service object, which is not created here.
pub(crate) unsafe extern "C" fn try_pop_friend_invitation_notification_info() -> bool {
    false
}

/// nn::friends::GetFriendInvitationNotificationEvent(): the SDK makes it from an applet service (am's
/// IApplicationFunctions, not emulated: Among Us read through its null proxy). No invitation ever arrives, so the event
/// is never signaled.
pub(crate) unsafe extern "C" fn get_friend_invitation_notification_event() -> usize {
    static EVENT: std::sync::Mutex<[u64; 8]> = std::sync::Mutex::new([0; 8]);
    let addr = EVENT.lock().unwrap().as_ptr() as usize;
    if crate::horizon::os::objects::hle_system_event_lookup(addr).is_none() {
        crate::horizon::os::objects::hle_system_event_register(addr);
    }
    addr
}

/// nn::friends::NotificationQueue::Pop(NotificationInfo*) -> Result: there are never notifications offline:
/// ResultNotificationNotFound (121, 15).
pub(crate) unsafe extern "C" fn notification_pop(_this: *mut u8, _out: *mut u8) -> u32 {
    121 | (15 << 9)
}

/// The queue's nn::os::SystemEvent: registered, never signaled.
static mut NOTIFICATION_EVENT: [u64; 8] = [0; 8];

/// nn::friends::NotificationQueue::GetSystemEvent() -> os::SystemEvent*.
pub(crate) unsafe extern "C" fn notification_event(_this: *mut u8) -> *mut u8 {
    let ev = std::ptr::addr_of_mut!(NOTIFICATION_EVENT) as *mut u8;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::horizon::os::objects::hle_system_event_register(ev as usize);
    });
    ev
}

/// nn::friends::NotificationQueue::GetUid() const -> const account::Uid&: the one user.
pub(crate) unsafe extern "C" fn notification_uid(_this: *const u8) -> *const u64 {
    crate::horizon::account::USER_UID.as_ptr()
}
