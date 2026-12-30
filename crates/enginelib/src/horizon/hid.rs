// nn::hid as the game calls it: controllers (Npad styles, states, handles), six-axis sensors, vibration and touch.

use crate::horizon::call_log::*;
use std::sync::Mutex as StdMutex;


pub(crate) unsafe extern "C" fn initialize_npad() {
    println!("[+] HLE: nn::hid::InitializeNpad() called");
}

pub(crate) unsafe extern "C" fn set_supported_npad_id_type(_npad_ids: *const u32, count: usize) {
    println!(
        "[+] HLE: nn::hid::SetSupportedNpadIdType(count={}) called",
        count
    );
}

pub(crate) unsafe extern "C" fn set_supported_npad_style_set(style_set: u32) {
    println!(
        "[+] HLE: nn::hid::SetSupportedNpadStyleSet(0x{:X}) called",
        style_set
    );
    HID_SUPPORTED_STYLES.store(style_set, std::sync::atomic::Ordering::Relaxed);
}

/// BindNpadStyleSetUpdateEvent(const NpadIdType&, SystemEventType*, EventClearMode): the event a game waits on to
/// re-read an Npad's styles. Our controllers are connected from the start, so it begins signaled once (the update
/// a connection gives on the console). The SDK's own implementation opens hid over IPC, which is not emulated.
pub(crate) unsafe extern "C" fn bind_npad_style_set_update_event(_id: *const u32, event: *mut u8, _clear_mode: i32) {
    if !event.is_null() {
        crate::horizon::os::objects::hle_system_event_register_signaled(event as usize);
    }
}

pub(crate) unsafe extern "C" fn get_supported_npad_style_set() -> u32 {
    HID_SUPPORTED_STYLES.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) unsafe extern "C" fn get_npad_joy_hold_type() -> i32 {
    HID_HOLD_TYPE.load(std::sync::atomic::Ordering::Relaxed)
}

/// NpadJoyAssignmentMode: Dual = 0 (one Npad, both Joy-Con or a full controller), which is what the input layer reports.
pub(crate) unsafe extern "C" fn get_npad_joy_assignment(_id: *const u32) -> i32 {
    0
}

/// Assignment-mode and LR-assignment changes, Joy-Con swaps and the strap guide applet: one fixed controller layout.
pub(crate) unsafe extern "C" fn assignment_noop() {}

/// GetTouchScreenState<16>: {i64 samplingNumber, i32 count, reserved[4], TouchState touches[N]},
/// TouchState (0x28): {i64 deltaTime, u32 attributes (bit 0 Start, bit 1 End), i32 fingerId, i32 x, i32 y,
/// i32 diameterX, i32 diameterY, i32 rotationAngle, reserved[4]}, coordinates in the 1280x720 panel. The capacity N is
/// part of the imported symbol: only the <16> instantiation is bound to this function.
pub(crate) unsafe extern "C" fn get_touch_screen_state(out: *mut u8) {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| println!("[+] HLE: nn::hid::GetTouchScreenState<16> polled (window mouse / touches are the touch screen)"));
    write_touch_screen_state(out, 16);
}

pub(crate) unsafe extern "C" fn get_touch_screen_state1(out: *mut u8) {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| println!("[+] HLE: nn::hid::GetTouchScreenState<1> polled (window mouse / touches are the touch screen)"));
    write_touch_screen_state(out, 1);
}

pub(crate) unsafe extern "C" fn get_touch_screen_state5(out: *mut u8) {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| println!("[+] HLE: nn::hid::GetTouchScreenState<5> polled (window mouse / touches are the touch screen)"));
    write_touch_screen_state(out, 5);
}

pub(crate) unsafe extern "C" fn get_six_axis_sensor_state(out: *mut u8, _handle: *const u32) {
    if out.is_null() {
        return;
    }
    crate::host::input::log_hid("GetSixAxisSensorState", if _handle.is_null() { u32::MAX } else { *_handle }, 1);
    let samp = six_axis_sample_number();
    let mut state = SixAxisSensorState::default();
    state.sampling_number = samp;
    with_motion(&mut state);
    std::ptr::copy_nonoverlapping(&state, out as *mut SixAxisSensorState, 1);
}

pub(crate) unsafe extern "C" fn get_six_axis_sensor_states(
    out: *mut u8,
    count: i32,
    _handle: *const u32,
) -> i32 {
    if out.is_null() || count <= 0 {
        return 0;
    }
    // (the handle's first word: its type and npad id, as the game made it)
    crate::host::input::log_hid("GetSixAxisSensorStates", if _handle.is_null() { u32::MAX } else { *_handle }, count);
    let n = count.min(16) as usize;
    let samp = six_axis_sample_number();
    let states_ptr = out as *mut SixAxisSensorState;
    for i in 0..n {
        let mut state = SixAxisSensorState::default();
        state.sampling_number = samp - i as i64;
        with_motion(&mut state);
        std::ptr::copy_nonoverlapping(&state, states_ptr.add(i), 1);
    }
    n as i32
}

pub(crate) unsafe extern "C" fn is_six_axis_sensor_at_rest(_handle: *const u32) -> bool {
    true
}

