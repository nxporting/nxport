// nn::pctl.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    // nn::pctl
    Entry("_ZN2nn4pctl10InitializeEv", func!(crate::horizon::pctl::nothing())),
    Entry("_ZN2nn4pctl20IsRestrictionEnabledEv", func!(crate::horizon::pctl::restriction_enabled())),
    Entry("_ZN2nn4pctl25TryBeginFreeCommunicationEb", func!(crate::horizon::pctl::free_communication_allowed(_))),
    Entry("_ZN2nn4pctl32CheckFreeCommunicationPermissionEb", func!(crate::horizon::pctl::free_communication_allowed(_))),
    Entry("_ZN2nn4pctl28IsFreeCommunicationAvailableEv", func!(crate::horizon::pctl::free_communication_available())),
    Entry("_ZN2nn4pctl20EndFreeCommunicationEv", func!(crate::horizon::pctl::nothing())),
];
