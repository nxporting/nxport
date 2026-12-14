// nn::album as the game calls it: screenshots the game saves go to the game's data directory as PNG files, where the
// console keeps its album. Posting to a social network does not exist here.

use super::nn::*;

/// album results: module 214.
const RESULT_SHARE_CANCELED: u32 = 214 | (501 << 9);
const RESULT_SHARE_FAILED: u32 = 214 | (502 << 9);
const RESULT_ALBUM_ERROR: u32 = 214 | (101 << 9);

/// The only ImageSize (ImageSize_1280x720).
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

pub(crate) unsafe extern "C" fn initialize() {}

pub(crate) unsafe extern "C" fn finalize() {}

/// Writes the game's RGBA8 image (1280x720, rows from the top) to screenshots/<time>.png in the game's data directory.
unsafe fn save(data: *const u8, size: usize, orientation: u32) -> u32 {
    let need = (WIDTH * HEIGHT * 4) as usize;
    if data.is_null() || size < need {
        return RESULT_ALBUM_ERROR;
    }
    let Some(dir) = crate::profile::data_subdir("screenshots") else { return RESULT_ALBUM_ERROR };
    if std::fs::create_dir_all(&dir).is_err() {
        return RESULT_ALBUM_ERROR;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let path = dir.join(format!("{}{:03}.png", now.as_secs(), now.subsec_millis()));
    let rgba = std::slice::from_raw_parts(data, need);
    match crate::capture::image::write_png(&path, WIDTH, HEIGHT, rgba) {
        Ok(()) => {
            // ImageOrientation tells a viewer how to turn the picture; the PNG keeps the pixels as given.
            println!("[+] album: screenshot saved to {} (orientation {orientation})", path.display());
            RESULT_SUCCESS
        }
        Err(e) => {
            eprintln!("[!] album: {}: {e}", path.display());
            RESULT_ALBUM_ERROR
        }
    }
}

/// SaveScreenshot(data, size, ImageSize, ImageOrientation, AlbumReportOption).
pub(crate) unsafe extern "C" fn save_screenshot(data: *const u8, size: usize, _image_size: u32, orientation: u32) -> u32 {
    save(data, size, orientation)
}

/// SaveScreenshot(data, size, ImageSize, AlbumReportOption).
pub(crate) unsafe extern "C" fn save_screenshot_upright(data: *const u8, size: usize) -> u32 {
    save(data, size, 0)
}

/// SaveAndShareScreenshot(ShareId*, data, size, ImageSize, AlbumReportOption, Uid&): saved, then posting is canceled.
pub(crate) unsafe extern "C" fn save_and_share_screenshot(_share: *mut u8, data: *const u8, size: usize) -> u32 {
    let r = save(data, size, 0);
    if r != RESULT_SUCCESS {
        return r;
    }
    RESULT_SHARE_CANCELED
}

/// GetSharePostedEntryId(out, size, ShareId&): nothing was ever posted.
pub(crate) unsafe extern "C" fn get_share_posted_entry_id() -> u32 {
    RESULT_SHARE_FAILED
}