/// nn::hid::IsUnintendedHomeButtonInputProtectionEnabled(const NpadIdType&) -> bool. Unbound, the SDK ran its own
/// implementation, which opens hid by IPC and aborts (Super Smash Bros. Ultimate's first-frame abort, result 0x4E).
/// No home button on this host: protection is off.
pub(crate) unsafe extern "C" fn is_unintended_home_button_input_protection_enabled(_npad_id: *const u32) -> bool {
    false
}

/// nn::hid::GetPlayerLedPattern(const NpadIdType&) -> NpadLedPattern. Unbound, the SDK ran its own impl, which opens hid
/// by IPC and aborts (Super Smash Bros. Ultimate's first-frame abort, result 0x4E). Returns the player-1 pattern (LED 1
/// lit); the value is cosmetic (the controller's player-number indicator).
pub(crate) unsafe extern "C" fn get_player_led_pattern(_npad_id: *const u32) -> u32 {
    1
}

pub(crate) unsafe extern "C" fn get_npad_style_set(_npad_id: *const u32) -> u32 {
    let id = if _npad_id.is_null() {
        u32::MAX
    } else {
        *_npad_id
    };
    crate::host::input::log_hid("GetNpadStyleSet", id, 0);
    // NpadId: No1..No8 (0..7), Handheld (0x20).
    // In docked/standard setup, players 0..7 report FullKey (bit 0 = 1) if their controller is connected.
    // Handheld (0x20) reports 0 to preserve docked Pro Controller behavior for games like TotK / MK8D.
    if id < 8 && crate::host::input::is_player_connected(id as usize) {
        1
    } else {
        0
    }
}

/// nn::hid ResultNpadColorNotAvailable (202, 603) and ResultNpadControllerNotConnected (202, 604).
const RESULT_NPAD_COLOR_NOT_AVAILABLE: u32 = 202 | 603 << 9;
const RESULT_NPAD_CONTROLLER_NOT_CONNECTED: u32 = 202 | 604 << 9;

/// GetNpadControllerColor(NpadControllerColor*, const NpadIdType&): the body and button colours (RGBA, alpha 255) of
/// the full-key controller each connected player reports (Ryujinx's default grey Pro Controller).
pub(crate) unsafe extern "C" fn get_npad_controller_color(out: *mut [u8; 8], id: *const u32) -> u32 {
    if id.is_null() || get_npad_style_set(id) == 0 {
        return RESULT_NPAD_CONTROLLER_NOT_CONNECTED;
    }
    if !out.is_null() {
        *out = [0x82, 0x82, 0x82, 0xff, 0x0f, 0x0f, 0x0f, 0xff];
    }
    0
}

/// GetNpadControllerColor(left, right, const NpadIdType&): Joy-Con colours, for Joy-Con and handheld styles only; our
/// players are full-key controllers, so the colours are not available there. The SDK's own version reads shared memory
/// the engine does not provide, and aborts on the result.
pub(crate) unsafe extern "C" fn get_npad_controller_color_pair(_left: *mut [u8; 8], _right: *mut [u8; 8], id: *const u32) -> u32 {
    if id.is_null() || get_npad_style_set(id) == 0 {
        return RESULT_NPAD_CONTROLLER_NOT_CONNECTED;
    }
    RESULT_NPAD_COLOR_NOT_AVAILABLE
}

/// GetNpadState(State*, const NpadIdType&): the single-state form of GetNpadStates (the SDK's own version needs hid
/// state the engine does not create).
pub(crate) unsafe extern "C" fn get_npad_state(out: *mut NpadFullKeyState, id: *const u32) {
    get_npad_states(out, 1, id);
}

pub(crate) unsafe extern "C" fn get_npad_states(
    states: *mut NpadFullKeyState,
    count: i32,
    _npad_id: *const u32,
) -> i32 {
    crate::host::input::log_hid(
        "GetNpadStates(FullKey)",
        if _npad_id.is_null() {
            u32::MAX
        } else {
            *_npad_id
        },
        count,
    );
    npad_states(states, count, _npad_id)
}

/// GetTouchScreenStates<16>(states, count): the latest state only.
pub(crate) unsafe extern "C" fn get_touch_screen_states(out: *mut u8, count: i32) -> i32 {
    if count < 1 {
        return 0;
    }
    write_touch_screen_state(out, 16);
    1
}

pub(crate) unsafe extern "C" fn get_npad_joy_dual_states(
    states: *mut NpadFullKeyState,
    count: i32,
    npad_id: *const u32,
) -> i32 {
    crate::host::input::log_hid(
        "GetNpadStates(JoyDual)",
        if npad_id.is_null() {
            u32::MAX
        } else {
            *npad_id
        },
        count,
    );
    unconnected_states(states, count)
}

/// GetNpadStates / GetNpadState of a style the controller does not have (our players report the full-key style only,
/// GetNpadStyleSet): one state with no buttons, centred sticks and no connection attributes, as the console's rings
/// for such styles hold (Ryujinx writes empty states to them).
unsafe fn unconnected_states(states: *mut NpadFullKeyState, count: i32) -> i32 {
    if states.is_null() || count <= 0 {
        return 0;
    }
    std::ptr::write(
        states,
        NpadFullKeyState {
            sampling_number: SAMPLING_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            buttons: 0,
            analog_stick_l_x: 0,
            analog_stick_l_y: 0,
            analog_stick_r_x: 0,
            analog_stick_r_y: 0,
            attributes: 0,
            _reserved: 0,
        },
    );
    1
}

