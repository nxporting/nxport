// nn::account.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    Entry("_ZN2nn7account10InitializeEv", func!(crate::horizon::account::initialize())),
    Entry("_ZN2nn7account11GetNicknameEPNS0_8NicknameERKNS0_3UidE", func!(crate::horizon::account::get_nickname(_, _))),
    Entry("_ZN2nn7account12AsyncContext14GetSystemEventEPNS_2os11SystemEventE", func!(crate::horizon::account::async_get_system_event(_, _))),
    Entry("_ZN2nn7account12AsyncContext6CancelEv", func!(crate::horizon::account::async_cancel(_))),
    Entry("_ZN2nn7account12AsyncContext7HasDoneEPb", func!(crate::horizon::account::async_has_done(_, _))),
    Entry("_ZN2nn7account12AsyncContext9GetResultEv", func!(crate::horizon::account::async_get_result(_))),
    Entry("_ZN2nn7account12GetUserCountEPi", func!(crate::horizon::account::get_user_count(_))),
    Entry("_ZN2nn7account12ListAllUsersEPiPNS0_3UidEi", func!(crate::horizon::account::list_users(_, _, _))),
    // The one user, opened at startup (OpenPreselectedUser).
    Entry("_ZN2nn7account13ListOpenUsersEPiPNS0_3UidEi", func!(crate::horizon::account::list_users(_, _, _))),
    Entry("_ZN2nn7account19ListPushedOpenUsersEPNS0_3UidEi", func!(crate::horizon::account::list_pushed_open_users(_, _))),
    Entry("_ZN2nn7account12PopOpenUsersEPiPNS0_10UserHandleEi", func!(crate::horizon::account::pop_open_users(_, _, _))),
    Entry("_ZN2nn7account27StoreSaveDataThumbnailImageERKNS0_3UidEPKvm", func!(crate::horizon::account::save_data_thumbnail_ok())),
    Entry("_ZN2nn7account28DeleteSaveDataThumbnailImageERKNS0_3UidE", func!(crate::horizon::account::save_data_thumbnail_ok())),
    Entry("_ZN2nn7account16GetUserExistenceEPbRKNS0_3UidE", func!(crate::horizon::account::get_user_existence(_, _))),
    Entry("_ZN2nn7account16LoadProfileImageEPmPvmRKNS0_3UidE", func!(crate::horizon::account::load_profile_image(_))),
    Entry("_ZN2nn7account16ShowUserSelectorEPNS0_3UidERKNS0_21UserSelectionSettingsE", func!(crate::horizon::account::show_user_selector(_, _))),
    Entry("_ZN2nn7account17GetLastOpenedUserEPNS0_3UidE", func!(crate::horizon::account::get_last_opened_user(_))),
    Entry("_ZN2nn7account18ListQualifiedUsersEPiPNS0_3UidEi", func!(crate::horizon::account::list_users(_, _, _))),
    Entry("_ZN2nn7account19OpenPreselectedUserEPNS0_10UserHandleE", func!(crate::horizon::account::open_preselected_user(_))),
    Entry("_ZN2nn7account22TryOpenPreselectedUserEPNS0_10UserHandleE", func!(crate::horizon::account::try_open_preselected_user(_))),
    Entry("_ZN2nn7account26GetNetworkServiceAccountIdEPNS0_23NetworkServiceAccountIdERKNS0_10UserHandleE", func!(crate::horizon::account::get_nsa_id(_, _))),
    Entry("_ZN2nn7account29LoadCachedNintendoAccountInfoEPNS0_25CachedNintendoAccountInfoERKNS0_10UserHandleEPvm", func!(crate::horizon::account::nsa_unavailable_4(_, _, _, _))),
    Entry("_ZN2nn7account32IsNetworkServiceAccountAvailableEPbRKNS0_10UserHandleE", func!(crate::horizon::account::is_nsa_available(_, _))),
    // nn::account network service account
    Entry("_ZN2nn7account36EnsureNetworkServiceAccountAvailableERKNS0_10UserHandleE", func!(crate::horizon::account::ensure_nsa_available(_))),
    Entry("_ZN2nn7account37LoadNetworkServiceAccountIdTokenCacheEPmPcmRKNS0_10UserHandleE", func!(crate::horizon::account::load_nsa_id_token_cache(_, _, _, _))),
    Entry("_ZN2nn7account44EnsureNetworkServiceAccountIdTokenCacheAsyncEPNS0_12AsyncContextERKNS0_10UserHandleE", func!(crate::horizon::account::ensure_nsa_token_async(_, _))),
    Entry("_ZN2nn7account8OpenUserEPNS0_10UserHandleERKNS0_3UidE", func!(crate::horizon::account::open_user(_, _))),
    Entry("_ZN2nn7account9CloseUserERKNS0_10UserHandleE", func!(crate::horizon::account::close_user(_))),
    Entry("_ZN2nn7account9GetUserIdEPNS0_3UidERKNS0_10UserHandleE", func!(crate::horizon::account::get_user_id(_, _))),
];
