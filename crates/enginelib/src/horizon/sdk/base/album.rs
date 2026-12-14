// nn::album: the album service (screenshots the game saves; horizon/album.rs).

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    Entry("_ZN2nn5album10InitializeEv", func!(crate::horizon::album::initialize())),
    Entry("_ZN2nn5album8FinalizeEv", func!(crate::horizon::album::finalize())),
    Entry(
        "_ZN2nn5album14SaveScreenshotEPKvmNS0_9ImageSizeENS0_16ImageOrientationENS0_17AlbumReportOptionE",
        func!(crate::horizon::album::save_screenshot(_, _, _, _)),
    ),
    Entry(
        "_ZN2nn5album14SaveScreenshotEPKvmNS0_9ImageSizeENS0_17AlbumReportOptionE",
        func!(crate::horizon::album::save_screenshot_upright(_, _)),
    ),
    Entry(
        "_ZN2nn5album22SaveAndShareScreenshotEPNS0_7ShareIdEPKvmNS0_9ImageSizeENS0_17AlbumReportOptionERKNS_7account3UidE",
        func!(crate::horizon::album::save_and_share_screenshot(_, _, _)),
    ),
    Entry("_ZN2nn5album21GetSharePostedEntryIdEPcmRKNS0_7ShareIdE", func!(crate::horizon::album::get_share_posted_entry_id())),
];
