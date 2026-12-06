// nn::nifm.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    Entry("_ZN2nn4nifm10InitializeEv", func!(crate::guest::module_loader::nifm_initialize())),
    Entry("_ZN2nn4nifm18IsNetworkAvailableEv", func!(crate::horizon::nifm::is_network_available())),
    // nn::nifm
    Entry("_ZN2nn4nifm20CancelNetworkRequestEv", func!(crate::horizon::nifm::cancel_network_request())),
    Entry("_ZN2nn4nifm20SubmitNetworkRequestEv", func!(crate::guest::module_loader::nifm_submit_network_request())),
    Entry("_ZN2nn4nifm22GetCurrentProxySettingEPNS0_12ProxySettingE", func!(crate::horizon::nifm::current_proxy_setting(_))),
    Entry("_ZN2nn4nifm22IsNetworkRequestOnHoldEv", func!(crate::guest::module_loader::nifm_false())),
    Entry("_ZN2nn4nifm26GetCurrentPrimaryIpAddressEP7in_addr", func!(crate::horizon::nifm::current_primary_ip_address(_))),
    Entry("_ZN2nn4nifm26GetCurrentPrimaryIpAddressEPNS_6socket6InAddrE", func!(crate::horizon::nifm::current_primary_ip_address(_))),
    Entry("_ZN2nn4nifm31HandleNetworkRequestErrorResultEv", func!(crate::horizon::nifm::handle_network_request_error_result())),
];
