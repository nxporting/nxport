// nn::time as the game calls it: clocks and time spans.

use super::nn::*;

pub(crate) unsafe extern "C" fn initialize() -> u32 {
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn finalize() -> u32 {
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn is_initialized() -> bool {
    true
}

pub(crate) unsafe extern "C" fn clock_get_current_time(out: *mut i64) -> u32 {
    if !out.is_null() {
        *out = unix_now();
    }
    RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn steady_clock_now() -> i64 {
    crate::platform::clock::now_ns() as i64
}

// ClockSnapshot is 208 bytes. Our layout: +0 user posix secs, +8 steady ns.
pub(crate) unsafe extern "C" fn clock_snapshot_ctor(snap: *mut u8) {
    if !snap.is_null() {
        std::ptr::write_bytes(snap, 0, 208);
    }
}

pub(crate) unsafe extern "C" fn clock_snapshot_create(snap: *mut u8) {
    if !snap.is_null() {
        std::ptr::write_bytes(snap, 0, 208);
        *(snap as *mut i64) = unix_now();
        *(snap.add(8) as *mut i64) = crate::horizon::time::steady_clock_now();
    }
}

pub(crate) unsafe extern "C" fn calculate_span_between(
    out: *mut i64,
    from: *const u8,
    to: *const u8,
) -> bool {
    if out.is_null() || from.is_null() || to.is_null() {
        return false;
    }
    let (a, b) = (*(from.add(8) as *const i64), *(to.add(8) as *const i64));
    *out = b - a;
    true
}

pub(crate) unsafe extern "C" fn user_clock_difference(from: *const u8, to: *const u8) -> i64 {
    if from.is_null() || to.is_null() {
        return 0;
    }
    (*(to as *const i64) - *(from as *const i64)) * 1_000_000_000
}

pub(crate) unsafe extern "C" fn to_calendar_time(cal: *mut u8, info: *mut u8, posix: *const i64) -> u32 {
    let t = if posix.is_null() { 0 } else { *posix };
    let (tm, name, dst, off) = crate::platform::os::local_time(t);
    fill_calendar(&tm, cal, info, name.as_bytes(), dst, off);
    RESULT_SUCCESS
}

// TimeZoneRule is opaque to the game (0x4000 bytes): ours holds a tag and the location name it was loaded from. Only the
// zone GetDeviceLocationName reports (UTC) is known; there is no time zone database to build others from.
const RULE_TAG: u64 = u64::from_le_bytes(*b"nxtzrule");
/// The time service's result for a location it has no rule for (module 116, description 989).
const RESULT_TIME_ZONE_NOT_FOUND: u32 = 116 | (989 << 9);

/// nn::time::LoadTimeZoneRule(TimeZoneRule*, const LocationName&). The Epic Online Services NRO (Among Us) loads the
/// device's rule in a static constructor and converts the current time with it.
pub(crate) unsafe extern "C" fn load_time_zone_rule(rule: *mut u8, name: *const u8) -> u32 {
    if rule.is_null() || name.is_null() {
        return RESULT_TIME_ZONE_NOT_FOUND;
    }
    let n = std::slice::from_raw_parts(name, 36);
    let n = &n[..n.iter().position(|&c| c == 0).unwrap_or(36)];
    if n != b"UTC" {
        eprintln!("[!] nn::time::LoadTimeZoneRule: no rule for {:?}", String::from_utf8_lossy(n));
        return RESULT_TIME_ZONE_NOT_FOUND;
    }
    std::ptr::write_bytes(rule, 0, 8 + 36);
    *(rule as *mut u64) = RULE_TAG;
    std::ptr::copy_nonoverlapping(n.as_ptr(), rule.add(8), n.len());
    RESULT_SUCCESS
}

/// nn::time::ToCalendarTime(CalendarTime*, CalendarAdditionalInfo*, const PosixTime&, const TimeZoneRule&).
pub(crate) unsafe extern "C" fn to_calendar_time_with_rule(cal: *mut u8, info: *mut u8, posix: *const i64, rule: *const u8) -> u32 {
    if rule.is_null() || *(rule as *const u64) != RULE_TAG || posix.is_null() {
        return RESULT_TIME_ZONE_NOT_FOUND;
    }
    // Loaded rules are UTC only (load_time_zone_rule).
    let tm = crate::platform::os::utc_time(*posix);
    fill_calendar(&tm, cal, info, b"UTC", false, 0);
    RESULT_SUCCESS
}

/// nn::time::ToCalendarTimeInUtc(const PosixTime&) -> CalendarTime (8-byte struct, returned in x0).
pub(crate) unsafe extern "C" fn to_calendar_time_in_utc(posix: *const i64) -> u64 {
    let tm = crate::platform::os::utc_time(if posix.is_null() { 0 } else { *posix });
    let mut cal = [0u8; 8];
    fill_calendar(
        &tm,
        cal.as_mut_ptr(),
        std::ptr::null_mut(),
        b"UTC",
        false,
        0,
    );
    u64::from_le_bytes(cal)
}

/// nn::time::ToPosixTimeFromUtc(const CalendarTime&) -> PosixTime (8-byte struct, returned in x0).
pub(crate) unsafe extern "C" fn to_posix_time_from_utc(cal: *const u8) -> i64 {
    if cal.is_null() {
        return 0;
    }
    let mut tm: libc::tm = std::mem::zeroed();
    tm.tm_year = *(cal as *const i16) as i32 - 1900;
    tm.tm_mon = *cal.add(2) as i32 - 1;
    tm.tm_mday = *cal.add(3) as i32;
    tm.tm_hour = *cal.add(4) as i32;
    tm.tm_min = *cal.add(5) as i32;
    tm.tm_sec = *cal.add(6) as i32;
    crate::platform::os::from_utc_time(&mut tm)
}

/// nn::time::GetDeviceLocationName(LocationName*): 36-byte time zone name (the SDK's own asks the time service).
pub(crate) unsafe extern "C" fn get_device_location_name(out: *mut u8) {
    if !out.is_null() {
        std::ptr::write_bytes(out, 0, 36);
        std::ptr::copy_nonoverlapping(b"UTC".as_ptr(), out, 3);
    }
}
// ── nn::time ─────────────────────────────────────────────────────────────────────────────────
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// CalendarTime { i16 year; i8 month, day, hour, minute, second }  (8 bytes)
// CalendarAdditionalInfo { i32 dayOfWeek; i32 yearDay; TimeZone { char name[8]; bool dst; i32 utcOffset } }
pub(crate) unsafe fn fill_calendar(
    tm: &libc::tm,
    cal: *mut u8,
    info: *mut u8,
    name: &[u8],
    dst: bool,
    off: i32,
) {
    if !cal.is_null() {
        *(cal as *mut i16) = (tm.tm_year + 1900) as i16;
        *cal.add(2) = (tm.tm_mon + 1) as u8;
        *cal.add(3) = tm.tm_mday as u8;
        *cal.add(4) = tm.tm_hour as u8;
        *cal.add(5) = tm.tm_min as u8;
        *cal.add(6) = tm.tm_sec as u8;
    }
    if !info.is_null() {
        *(info as *mut i32) = tm.tm_wday;
        *(info.add(4) as *mut i32) = tm.tm_yday;
        std::ptr::write_bytes(info.add(8), 0, 16);
        let n = name.len().min(7);
        std::ptr::copy_nonoverlapping(name.as_ptr(), info.add(8), n);
        *info.add(16) = dst as u8;
        *(info.add(20) as *mut i32) = off;
    }
}
