// nn::time.

use super::super::Entry;

pub(super) static TABLE: &[Entry] = &[
    // nn::time
    Entry("_ZN2nn4time23StandardUserSystemClock3nowEv", func!(crate::horizon::time::system_clock_now())),
    Entry("_ZN2nn4time26StandardNetworkSystemClock3nowEv", func!(crate::horizon::time::system_clock_now())),
    Entry("_ZN2nn4time26StandardNetworkSystemClock21GetSystemClockContextEPNS0_18SystemClockContextE", func!(crate::horizon::time::get_system_clock_context(_))),
    Entry("_ZN2nn4time26StandardNetworkSystemClock20IsAccuracySufficientEv", func!(crate::horizon::time::is_accuracy_sufficient())),
    Entry("_ZN2nn4time19StandardSteadyClock19GetCurrentTimePointEPNS0_20SteadyClockTimePointE", func!(crate::horizon::time::get_current_time_point(_))),
    Entry("_ZN2nn4time25AdjustableUserSystemClock14GetCurrentTimeEPNS0_9PosixTimeE", func!(crate::horizon::time::clock_get_current_time(_))),
    Entry("_ZN2nn4time25AdjustableUserSystemClock3nowEv", func!(crate::horizon::time::system_clock_now())),
    Entry("_ZN2nn4time25AdjustableUserSystemClock21GetSystemClockContextEPNS0_18SystemClockContextE", func!(crate::horizon::time::get_system_clock_context(_))),
    Entry("_ZN2nn4time25AdjustableUserSystemClock6AdjustEv", func!(crate::horizon::time::adjust_clock())),
    Entry("_ZN2nn4time28AdjustableNetworkSystemClock14GetCurrentTimeEPNS0_9PosixTimeE", func!(crate::horizon::time::clock_get_current_time(_))),
    Entry("_ZN2nn4time28AdjustableNetworkSystemClock3nowEv", func!(crate::horizon::time::system_clock_now())),
    Entry("_ZN2nn4time28AdjustableNetworkSystemClock21GetSystemClockContextEPNS0_18SystemClockContextE", func!(crate::horizon::time::get_system_clock_context(_))),
    Entry("_ZN2nn4time28AdjustableNetworkSystemClock6AdjustEv", func!(crate::horizon::time::adjust_clock())),
    Entry("_ZN2nn4time11ToPosixTimeEPiPNS0_9PosixTimeEiRKNS0_12CalendarTimeERKNS0_12TimeZoneRuleE", func!(crate::horizon::time::to_posix_time_with_rule(_, _, _, _, _))),
    Entry("_ZN2nn4time10InitializeEv", func!(crate::horizon::time::initialize())),
    Entry("_ZN2nn4time13ClockSnapshot29CreateWithStandardSystemClockEPS1_", func!(crate::horizon::time::clock_snapshot_create(_))),
    // The adjustable clock is the user clock here, as the standard one: the same snapshot.
    Entry("_ZN2nn4time13ClockSnapshot31CreateWithAdjustableSystemClockEPS1_", func!(crate::horizon::time::clock_snapshot_create(_))),
    Entry("_ZN2nn4time11ToPosixTimeEPiPNS0_9PosixTimeEiRKNS0_12CalendarTimeE", func!(crate::horizon::time::to_posix_time(_, _, _, _))),
    Entry(
        "_ZN2nn4time23StandardUserSystemClock21GetSystemClockContextEPNS0_18SystemClockContextE",
        func!(crate::horizon::time::get_system_clock_context(_)),
    ),
    Entry("_ZN2nn4time13ClockSnapshotC1Ev", func!(crate::horizon::time::clock_snapshot_ctor(_))),
    Entry("_ZN2nn4time13IsInitializedEv", func!(crate::horizon::time::is_initialized())),
    Entry("_ZN2nn4time14ToCalendarTimeEPNS0_12CalendarTimeEPNS0_22CalendarAdditionalInfoERKNS0_9PosixTimeE", func!(crate::horizon::time::to_calendar_time(_, _, _))),
    Entry("_ZN2nn4time14ToCalendarTimeEPNS0_12CalendarTimeEPNS0_22CalendarAdditionalInfoERKNS0_9PosixTimeERKNS0_12TimeZoneRuleE", func!(crate::horizon::time::to_calendar_time_with_rule(_, _, _, _))),
    Entry("_ZN2nn4time16LoadTimeZoneRuleEPNS0_12TimeZoneRuleERKNS0_12LocationNameE", func!(crate::horizon::time::load_time_zone_rule(_, _))),
    Entry("_ZN2nn4time18ToPosixTimeFromUtcERKNS0_12CalendarTimeE", func!(crate::horizon::time::to_posix_time_from_utc(_))),
    Entry("_ZN2nn4time19StandardSteadyClock3nowEv", func!(crate::horizon::time::steady_clock_now())),
    Entry("_ZN2nn4time19ToCalendarTimeInUtcERKNS0_9PosixTimeE", func!(crate::horizon::time::to_calendar_time_in_utc(_))),
    Entry("_ZN2nn4time20CalculateSpanBetweenEPNS_8TimeSpanERKNS0_13ClockSnapshotES5_", func!(crate::horizon::time::calculate_span_between(_, _, _))),
    Entry("_ZN2nn4time21GetDeviceLocationNameEPNS0_12LocationNameE", func!(crate::horizon::time::get_device_location_name(_))),
    Entry("_ZN2nn4time23StandardUserSystemClock14GetCurrentTimeEPNS0_9PosixTimeE", func!(crate::horizon::time::clock_get_current_time(_))),
    Entry("_ZN2nn4time26StandardNetworkSystemClock14GetCurrentTimeEPNS0_9PosixTimeE", func!(crate::horizon::time::clock_get_current_time(_))),
    Entry("_ZN2nn4time48CalculateStandardUserSystemClockDifferenceByUserERKNS0_13ClockSnapshotES3_", func!(crate::horizon::time::user_clock_difference(_, _))),
    Entry("_ZN2nn4time8FinalizeEv", func!(crate::horizon::time::finalize())),
];
