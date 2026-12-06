// nn::ssl.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    // nn::ssl
    Entry("_ZN2nn3ssl10InitializeEv", func!(crate::horizon::ssl::ssl_ok())),
    Entry("_ZN2nn3ssl7Context15ImportServerPkiEPmPKcjNS0_17CertificateFormatE", func!(crate::horizon::ssl::ssl_ok())),
    // The EOS SDK also imports client-PKI and CRL; accept them (it does the real TLS with its own OpenSSL). Explicit
    // success beats the loader's default stub, whose return value is arbitrary.
    Entry("_ZN2nn3ssl7Context15ImportClientPkiEPmPKcS4_jj", func!(crate::horizon::ssl::ssl_ok())),
    Entry("_ZN2nn3ssl7Context9ImportCrlEPmPKcj", func!(crate::horizon::ssl::ssl_ok())),
    Entry("_ZN2nn3ssl7Context6CreateENS1_10SslVersionE", func!(crate::horizon::ssl::ssl_ok())),
];
