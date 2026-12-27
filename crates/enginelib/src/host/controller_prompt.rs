// The controller applet's screen (nn::hid::ShowControllerSupport), drawn by the engine: when a game asks for more players
// than have controllers, the console shows a screen that waits until enough controllers are connected or the player
// cancels. Here the game's last frame stays on screen with a box over it saying so; Esc cancels.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// The players the waiting game asks for (minimum, maximum), while it waits.
static ACTIVE: Mutex<Option<(u8, u8)>> = Mutex::new(None);
static CANCELLED: AtomicBool = AtomicBool::new(false);

/// The game's last presented picture (an NVN texture handle and its crop), shown again while the game waits.
static LAST_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static LAST_CROP: Mutex<[i32; 4]> = Mutex::new([0; 4]);

/// The window's present (nvn queue): the picture to show again while the game waits.
pub fn note_present(texture: usize, crop: [i32; 4]) {
    if ACTIVE.lock().unwrap().is_none() {
        LAST_TEXTURE.store(texture, Ordering::Relaxed);
        *LAST_CROP.lock().unwrap() = crop;
    }
}

/// The players the waiting game asks for, while the screen is up.
pub fn active() -> Option<(u8, u8)> {
    *ACTIVE.lock().unwrap()
}

/// Esc while the screen is up.
pub fn cancel() {
    CANCELLED.store(true, Ordering::Release);
}

/// Waits until at least `min` players have controllers (Some: how many play, at most `max`) or the player cancels
/// (None), showing the screen meanwhile. Headless runs cancel at once: no one can connect a controller.
pub fn wait(min: u8, max: u8) -> Option<u8> {
    let count = || crate::host::input::connected_player_count() as u8;
    if count() >= min {
        return Some(count().min(max));
    }
    if crate::host::display::headless() {
        return None;
    }
    CANCELLED.store(false, Ordering::Release);
    *ACTIVE.lock().unwrap() = Some((min, max));
    println!("[+] Controllers: the game asks for {min}..{max} players; {} connected: waiting (Esc cancels)", count());
    let result = loop {
        if CANCELLED.load(Ordering::Acquire) {
            break None;
        }
        let n = count();
        if n >= min {
            break Some(n.min(max));
        }
        // The game is stopped here: show its last picture again, the box drawn over it (the overlay).
        let texture = LAST_TEXTURE.load(Ordering::Relaxed);
        if texture != 0 && crate::host::display::window_up() {
            let crop = *LAST_CROP.lock().unwrap();
            crate::gpu::backend().present(texture, crop);
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    };
    *ACTIVE.lock().unwrap() = None;
    println!("[+] Controllers: {}", result.map_or("cancelled".to_string(), |n| format!("{n} players")));
    result
}

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
use dear_imgui_rs as imgui;

/// The screen's box, centred over the picture (the overlays draw it while `active`).
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub fn draw(ui: &imgui::Ui, w: f32, h: f32) {
    let Some((min, max)) = active() else { return };
    let connected = crate::host::input::connected_player_count();
    let s = (h / 1080.0 * 1.6).max(1.2);
    let _bg = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.8]);
    let _rounding = ui.push_style_var(imgui::StyleVar::WindowRounding(8.0 * s));
    let _padding = ui.push_style_var(imgui::StyleVar::WindowPadding([16.0 * s, 12.0 * s]));
    let [ox, oy] = ui.main_viewport().pos();
    unsafe {
        imgui::sys::igSetNextWindowPos(
            imgui::sys::ImVec2 { x: ox + w / 2.0, y: oy + h / 2.0 },
            imgui::Condition::Always as i32,
            imgui::sys::ImVec2 { x: 0.5, y: 0.5 },
        );
    }
    ui.window("Controllers##Prompt")
        .flags(
            imgui::WindowFlags::NO_TITLE_BAR
                | imgui::WindowFlags::NO_RESIZE
                | imgui::WindowFlags::NO_MOVE
                | imgui::WindowFlags::NO_SCROLLBAR
                | imgui::WindowFlags::ALWAYS_AUTO_RESIZE
                | imgui::WindowFlags::NO_SAVED_SETTINGS
                | imgui::WindowFlags::NO_NAV_INPUTS
                | imgui::WindowFlags::NO_MOUSE_INPUTS,
        )
        .build(|| {
            ui.set_window_font_scale(s);
            let players = if min == max { format!("{min} players") } else { format!("{min} to {max} players") };
            ui.text(format!("This mode needs controllers for {players}."));
            ui.text(format!("Connected: {connected}. Connect another controller to go on."));
            ui.text_colored([1.0, 1.0, 1.0, 0.6], "Esc: cancel");
        });
}