/// GetNpadState of a Joy-Con, dual or handheld style: see unconnected_states.
pub(crate) unsafe extern "C" fn get_npad_state_unconnected(out: *mut NpadFullKeyState, _id: *const u32) {
    unconnected_states(out, 1);
}

/// GetNpadStates of a single Joy-Con style: see unconnected_states.
pub(crate) unsafe extern "C" fn get_npad_joy_single_states(states: *mut NpadFullKeyState, count: i32, id: *const u32) -> i32 {
    crate::host::input::log_hid("GetNpadStates(JoyLeft/JoyRight)", if id.is_null() { u32::MAX } else { *id }, count);
    unconnected_states(states, count)
}

pub(crate) unsafe extern "C" fn get_npad_handheld_states(
    states: *mut NpadFullKeyState,
    count: i32,
    npad_id: *const u32,
) -> i32 {
    crate::host::input::log_hid(
        "GetNpadStates(Handheld)",
        if npad_id.is_null() {
            u32::MAX
        } else {
            *npad_id
        },
        count,
    );
    unconnected_states(states, count)
}

pub(crate) unsafe extern "C" fn get_six_axis_sensor_handles(
    handles: *mut u32,
    count: i32,
    _npad_id: *const u32,
    style: u32,
) -> i32 {
    // Returns the number of handles obtained, which depends on the style (count is only the
    // buffer's capacity). Per style as in Ryujinx's Npad: FullKey 1, Handheld 2 (both Joy-Con), JoyDual 2, JoyLeft /
    // JoyRight 1. Kirby loops over the count returned, writing each sensor's state into a stack array sized for the
    // real count.
    let sensors = if style & 0b0110 != 0 { 2 } else { 1 }; // Handheld (bit 1) / JoyDual (bit 2)
    let n = sensors.min(count.max(0));
    if !handles.is_null() {
        for i in 0..n {
            *handles.add(i as usize) = (i + 1) as u32;
        }
    }
    n
}

pub(crate) unsafe extern "C" fn get_vibration_device_handles(
    handles: *mut u32,
    count: i32,
    _npad_id: *const u32,
    style: u32,
) -> i32 {
    // Like GetSixAxisSensorHandles: the number of vibration devices the style has (one per motor: Pro Controller,
    // handheld and Joy-Con pair 2; a single Joy-Con 1), not the buffer's capacity.
    let devices = if style & 0b11000 != 0 && style & 0b00111 == 0 {
        1
    } else {
        2
    }; // JoyLeft (bit 3) / JoyRight (bit 4)
    let n = devices.min(count.max(0));
    if !handles.is_null() {
        for i in 0..n {
            *handles.add(i as usize) = (i + 1) as u32;
        }
    }
    n
}

pub(crate) unsafe extern "C" fn start_six_axis_sensor(_handle: *const u32) -> i32 {
    println!("[+] HLE: nn::hid::StartSixAxisSensor called -> returning 0");
    0
}

pub(crate) unsafe extern "C" fn stop_six_axis_sensor(_handle: *const u32) -> i32 {
    0
}

pub(crate) unsafe extern "C" fn initialize_vibration_device(_handle: *const u32) -> i32 {
    println!("[+] HLE: nn::hid::InitializeVibrationDevice called -> returning 0");
    0
}

