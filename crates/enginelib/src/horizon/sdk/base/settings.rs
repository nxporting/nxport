// nn::settings.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    Entry("_ZN2nn8settings6detail16MakeLanguageCodeEPNS0_12LanguageCodeENS0_8LanguageE", func!(crate::horizon::settings::settings_make_language_code(_, _))),
    Entry("_ZN2nn8settings15GetLanguageCodeEPNS0_12LanguageCodeE", func!(crate::horizon::settings::get_language_code(_))),
    Entry("_ZN2nn8settings29GetAvailableLanguageCodeCountEv", func!(crate::horizon::settings::get_available_language_code_count())),
    Entry("_ZN2nn8settings25GetAvailableLanguageCodesEPNS0_12LanguageCodeEi", func!(crate::horizon::settings::get_available_language_codes(_, _))),
];
