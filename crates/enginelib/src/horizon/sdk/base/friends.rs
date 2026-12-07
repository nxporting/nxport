// nn::friends.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    // nn::friends (offline, no friends)
    Entry(
        "_ZN2nn7friends38TryPopFriendInvitationNotificationInfoEPNS_7account3UidEPmPvm",
        func!(crate::horizon::friends::try_pop_friend_invitation_notification_info()),
    ),
    Entry("_ZN2nn7friends36GetFriendInvitationNotificationEventEv", func!(crate::horizon::friends::get_friend_invitation_notification_event())),
    Entry("_ZN2nn7friends10InitializeEv", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12AsyncContext6CancelEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12AsyncContext14GetSystemEventEPNS_2os11SystemEventE", func!(crate::horizon::friends::get_system_event(_))),
    Entry("_ZNK2nn7friends12AsyncContext9GetResultEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12AsyncContext7HasDoneEPb", func!(crate::horizon::friends::out_true(_))),
    Entry("_ZN2nn7friends12AsyncContextC1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12AsyncContextC2Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12AsyncContextD1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12AsyncContextD2Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12SetAllocatorEPFPvmEPFvS1_mE", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends13GetFriendListEPiPNS0_6FriendERKNS_7account3UidEiiRKNS0_12FriendFilterE", func!(crate::horizon::friends::get_friend_list(_))),
    Entry("_ZN2nn7friends13GetFriendListEPiPNS0_6FriendEiiRKNS0_12FriendFilterE", func!(crate::horizon::friends::get_friend_list(_))),
    // EOS SDK overloads, which take a NetworkServiceAccountId* in place of Friend*/the extra Uid: same int* count
    // first arg, so reuse the empty-list stubs (an empty but valid list, vs the loader default stub's garbage count).
    Entry("_ZN2nn7friends13GetFriendListEPiPNS_7account23NetworkServiceAccountIdERKNS2_3UidEiiRKNS0_12FriendFilterE", func!(crate::horizon::friends::get_friend_list(_))),
    Entry("_ZN2nn7friends13GetFriendListEPiPNS_7account23NetworkServiceAccountIdEiiRKNS0_12FriendFilterE", func!(crate::horizon::friends::get_friend_list(_))),
    Entry("_ZN2nn7friends18GetBlockedUserListEPiPNS_7account23NetworkServiceAccountIdERKNS2_3UidEii", func!(crate::horizon::friends::get_friend_list(_))),
    Entry("_ZN2nn7friends18GetBlockedUserListEPiPNS_7account23NetworkServiceAccountIdEii", func!(crate::horizon::friends::get_friend_list(_))),
    Entry("_ZN2nn7friends25EnsureFriendListAvailableEPNS0_12AsyncContextE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends30EnsureBlockedUserListAvailableEPNS0_12AsyncContextE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends30EnsureBlockedUserListAvailableEPNS0_12AsyncContextERKNS_7account3UidE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends14AddPlayHistoryERKNS_7account3UidERKNS0_26PlayHistoryRegistrationKeyERKNS0_15InAppScreenNameESA_", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends25EnsureFriendListAvailableEPNS0_12AsyncContextERKNS_7account3UidE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends27CheckFriendListAvailabilityEPbRKNS_7account3UidE", func!(crate::horizon::friends::out_true(_))),
    Entry("_ZN2nn7friends28DeclareOpenOnlinePlaySessionERKNS_7account3UidE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends28DeclareOpenOnlinePlaySessionEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends29DeclareCloseOnlinePlaySessionERKNS_7account3UidE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends29DeclareCloseOnlinePlaySessionEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends29GetPlayHistoryRegistrationKeyEPNS0_26PlayHistoryRegistrationKeyERKNS_7account3UidEb", func!(crate::horizon::friends::get_play_history_key(_))),
    Entry("_ZN2nn7friends6FriendC1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZNK2nn7friends14FriendPresence9GetStatusEv", func!(crate::horizon::friends::zero())),
    Entry("_ZNK2nn7friends14FriendPresence11GetAppValueEPKc", func!(crate::horizon::friends::empty_ref())),
    Entry("_ZNK2nn7friends6Friend10IsFavoriteEv", func!(crate::horizon::friends::returns_false())),
    Entry("_ZNK2nn7friends6Friend11GetNicknameEv", func!(crate::horizon::friends::empty_ref())),
    Entry("_ZNK2nn7friends6Friend11GetPresenceEv", func!(crate::horizon::friends::empty_ref())),
    Entry("_ZNK2nn7friends6Friend12GetAccountIdEv", func!(crate::horizon::friends::zero())),
    Entry("_ZNK2nn7friends6Friend15GetProfileImageEPmPvm", func!(crate::horizon::friends::not_found())),
    Entry("_ZNK2nn7friends6Friend7IsNewlyEv", func!(crate::horizon::friends::returns_false())),
    Entry("_ZNK2nn7friends6Friend7IsValidEv", func!(crate::horizon::friends::returns_false())),

    // UserPresence
    Entry("_ZN2nn7friends12UserPresenceC1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12UserPresenceC2Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12UserPresence10InitializeERKNS_7account3UidE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12UserPresence10InitializeEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12UserPresence11SetAppValueEPKcS3_", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12UserPresence14SetDescriptionEPKc", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12UserPresence15SetAppValueImplEPKcS3_", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends12UserPresence28DeclareOpenOnlinePlaySessionEv", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12UserPresence29DeclareCloseOnlinePlaySessionEv", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12UserPresence5ClearEv", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends12UserPresence6CommitEv", func!(crate::horizon::friends::ok())),

    // UserPresenceView
    Entry("_ZN2nn7friends16UserPresenceViewC1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends16UserPresenceViewC2Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends19GetUserPresenceViewEPNS0_16UserPresenceViewERKNS_7account3UidE", func!(crate::horizon::friends::ok())),

    // NotificationQueue
    Entry("_ZN2nn7friends17NotificationQueue10InitializeERKNS_7account3UidE", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends17NotificationQueue10InitializeEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends17NotificationQueue5ClearEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends17NotificationQueue3PopEPNS0_16NotificationInfoE", func!(crate::horizon::friends::notification_pop(_, _))),
    Entry("_ZN2nn7friends17NotificationQueue14GetSystemEventEv", func!(crate::horizon::friends::notification_event(_))),
    Entry("_ZN2nn7friends17NotificationQueue8FinalizeEv", func!(crate::horizon::friends::void())),
    Entry("_ZNK2nn7friends17NotificationQueue6GetUidEv", func!(crate::horizon::friends::notification_uid(_))),
    Entry("_ZN2nn7friends17NotificationQueueC1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends17NotificationQueueC2Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends17NotificationQueueD1Ev", func!(crate::horizon::friends::void())),
    Entry("_ZN2nn7friends17NotificationQueueD2Ev", func!(crate::horizon::friends::void())),

    // IPC detail initialization stubs (prevent SDK from opening un-emulated friend:u)
    Entry("_ZN2nn7friends6detail3ipc10InitializeEv", func!(crate::horizon::friends::ok())),
    Entry("_ZN2nn7friends6detail3ipc8FinalizeEv", func!(crate::horizon::friends::void())),
];