pub(crate) unsafe extern "C" fn set_npad_joy_hold_type(_hold_type: i32) {
    HID_HOLD_TYPE.store(_hold_type, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) unsafe extern "C" fn send_vibration_value(
    handle: *const u32,
    val: *const [f32; 4],
) -> i32 {
    // nn::hid::VibrationValue: amplitudeLow, frequencyLow, amplitudeHigh, frequencyHigh (host/rumble/core_haptics.rs plays it).
    if !handle.is_null() && !val.is_null() {
        send_vibration(*handle, std::ptr::read_unaligned(val));
    }
    0
}

/// The value a motor is vibrating with: the last one sent to it, or the neutral value (no amplitude at the 160 / 320 Hz
/// resonance frequencies) before any.
pub(crate) unsafe extern "C" fn current_vibration(out: *mut [f32; 4], handle: *const u32) -> i32 {
    if !out.is_null() {
        let sent = if handle.is_null() {
            None
        } else {
            VIBRATION_SENT.lock().unwrap().as_ref().and_then(|m| m.get(&*handle).copied())
        };
        std::ptr::write_unaligned(out, sent.unwrap_or([0.0, 160.0, 0.0, 320.0]));
    }
    0
}

pub(crate) unsafe extern "C" fn send_vibration_values(
    handles: *const u32,
    vals: *const [f32; 4],
    count: i32,
) -> i32 {
    if !handles.is_null() && !vals.is_null() {
        for i in 0..count.max(0) as usize {
            send_vibration(*handles.add(i), std::ptr::read_unaligned(vals.add(i)));
        }
    }
    0
}

pub(crate) unsafe extern "C" fn is_vibration_permitted(out_permitted: *mut bool) -> i32 {
    if !out_permitted.is_null() {
        *out_permitted = crate::host::live::rumble();
    }
    0
}

pub(crate) unsafe extern "C" fn get_vibration_device_info(
    info_out: *mut u32,
    _handle: *const u32,
) -> i32 {
    if !info_out.is_null() {
        *info_out = 1; // LinearResonantActuator (HD Rumble)
        *info_out.add(1) = 1; // Left
    }
    0
}

pub(crate) unsafe extern "C" fn initialize_mouse() -> i32 {
    println!("[+] HLE: nn::hid::InitializeMouse() called -> returning 0");
    0
}

pub(crate) unsafe extern "C" fn initialize_keyboard() -> i32 {
    println!("[+] HLE: nn::hid::InitializeKeyboard() called -> returning 0");
    0
}

pub(crate) unsafe extern "C" fn initialize_touch_screen() -> i32 {
    println!("[+] HLE: nn::hid::InitializeTouchScreen() called -> returning 0");
    0
}

/// MouseState reads so far (the sampling number of the next).
static MOUSE_SAMPLE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// KeyboardState reads so far.
static KEYBOARD_SAMPLE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// nn::hid::MouseState: sampling number, x, y, the deltas and wheel since the last state, 4 reserved bytes, buttons,
/// attributes (bit 1: connected).
fn mouse_state(sample: u64, mouse: Option<crate::host::input::MouseInput>) -> [u8; 0x28] {
    let mut state = [0u8; 0x28];
    state[0..8].copy_from_slice(&sample.to_le_bytes());
    if let Some(m) = mouse {
        for (i, v) in [m.xy[0], m.xy[1], m.delta[0], m.delta[1], m.wheel].iter().enumerate() {
            state[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        state[32..36].copy_from_slice(&m.buttons.to_le_bytes());
        state[36..40].copy_from_slice(&2u32.to_le_bytes());
    }
    state
}

/// nn::hid::KeyboardState: sampling number, modifier bits, attributes (bit 0: connected), then a bit per USB HID usage.
/// Caps, Scroll and Num Lock (modifier bits 8..10) are not reported.
fn keyboard_state(sample: u64, keys: Option<[u64; 4]>) -> [u8; 0x30] {
    let mut state = [0u8; 0x30];
    state[0..8].copy_from_slice(&sample.to_le_bytes());
    if let Some(keys) = keys {
        // Usages 224..231 are left Control, Shift, Alt, GUI, then right Control, Shift, Alt, GUI.
        let held = |usage: u32| (keys[3] >> (usage - 192)) as u32 & 1;
        let modifiers = (held(224) | held(228))
            | (held(225) | held(229)) << 1
            | held(226) << 2
            | held(230) << 3
            | (held(227) | held(231)) << 4;
        state[8..12].copy_from_slice(&modifiers.to_le_bytes());
        state[12..16].copy_from_slice(&1u32.to_le_bytes());
        for (i, word) in keys.iter().enumerate() {
            state[16 + i * 8..24 + i * 8].copy_from_slice(&word.to_le_bytes());
        }
    }
    state
}

/// What a game reading the mouse sees now: nothing connected unless direct mouse access is on.
pub(crate) unsafe extern "C" fn get_mouse_state(state: *mut u8) {
    if !state.is_null() {
        let sample = MOUSE_SAMPLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let bytes = mouse_state(sample, crate::host::input::take_mouse());
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), state, bytes.len());
    }
}

/// The newest state only, as for the keyboard.
pub(crate) unsafe extern "C" fn get_mouse_states(states: *mut u8, count: i32) -> i32 {
    if states.is_null() || count <= 0 {
        return 0;
    }
    crate::horizon::hid::get_mouse_state(states);
    1
}

/// nn::hid::detail::GetMouseStates(int* written, MouseState*, int): takes the count's address and returns a Result.
pub(crate) unsafe extern "C" fn detail_get_mouse_states(written: *mut i32, states: *mut u8, count: i32) -> u32 {
    let n = crate::horizon::hid::get_mouse_states(states, count);
    if !written.is_null() {
        *written = n;
    }
    0
}

/// What a game reading the keyboard sees now: nothing connected unless direct keyboard access is on.
pub(crate) unsafe extern "C" fn get_keyboard_state(state: *mut u8) {
    if !state.is_null() {
        let sample = KEYBOARD_SAMPLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let bytes = keyboard_state(sample, crate::host::input::keyboard_keys());
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), state, bytes.len());
    }
}

/// The newest state only, as there is no history to give: a caller gets one state however many it asks for.
pub(crate) unsafe extern "C" fn get_keyboard_states(states: *mut u8, count: i32) -> i32 {
    if states.is_null() || count <= 0 {
        return 0;
    }
    crate::horizon::hid::get_keyboard_state(states);
    1
}

/// nn::hid::detail::GetKeyboardStates(int* written, KeyboardState*, int): takes the count's address and returns a Result.
pub(crate) unsafe extern "C" fn detail_get_keyboard_states(written: *mut i32, states: *mut u8, count: i32) -> u32 {
    let n = crate::horizon::hid::get_keyboard_states(states, count);
    if !written.is_null() {
        *written = n;
    }
    0
}

pub(crate) unsafe extern "C" fn initialize_debug_pad() {
    println!("[+] HLE: nn::hid::InitializeDebugPad called");
}

