// nn::settings as the game calls it: language codes the settings service would answer.

/// IETF tags by nn::settings::Language value (Japanese = 0 .. TraditionalChinese = 16; later releases add
/// BrazilianPortuguese = 17).
const CODES: [&str; 18] = [
    "ja", "en-US", "fr", "de", "it", "es", "zh-CN", "ko", "nl", "pt", "ru", "zh-TW", "en-GB", "fr-CA", "es-419", "zh-Hans",
    "zh-Hant", "pt-BR",
];
/// The languages a console offers: the first 17 (TODO: 18 from the release that added BrazilianPortuguese).
const AVAILABLE: usize = 17;

fn code(tag: &str) -> [u8; 8] {
    let mut v = [0u8; 8];
    v[..tag.len()].copy_from_slice(tag.as_bytes());
    v
}

/// nn::settings::GetLanguageCode(LanguageCode*): the system language, as nn::oe::GetDesiredLanguage reports it.
pub(crate) unsafe extern "C" fn get_language_code(out: *mut [u8; 8]) {
    if !out.is_null() {
        *out = code("en-US");
    }
}

/// nn::settings::GetAvailableLanguageCodeCount().
pub(crate) unsafe extern "C" fn get_available_language_code_count() -> i32 {
    AVAILABLE as i32
}

/// nn::settings::GetAvailableLanguageCodes(LanguageCode*, int) -> int: as many as fit, in Language order.
pub(crate) unsafe extern "C" fn get_available_language_codes(out: *mut [u8; 8], count: i32) -> i32 {
    let n = AVAILABLE.min(count.max(0) as usize);
    for (i, tag) in CODES.iter().take(n).enumerate() {
        if !out.is_null() {
            *out.add(i) = code(tag);
        }
    }
    n as i32
}

/// nn::settings::detail::MakeLanguageCode(LanguageCode*, Language): the SDK asks the settings service (IPC to "set")
/// for the IETF tag of a Language value (Japanese = 0 ..
/// TraditionalChinese = 16; later versions add BrazilianPortuguese = 17).
/// Interposed onto the SDK's own definition (Kirby and the Forgotten Land calls it through
/// nn::settings::operator==(LanguageCode, Language)).
pub(crate) unsafe extern "C" fn settings_make_language_code(out: *mut [u8; 8], language: i32) -> u32 {
    // An invalid value violates the documented precondition: say so and return an empty code.
    let code = usize::try_from(language)
        .ok()
        .and_then(|i| CODES.get(i))
        .copied()
        .unwrap_or_else(|| {
            println!(
                "[!] nn::settings::MakeLanguageCode: invalid language {} (precondition violated)",
                language
            );
            ""
        });
    let mut v = [0u8; 8];
    v[..code.len()].copy_from_slice(code.as_bytes());
    if !out.is_null() {
        *out = v;
    }
    0
}
