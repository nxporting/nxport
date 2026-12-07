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

/// nn::time::StandardSteadyClock::now(): the steady clock in whole seconds (an 8-byte TimePoint in x0).
pub(crate) unsafe extern "C" fn steady_clock_now() -> i64 {
    steady_ns() / 1_000_000_000
}

/// The steady clock in nanoseconds, for the engine's own snapshots.
fn steady_ns() -> i64 {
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
        *(snap.add(8) as *mut i64) = steady_ns();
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

/// nn::time::CalculateStandardUserSystemClockDifferenceByUser(from, to) -> TimeSpan: how far the USER moved the clock
/// between the snapshots (not the time that passed). The clock here is the host's and the game cannot set it: 0.
pub(crate) unsafe extern "C" fn user_clock_difference(_from: *const u8, _to: *const u8) -> i64 {
    0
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

/// nn::time::ToPosixTime(int* count, PosixTime* out, int max, const CalendarTime&): the POSIX times at which the device's
/// zone (the host's local zone, as ToCalendarTime has it) shows `cal`, ascending: none in a daylight-saving gap, two
/// in an overlap. Each UTC offset in effect within a day of it gives a candidate, kept if it maps back to `cal`.
pub(crate) unsafe extern "C" fn to_posix_time(count: *mut i32, out: *mut i64, max: i32, cal: *const u8) -> u32 {
    let found = if cal.is_null() { Vec::new() } else { local_to_posix(cal) };
    let n = found.len().min(max.max(0) as usize);
    if !out.is_null() {
        std::ptr::copy_nonoverlapping(found.as_ptr(), out, n);
    }
    if !count.is_null() {
        *count = n as i32;
    }
    RESULT_SUCCESS
}

unsafe fn local_to_posix(cal: *const u8) -> Vec<i64> {
    let utc = to_posix_time_from_utc(cal);
    let shows_cal = |t: i64| {
        let (tm, ..) = crate::platform::os::local_time(t);
        (tm.tm_year + 1900) as i16 == *(cal as *const i16)
            && (tm.tm_mon + 1) as u8 == *cal.add(2)
            && tm.tm_mday as u8 == *cal.add(3)
            && tm.tm_hour as u8 == *cal.add(4)
            && tm.tm_min as u8 == *cal.add(5)
            && tm.tm_sec as u8 == *cal.add(6)
    };
    let mut found = Vec::new();
    for probe in [utc - 86_400, utc, utc + 86_400] {
        let (.., offset) = crate::platform::os::local_time(probe);
        let t = utc - offset as i64;
        if shows_cal(t) && !found.contains(&t) {
            found.push(t);
        }
    }
    found.sort_unstable();
    found
}

/// The steady clock's source id in time points (nn::util::Uuid). Horizon makes a new one when the steady clock is reset;
/// ours never is within a run.
const STEADY_CLOCK_SOURCE: [u8; 16] = *b"nxport-steadyclk";

/// nn::time::StandardUserSystemClock::GetSystemClockContext(SystemClockContext*): { i64 offset; SteadyClockTimePoint
/// { i64 value; Uuid source } }, 0x20 bytes, with the user clock = offset + the steady clock's seconds.
pub(crate) unsafe extern "C" fn get_system_clock_context(out: *mut u8) -> u32 {
    if !out.is_null() {
        let steady = steady_clock_now();
        (out as *mut i64).write_unaligned(unix_now() - steady);
        (out.add(8) as *mut i64).write_unaligned(steady);
        std::ptr::copy_nonoverlapping(STEADY_CLOCK_SOURCE.as_ptr(), out.add(16), 16);
    }
    RESULT_SUCCESS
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

#[cfg(test)]
mod to_posix_time_tests {
    use super::*;

    /// Whatever the host's zone: the local calendar time of a moment converts back to that moment (among at most two
    /// candidates), and the user clock context adds up to the current time.
    #[test]
    fn local_calendar_round_trips() {
        for t in [0i64, 1_700_000_000, 1_711_846_800, 1_730_000_000] {
            let mut cal = [0u16; 4];
            unsafe { to_calendar_time(cal.as_mut_ptr() as *mut u8, std::ptr::null_mut(), &t) };
            let (mut n, mut out) = (0i32, [0i64; 2]);
            assert_eq!(unsafe { to_posix_time(&mut n, out.as_mut_ptr(), 2, cal.as_ptr() as *const u8) }, RESULT_SUCCESS);
            assert!((1..=2).contains(&n), "{t}: {n} candidates");
            assert!(out[..n as usize].contains(&t), "{t}: {:?}", &out[..n as usize]);
        }
        let mut ctx = [0u64; 4];
        unsafe { get_system_clock_context(ctx.as_mut_ptr() as *mut u8) };
        let (offset, steady) = (ctx[0] as i64, ctx[1] as i64);
        assert!((offset + steady - unix_now()).abs() <= 1);
    }
}

/// nn::time::Standard{User,Network}SystemClock::now() and the adjustable clocks' now(): POSIX seconds (an 8-byte
/// PosixTime in x0). All system clocks are the host's clock here.
pub(crate) unsafe extern "C" fn system_clock_now() -> i64 {
    unix_now()
}

/// nn::time::StandardNetworkSystemClock::IsAccuracySufficient(): the host clock is taken as accurate.
pub(crate) unsafe extern "C" fn is_accuracy_sufficient() -> bool {
    true
}

/// nn::time::StandardSteadyClock::GetCurrentTimePoint(SteadyClockTimePoint*) -> Result: { i64 seconds; Uuid source }.
pub(crate) unsafe extern "C" fn get_current_time_point(out: *mut u8) -> u32 {
    if !out.is_null() {
        (out as *mut i64).write_unaligned(steady_clock_now());
        std::ptr::copy_nonoverlapping(STEADY_CLOCK_SOURCE.as_ptr(), out.add(8), 16);
    }
    RESULT_SUCCESS
}

/// nn::time::Adjustable{User,Network}SystemClock::Adjust(): corrects the clock from the network; the host's already is.
pub(crate) unsafe extern "C" fn adjust_clock() {}

/// nn::time::ToPosixTime(int*, PosixTime*, int, const CalendarTime&, const TimeZoneRule&): with the one rule
/// LoadTimeZoneRule gives (UTC), exactly one time.
pub(crate) unsafe extern "C" fn to_posix_time_with_rule(count: *mut i32, out: *mut i64, max: i32, cal: *const u8, _rule: *const u8) -> u32 {
    let n = if cal.is_null() || max < 1 { 0 } else { 1 };
    if n == 1 && !out.is_null() {
        *out = to_posix_time_from_utc(cal);
    }
    if !count.is_null() {
        *count = n;
    }
    RESULT_SUCCESS
}