/// nn::hid::GetDebugPadState(DebugPadState*) (and detail::, which returns a Result): not connected. The state is 0x20 bytes
/// (i64 sampling number, attributes 0, buttons 0, both sticks 0).
pub(crate) unsafe extern "C" fn get_debug_pad_state(state: *mut u8) -> u32 {
    if !state.is_null() {
        std::ptr::write_bytes(state, 0, 0x20);
        (state as *mut i64).write_unaligned(SAMPLING_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
    }
    0
}

/// nn::hid::MergeSingleJoyAsDualJoy(const NpadIdType&, const NpadIdType&) -> Result: controllers are one already.
pub(crate) unsafe extern "C" fn merge_single_joy_as_dual_joy() -> u32 {
    0
}

pub(crate) unsafe extern "C" fn show_controller_support(
    result_info: *mut u8,
    arg: *const u8,
) -> i32 {
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n < 3 || n % 10000 == 0 {
        let fp = crate::guest_reg!(x29);
        let bytes = if arg.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(arg, 0x20).to_vec()
        };
        println!(
            "[+] HLE: nn::hid::ShowControllerSupport() call #{} arg={:02x?} callers: {}",
            n,
            bytes,
            guest_chain(fp)
        );
    }
    // ControllerSupportResultInfo { int8 playerCount; u8 pad[3]; NpadIdType selectedId; ... }.
    // playerCount == 0 means the user cancelled, and the game then shows the applet again, forever.
    // A real session ends with the requested player count and Npad No1 selected.
    let min_players = if arg.is_null() { 1 } else { (*arg).max(1) };
    let max_players = if arg.is_null() { 8 } else { (*arg.add(1)).max(min_players) };
    // Fewer controllers than the game asks for (Captain Toad's two-player mode asks for exactly two): the screen waits
    // for more (host/controller_prompt.rs); cancelling it is the console's ResultControllerSupportCanceled.
    let Some(players) = crate::host::controller_prompt::wait(min_players, max_players) else {
        return RESULT_CONTROLLER_SUPPORT_CANCELED as i32;
    };
    if !result_info.is_null() {
        // ControllerSupportResultInfo is 8 bytes.
        std::ptr::write_bytes(result_info, 0, 8);
        *(result_info as *mut i8) = players as i8;
        *(result_info.add(4) as *mut u32) = 0; // NpadId::No1
    }
    0
}

/// nn::hid ResultControllerSupportCanceled (202, 3101): the user closed the controller applet.
const RESULT_CONTROLLER_SUPPORT_CANCELED: u32 = 202 | 3101 << 9;

pub(crate) unsafe extern "C" fn initialize_seven_six_axis_sensor(_buf: *mut u8, _size: usize) -> i32 {
    println!("[+] HLE: nn::hid::InitializeSevenSixAxisSensor called");
    0
}

pub(crate) unsafe extern "C" fn finalize_seven_six_axis_sensor() {
    println!("[+] HLE: nn::hid::FinalizeSevenSixAxisSensor called");
}

pub(crate) unsafe extern "C" fn start_seven_six_axis_sensor() -> i32 {
    println!("[+] HLE: nn::hid::StartSevenSixAxisSensor called");
    0
}

pub(crate) unsafe extern "C" fn stop_seven_six_axis_sensor() -> i32 {
    println!("[+] HLE: nn::hid::StopSevenSixAxisSensor called");
    0
}

pub(crate) unsafe extern "C" fn is_seven_six_axis_sensor_at_rest() -> bool {
    true
}

/// Clears the buffer and returns no states. A state is 0x40 bytes (two 64-bit stamps, a reserved word, ten floats); 0x60
/// ran past the end of Captain Toad's 32-state buffer when its Labo VR mode began reading the console's sensor.
pub(crate) unsafe extern "C" fn get_seven_six_axis_sensor_states(out: *mut u8, count: i32) -> i32 {
    if !out.is_null() && count > 0 {
        std::ptr::write_bytes(out, 0, (count as usize) * 0x40);
    }
    0
}

pub(crate) unsafe extern "C" fn reset_seven_six_axis_sensor_timestamp() {
    println!("[+] HLE: nn::hid::ResetSevenSixAxisSensorTimestamp called");
}

pub(crate) unsafe extern "C" fn set_handheld_activation_mode(mode: i64) {
    HANDHELD_ACTIVATION_MODE.store(mode, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) unsafe extern "C" fn get_handheld_activation_mode() -> i64 {
    HANDHELD_ACTIVATION_MODE.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) unsafe extern "C" fn disconnect_npad(_id: *const u8) {}
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub(crate) struct NpadFullKeyState {
    pub sampling_number: i64,
    pub buttons: u64,
    pub analog_stick_l_x: i32,
    pub analog_stick_l_y: i32,
    pub analog_stick_r_x: i32,
    pub analog_stick_r_y: i32,
    pub attributes: u32,
    pub _reserved: u32,
}

pub(crate) static SAMPLING_COUNTER: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);

