// nn::ngc.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    Entry("_ZN2nn3ngc15ProfanityFilter10InitializeEPvmb", func!(crate::horizon::ngc::ngc_ok())),
    Entry("_ZN2nn3ngc15ProfanityFilter19CheckProfanityWordsEPjjPPKDsm", func!(crate::horizon::ngc::ngc_check_words(_, _, _, _, _))),
    Entry("_ZN2nn3ngc15ProfanityFilter19CheckProfanityWordsEPjjPPKcm", func!(crate::horizon::ngc::ngc_check_words(_, _, _, _, _))),
    Entry("_ZN2nn3ngc15ProfanityFilter19CheckProfanityWordsEPjjPPKtm", func!(crate::horizon::ngc::ngc_check_words(_, _, _, _, _))),
    Entry("_ZN2nn3ngc15ProfanityFilter24MaskProfanityWordsInTextEPiPcj", func!(crate::horizon::ngc::ngc_mask_text(_, _, _, _))),
    Entry("_ZN2nn3ngc15ProfanityFilter24MaskProfanityWordsInTextEPiPDsj", func!(crate::horizon::ngc::ngc_mask_text(_, _, _, _))),
    Entry("_ZN2nn3ngc15ProfanityFilter24MaskProfanityWordsInTextEPiPtj", func!(crate::horizon::ngc::ngc_mask_text(_, _, _, _))),
    // The SDK's constructor runs (it only zeroes fields and installs the vtable the game calls Mask... through); the
    // destructor would close the ngc:u session Initialize never opened here.
    Entry("_ZN2nn3ngc15ProfanityFilterD1Ev", func!(crate::horizon::friends::void())),
];
