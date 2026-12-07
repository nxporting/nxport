// nn::ec as the game calls it: shop service accessors, reported as unavailable.


pub(crate) unsafe extern "C" fn initialize_for_shop_service_accessors(_work: *mut u8, _size: usize) -> u32 {
    0
}

/// nn::ec::FinalizeForShopServiceAccessors() -> Result.
pub(crate) unsafe extern "C" fn finalize_for_shop_service_accessors() -> u32 {
    0
}

pub(crate) unsafe extern "C" fn accessor_initialize(_this: *mut u8, _service: *const u8) -> u32 {
    0
}

/// nn::ec::ShopServiceAccessor::Finalize() -> Result.
pub(crate) unsafe extern "C" fn accessor_finalize(_this: *mut u8) -> u32 {
    0
}

pub(crate) unsafe extern "C" fn accessor_request(
    _this: *mut u8,
    _resp: *mut u8,
    _uid: *const u8,
    _method: i32,
    _path: *const u8,
    _post: *const u8,
    _timeout: i64,
) -> u32 {
    EC_INTERNET_REQUEST_NOT_ACCEPTED
}

pub(crate) unsafe extern "C" fn response_try_wait(_this: *mut u8) -> bool {
    true
}

pub(crate) unsafe extern "C" fn response_cancel(_this: *mut u8) {}

pub(crate) unsafe extern "C" fn response_get_size(_this: *mut u8, out: *mut usize) -> u32 {
    if !out.is_null() {
        *out = 0;
    }
    EC_INTERNET_REQUEST_NOT_ACCEPTED
}

pub(crate) unsafe extern "C" fn response_get(_this: *mut u8, _buf: *mut u8, _size: usize) -> u32 {
    EC_INTERNET_REQUEST_NOT_ACCEPTED
}

/// Opens the eShop product page applet; nothing to show.
pub(crate) unsafe extern "C" fn show_shop_product_details(ns_uid: u64, _user: *const u8) {
    println!(
        "[+] HLE: nn::ec::ShowShopProductDetails(nsUid={:#x}): no eShop",
        ns_uid
    );
}
// nn::ec (shop access): no network. The library initializes; requests fail
// with ResultInternetRequestNotAccepted (module 164, description 56). Constructors / destructors run
// in the SDK.
pub(crate) const EC_INTERNET_REQUEST_NOT_ACCEPTED: u32 = 164 | (56 << 9);

/// nn::ec::ShowShopAddOnContentList(ApplicationId, const UserHandle&): opens the eShop's add-on content list (Captain
/// Toad's title-screen eShop button). Unbound, the SDK started the shop applet and read through a null pointer, as no
/// applet system runs here; returns as when the player closes the shop.
pub(crate) unsafe extern "C" fn show_shop_add_on_content_list(application_id: u64, _user: *const u8) {
    println!("[+] HLE: nn::ec::ShowShopAddOnContentList(application {application_id:#018x}): no eShop");
}