pub(crate) static HID_SUPPORTED_STYLES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// NpadJoyHoldType: Vertical = 0 (the default), Horizontal = 1.
pub(crate) static HID_HOLD_TYPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Fills a TouchScreenState<n> from the window's contacts (host::input::touches).
pub(crate) unsafe fn write_touch_screen_state(out: *mut u8, n: usize) {
    if out.is_null() {
        return;
    }
    std::ptr::write_bytes(out, 0, 16 + n * 0x28);
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let now = std::time::Instant::now();
    // The touch panel is sampled at ~200 Hz on the console: the sampling number advances with time.
    let sampling = now.duration_since(*T0.get_or_init(|| now)).as_millis() as i64 / 5;
    *(out as *mut i64) = sampling;
    let touches = crate::host::input::touches();
    let count = touches.len().min(n);
    *(out.add(8) as *mut i32) = count as i32;
    for (i, t) in touches.iter().take(count).enumerate() {
        let p = out.add(16 + i * 0x28);
        let mut attributes = 0u32;
        if t.fresh {
            attributes |= 1; // Start
        }
        if t.ended {
            attributes |= 2; // End
        }
        *(p as *mut i64) = 0;
        *(p.add(8) as *mut u32) = attributes;
        *(p.add(12) as *mut i32) = t.finger_id;
        *(p.add(16) as *mut i32) = t.x;
        *(p.add(20) as *mut i32) = t.y;
        *(p.add(24) as *mut i32) = 15; // diameterX / Y: a fingertip
        *(p.add(28) as *mut i32) = 15;
    }
}

/// SixAxisSensorState (96 bytes): 200 Hz accelerometer + gyroscope samples.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct SixAxisSensorState {
    pub delta_ns: i64,
    pub sampling_number: i64,
    pub acceleration: [f32; 3],
    pub angular_velocity: [f32; 3],
    pub angle: [f32; 3],
    pub direction: [f32; 9],
    pub attributes: u32,
    pub _pad: u32,
}

impl Default for SixAxisSensorState {
    fn default() -> Self {
        Self {
            delta_ns: 5_000_000, // 5 ms (200 Hz)
            sampling_number: 0,
            acceleration: [0.0, 0.0, -1.0], // Gravity vector: 1G downwards
            angular_velocity: [0.0, 0.0, 0.0],
            angle: [0.0, 0.0, 0.0],
            direction: [
                1.0, 0.0, 0.0,
                0.0, 1.0, 0.0,
                0.0, 0.0, 1.0,
            ],
            attributes: 1, // SixAxisSensorAttribute_IsConnected
            _pad: 0,
        }
    }
}

/// The six-axis sensor's sample count: one sample every 5 ms (200 Hz), from the host clock (the system tick's rate is
/// the host counter's, not the console's 19.2 MHz).
fn six_axis_sample_number() -> i64 {
    (crate::platform::clock::now_ns() / crate::host::input::SIX_AXIS_SAMPLE_NS) as i64
}

/// The first player's controller motion (host/input/motion.rs), when it has a gyroscope; otherwise the default: flat and still.
pub(crate) fn with_motion(state: &mut SixAxisSensorState) {
    if let Some((acc, w, angle, dir)) = crate::host::input::motion_state(0, state.sampling_number) {
        state.acceleration = acc;
        state.angular_velocity = w;
        state.angle = angle;
        state.direction = dir;
    }
}

/// The shared body of the GetNpadStates overloads (all state structs have the NpadFullKeyState layout).
/// Supports up to 8 players (NpadId No1..No8, plus Handheld mapped to player 0);
pub(crate) unsafe fn npad_states(
    states: *mut NpadFullKeyState,
    count: i32,
    _npad_id: *const u32,
) -> i32 {
    let id = if _npad_id.is_null() {
        u32::MAX
    } else {
        *_npad_id
    };
    let player = match id {
        0..=7 => id as usize,
        0x20 => 0, // Handheld maps to player 0
        _ => usize::MAX,
    };
    let connected = player < crate::host::input::MAX_PLAYERS
        && crate::host::input::is_player_connected(player);
    if states.is_null() || count <= 0 {
        return 0;
    }
    if player == 0 {
        crate::host::input::before_npad_read();
    }
    // Keyboard / controller state mapped by the user's bindings (host/input/state.rs update_npad).
    let (buttons, sticks) = if connected {
        crate::host::input::player_npad_state(player)
    } else {
        (0, [0; 4])
    };
    // --log-hid-buttons: every read that returns pressed buttons (which id / style path the game polls).
    static LOG_BUTTONS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if buttons != 0 && *LOG_BUTTONS.get_or_init(|| crate::settings::get().log.log_hid_buttons) {
        let fp = crate::guest_reg!(x29);
        println!(
            "[hid-buttons] frame {} id {:#x} player {} buttons {:#x} attrs {:#x} callers: {}",
            crate::gpu::backend().presented_frames(),
            id,
            player,
            buttons,
            1,
            guest_chain(fp)
        );
    }
    let n = count.min(1) as usize;
    for i in 0..n {
        let cur = states.add(i);
        std::ptr::write(
            cur,
            NpadFullKeyState {
                sampling_number: SAMPLING_COUNTER
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                buttons: buttons as _,
                analog_stick_l_x: sticks[0],
                analog_stick_l_y: sticks[1],
                analog_stick_r_x: sticks[2],
                analog_stick_r_y: sticks[3],
                attributes: if connected { 1 } else { 0 }, // IsConnected
                _reserved: 0,
            },
        );
    }
    n as i32
}

/// The last vibration value sent to each motor handle.
pub(crate) static VIBRATION_SENT: StdMutex<Option<rustc_hash::FxHashMap<u32, [f32; 4]>>> = StdMutex::new(None);

