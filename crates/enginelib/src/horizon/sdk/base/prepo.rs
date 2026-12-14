// nn::prepo.
//
// Only what reaches the prepo service is replaced: opening it, saving (sending) a report, asking for transmission, and
// the connection status (read from nifm). A PlayReport's own work (its buffer, event id, the Add overloads, Clear,
// GetSize, GetCount) runs in the SDK: games read back what they wrote.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    Entry("_ZN2nn5prepo10InitializeEv", func!(crate::horizon::prepo::initialize())),
    // Save / Save(Uid): reports go nowhere.
    Entry("_ZN2nn5prepo10PlayReport4SaveERK*", func!(crate::horizon::prepo::save_result(_))),
    Entry("_ZN2nn5prepo10PlayReport4SaveEv", func!(crate::horizon::prepo::save_result(_))),
    Entry("_ZN2nn5prepo27AddInternetConnectionStatus*", func!(crate::horizon::prepo::save_result(_))),
    Entry("_ZN2nn5prepo28RequestImmediateTransmissionEv", func!(crate::horizon::prepo::zero_u32())),
];