pub(crate) fn send_vibration(handle: u32, v: [f32; 4]) {
    VIBRATION_SENT.lock().unwrap().get_or_insert_with(Default::default).insert(handle, v);
    crate::host::rumble::set(handle, v);
}
/// Which handheld Joy-Cons count as an active controller (both / either / none); the engine's controller is the
/// keyboard / gamepad, so the mode is only kept for the game to read back.
pub(crate) static HANDHELD_ACTIVATION_MODE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

// ---- gestures, debug pad, communication mode, six-axis fusion settings, firmware update ----
// Without these the game's SDK code asks the hid service over IPC, which nxport does not serve.

/// nn::hid::InitializeGesture(): nothing to connect to.
pub(crate) unsafe extern "C" fn initialize_gesture() {}

/// nn::hid::GetGestureStates(GestureState*, int) -> int: no gesture states (there is no gesture recognizer; the
/// console reports none in docked mode, where the touch screen is out of reach).
pub(crate) unsafe extern "C" fn get_gesture_states(_out: *mut u8, _count: i32) -> i32 {
    0
}

/// nn::hid::GetDebugPadStates(DebugPadState*, int) -> int: the debug pad is not connected: each 32-byte state is zero
/// (attributes 0: not connected) but for its sampling number, newest first.
pub(crate) unsafe extern "C" fn get_debug_pad_states(out: *mut u8, count: i32) -> i32 {
    let n = count.max(0) as usize;
    if out.is_null() || n == 0 {
        return 0;
    }
    let top = SAMPLING_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    for i in 0..n {
        let s = out.add(32 * i);
        std::ptr::write_bytes(s, 0, 32);
        (s as *mut i64).write_unaligned(top - i as i64);
    }
    n as i32
}

/// nn::hid::IsVibrationPermitted(): the Vibration setting.
pub(crate) unsafe extern "C" fn is_vibration_permitted_now() -> bool {
    crate::host::live::rumble()
}

static COMMUNICATION_MODE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// nn::hid::GetNpadCommunicationMode(): the mode last set (wireless timing has no host meaning).
pub(crate) unsafe extern "C" fn get_npad_communication_mode() -> i32 {
    COMMUNICATION_MODE.load(std::sync::atomic::Ordering::Relaxed)
}

/// nn::hid::SetNpadCommunicationMode(NpadCommunicationMode).
pub(crate) unsafe extern "C" fn set_npad_communication_mode(mode: i32) {
    COMMUNICATION_MODE.store(mode, std::sync::atomic::Ordering::Relaxed);
}

/// A sensor's fusion settings before the game changes them: on, revisePower 0.03, reviseRange 0.4 (Reset goes back to these).
const FUSION_DEFAULT: (bool, f32, f32) = (true, 0.03, 0.4);

/// Six-axis sensor fusion settings per SixAxisSensorHandle (u32): (enabled, revisePower, reviseRange). Stored and
/// answered back; the host has no fusion to apply them to.
fn fusion() -> &'static std::sync::Mutex<std::collections::HashMap<u32, (bool, f32, f32)>> {
    static F: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, (bool, f32, f32)>>> = std::sync::OnceLock::new();
    F.get_or_init(Default::default)
}

unsafe fn sensor(h: *const u32) -> u32 {
    if h.is_null() {
        0
    } else {
        *h
    }
}

/// nn::hid::EnableSixAxisSensorFusion(const SixAxisSensorHandle&, bool).
pub(crate) unsafe extern "C" fn enable_six_axis_sensor_fusion(h: *const u32, on_raw: u32) {
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let on = on_raw as u8 != 0;
    fusion().lock().unwrap().entry(sensor(h)).or_insert(FUSION_DEFAULT).0 = on;
}

/// nn::hid::IsSixAxisSensorFusionEnabled(const SixAxisSensorHandle&): as set (on until then).
pub(crate) unsafe extern "C" fn is_six_axis_sensor_fusion_enabled(h: *const u32) -> bool {
    fusion().lock().unwrap().get(&sensor(h)).map_or(FUSION_DEFAULT.0, |f| f.0)
}

/// nn::hid::GetSixAxisSensorFusionParameters(float*, float*, const SixAxisSensorHandle&): as set, else the defaults.
pub(crate) unsafe extern "C" fn get_six_axis_sensor_fusion_parameters(power: *mut f32, range: *mut f32, h: *const u32) {
    let (_, p, r) = fusion().lock().unwrap().get(&sensor(h)).copied().unwrap_or(FUSION_DEFAULT);
    if !power.is_null() {
        *power = p;
    }
    if !range.is_null() {
        *range = r;
    }
}

/// nn::hid::SetSixAxisSensorFusionParameters(const SixAxisSensorHandle&, float revisePower, float reviseRange).
pub(crate) unsafe extern "C" fn set_six_axis_sensor_fusion_parameters(h: *const u32, power: f32, range: f32) {
    let mut f = fusion().lock().unwrap();
    let e = f.entry(sensor(h)).or_insert(FUSION_DEFAULT);
    (e.1, e.2) = (power, range);
}

/// nn::hid::ResetSixAxisSensorFusionParameters(const SixAxisSensorHandle&): back to the defaults.
pub(crate) unsafe extern "C" fn reset_six_axis_sensor_fusion_parameters(h: *const u32) {
    if let Some(e) = fusion().lock().unwrap().get_mut(&sensor(h)) {
        (e.1, e.2) = (FUSION_DEFAULT.1, FUSION_DEFAULT.2);
    }
}

/// nn::hid::IsFirmwareUpdateAvailableForSixAxisSensor(const SixAxisSensorHandle&): no update.
pub(crate) unsafe extern "C" fn is_firmware_update_available_for_six_axis_sensor(_h: *const u32) -> bool {
    false
}

/// nn::hid::ShowControllerFirmwareUpdate(const ControllerFirmwareUpdateArg&): no applet; success, as after an update
/// that had nothing to do.
pub(crate) unsafe extern "C" fn show_controller_firmware_update(_arg: *const u8) -> u32 {
    0
}

/// nn::hid::SetNpadJoyAssignmentModeSingle(NpadIdType* other, const NpadIdType&, NpadJoyDeviceType) -> bool: whether the
/// other Joy-Con went to a new npad. Controllers stay one here (assignment_noop), so it never does.
pub(crate) unsafe extern "C" fn set_npad_joy_assignment_mode_single_out(_other: *mut u32, _id: *const u32, _ty: i32) -> bool {
    false
}

#[cfg(test)]
mod more_hid_tests {
    use super::*;

    #[test]
    fn mouse_state_layout() {
        let s = mouse_state(9, Some(crate::host::input::MouseInput { xy: [640, 360], delta: [-3, 4], wheel: 120, buttons: 0b101 }));
        let word = |o: usize| i32::from_le_bytes(s[o..o + 4].try_into().unwrap());
        assert_eq!(u64::from_le_bytes(s[0..8].try_into().unwrap()), 9);
        assert_eq!([word(8), word(12), word(16), word(20), word(24)], [640, 360, -3, 4, 120]);
        assert_eq!(word(28), 0, "reserved");
        assert_eq!(word(32), 0b101);
        assert_eq!(word(36), 2, "connected");
        let off = mouse_state(9, None);
        assert!(off[8..].iter().all(|b| *b == 0));
    }

    #[test]
    fn keyboard_state_layout() {
        // A (usage 4), left Shift (225), right Alt (230).
        let keys = [1 << 4, 0, 0, 1 << 33 | 1 << 38];
        let s = keyboard_state(7, Some(keys));
        assert_eq!(u64::from_le_bytes(s[0..8].try_into().unwrap()), 7);
        assert_eq!(u32::from_le_bytes(s[8..12].try_into().unwrap()), 0b0_1010);
        assert_eq!(u32::from_le_bytes(s[12..16].try_into().unwrap()), 1);
        assert_eq!(s[16], 1 << 4);
        assert_eq!(s[44], 1 << 1 | 1 << 6);
    }

    #[test]
    fn keyboard_state_off_shows_no_keys() {
        let s = keyboard_state(7, None);
        assert_eq!(u64::from_le_bytes(s[0..8].try_into().unwrap()), 7);
        assert!(s[8..].iter().all(|b| *b == 0));
    }

    #[test]
    fn keyboard_and_mouse_calls_stay_in_their_buffers() {
        unsafe {
            let mut buf = [0xaau8; 0x40];
            crate::horizon::hid::get_keyboard_state(buf.as_mut_ptr());
            assert!(buf[0x30..].iter().all(|b| *b == 0xaa));

            // Asked for two, given one, and the second is left alone.
            let mut buf = [0xaau8; 0x70];
            let mut written = -1;
            assert_eq!(crate::horizon::hid::detail_get_keyboard_states(&mut written, buf.as_mut_ptr(), 2), 0);
            assert_eq!(written, 1);
            assert!(buf[0x30..].iter().all(|b| *b == 0xaa));

            let mut buf = [0xaau8; 0x60];
            let mut written = -1;
            assert_eq!(crate::horizon::hid::detail_get_mouse_states(&mut written, buf.as_mut_ptr(), 2), 0);
            assert_eq!(written, 1);
            assert!(buf[0x28..].iter().all(|b| *b == 0xaa));
        }
    }


    #[test]
    fn fusion_settings_and_debug_pad() {
        let h = 0x1234u32;
        unsafe {
            assert!(is_six_axis_sensor_fusion_enabled(&h));
            enable_six_axis_sensor_fusion(&h, 0);
            assert!(!is_six_axis_sensor_fusion_enabled(&h));
            set_six_axis_sensor_fusion_parameters(&h, 0.5, 0.25);
            let (mut p, mut r) = (0f32, 0f32);
            get_six_axis_sensor_fusion_parameters(&mut p, &mut r, &h);
            assert_eq!((p, r), (0.5, 0.25));
            reset_six_axis_sensor_fusion_parameters(&h);
            get_six_axis_sensor_fusion_parameters(&mut p, &mut r, &h);
            assert_eq!((p, r), (0.03, 0.4));
            let mut pads = [0xffu8; 64];
            assert_eq!(get_debug_pad_states(pads.as_mut_ptr(), 2), 2);
            let s0 = i64::from_ne_bytes(pads[..8].try_into().unwrap());
            let s1 = i64::from_ne_bytes(pads[32..40].try_into().unwrap());
            assert_eq!(s0 - 1, s1);
            assert!(pads[8..32].iter().all(|&b| b == 0));
        }
    }
}
