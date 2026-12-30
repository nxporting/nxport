// Flying the camera over the game's picture, with the mouse, the keys and a controller.

use super::*;
use crate::profile::engines::modulesystem::engine::actor::load_around;
use crate::profile::engines::modulesystem::engine::debug::debug_camera;
use crate::profile::engines::modulesystem::engine::system::map_edit_pause;

/// The camera's controls, centred under the Game window's picture, on one line: smaller wherever it would not fit, and not
/// at all where it would be less than a pixel tall.
fn camera_hint(ui: &Ui, [x, y, w, h]: [f32; 4], hint: &str) {
    const MARGIN: f32 = 12.0;
    let room = (w - 2.0 * MARGIN).max(1.0);
    let [line, height] = ui.calc_text_size(hint);
    let scale = (room / line).min(1.0);
    let at = [x + (w - line * scale) * 0.5, y + h - MARGIN - height * scale];
    let size = ui.current_font_size() * scale;
    // Below a pixel nothing can be read (and Dear ImGui takes no font of size 0).
    if size >= 1.0 {
        ui.get_foreground_draw_list().add_text_with_font(ui.current_font(), size, at, [1.0, 1.0, 1.0, 0.8], hint, 0.0, None);
    }
}

/// How the free camera is moved, whether the game loads the world around it, and whether the world stands still meanwhile.
pub(super) struct Camera {
    pub(super) fly: bool,
    /// The controller steers it, not the game.
    pub(super) controller: bool,
    pub(super) load_around: bool,
    pub(super) freeze: bool,
    /// It was on at the last frame.
    pub(super) on: bool,
    /// How many times as fast it flies.
    pub(super) speed: f32,
}

impl Camera {
    pub(super) const NEW: Camera = Camera { fly: true, controller: true, load_around: true, freeze: true, on: false, speed: 1.0 };

    /// Moves the free camera while it is on.
    pub(super) fn update(&mut self, ui: &Ui, game: [f32; 4], hovered: bool) {
        let on = debug_camera::free() == Some(true) || crate::profile::debug_camera() == Some(true);
        if on {
            // While it steers, the mouse stays where it is.
            let (a, b) = (crate::host::workspace::take_steered(), ui.io().mouse_delta());
            let by = [a[0] + b[0], a[1] + b[1]];
            let hint = if self.fly { self.flown(ui, by, hovered) } else { self.dragged(ui, by, hovered) };
            camera_hint(ui, game, hint);
            load_around::around_camera(self.load_around);
            map_edit_pause::freeze(self.freeze);
        } else if self.on {
            debug_camera::fly(None);
            load_around::around_camera(false);
            map_edit_pause::freeze(false);
        }
        crate::host::workspace::set_steers(on && hovered);
        crate::host::input::take_controller(on && self.controller);
        self.on = on;
    }

    /// What the controller does to it, as the game's own camera control takes one: the left stick turns it, the right one
    /// moves it, A and B raise and sink it, X and Y bring it nearer and farther (flying: slower, faster).
    pub(super) fn steered(&self) -> debug_camera::Flight {
        let mut flight = debug_camera::Flight { orbit: !self.fly, speed: 1.0, ..Default::default() };
        if self.controller {
            let (buttons, [lx, ly, rx, ry]) = crate::host::input::controller_state();
            let axis = |plus: u32, minus: u32| (buttons >> plus & 1) as f32 - (buttons >> minus & 1) as f32;
            // NpadButton: A 0, B 1, X 2, Y 3.
            (flight.turn, flight.go, flight.rise, flight.away) = ([lx, ly], [rx, ry], axis(0, 1), axis(3, 2));
        }
        flight
    }

    /// W A S D and Q E move it (Shift: faster) while the pointer is on the picture, the right button turns it, and the
    /// wheel changes how fast.
    pub(super) fn flown(&mut self, ui: &Ui, dragged: [f32; 2], hovered: bool) -> &'static str {
        // The right button pressed on the picture takes the keyboard from any text field, so the keys fly at once.
        if hovered && ui.is_mouse_clicked(MouseButton::Right) {
            ui.set_window_focus(None);
        }
        let io = ui.io();
        let held = ui.is_mouse_down(MouseButton::Right);
        let mut flight = self.steered();
        if !io.want_text_input() && !io.key_ctrl() && !io.key_super() {
            let axis = |plus, minus| ui.is_key_down(plus) as i32 as f32 - ui.is_key_down(minus) as i32 as f32;
            flight.fast = io.key_shift();
            // W A S D / Q E over the picture (no editing key uses them; Shift+D copies), the arrows and Page Up / Down
            // at any time.
            if (held || hovered) && !(flight.fast && ui.is_key_down(Key::D) && !held) {
                flight.go = [flight.go[0] + axis(Key::D, Key::A), flight.go[1] + axis(Key::W, Key::S)];
                flight.rise += axis(Key::E, Key::Q);
            }
            if !ui.is_any_item_active() {
                let go = [axis(Key::RightArrow, Key::LeftArrow), axis(Key::UpArrow, Key::DownArrow)];
                let rise = axis(Key::PageUp, Key::PageDown);
                flight.go = [flight.go[0] + go[0], flight.go[1] + go[1]];
                flight.rise += rise;
            }
        }
        flight.go = flight.go.map(|v| v.clamp(-1.0, 1.0));
        flight.rise = flight.rise.clamp(-1.0, 1.0);
        if hovered {
            if held {
                let [x, y] = dragged;
                flight.turn = [flight.turn[0] + x * TURN, flight.turn[1] - y * TURN];
            }
            let wheel = io.mouse_wheel();
            let [slowest, fastest] = SPEEDS;
            self.speed = (self.speed * FASTER.powf(wheel)).clamp(slowest, fastest);
        }
        flight.speed = self.speed;
        debug_camera::fly(Some(flight));
        "Free camera: W A S D fly, Q E down and up (Shift faster), or the arrows and Page Up / Down; hold the right button to look around; scroll sets the speed; controller: left stick looks, right stick moves, A B up and down, Y X faster and slower; G R move, turn the selected (X Y Z for an axis), 3 sizes"
    }

    /// The right button turns it about what it looks at; the middle one, or Shift with the right one or the wheel (for
    /// trackpads), pans; the wheel goes nearer or farther. With Option held, the drags agl's debug camera takes: left
    /// rotates, middle pans, and right, or left and middle together, go nearer or farther.
    pub(super) fn dragged(&mut self, ui: &Ui, [x, y]: [f32; 2], hovered: bool) -> &'static str {
        debug_camera::fly(Some(self.steered()));
        let io = ui.io();
        if hovered {
            use crate::profile::libs::agl::utility::dev_tools::Drag::{Dolly, Pan, Rotate};
            use debug_camera::drag;
            let (across, wheel) = (io.mouse_wheel_h(), io.mouse_wheel());
            if io.key_shift() && (across != 0.0 || wheel != 0.0) {
                drag(Pan, [across * SCROLL, -wheel * SCROLL]);
            } else if wheel != 0.0 {
                drag(Dolly, [0.0, wheel * WHEEL]);
            }
            let held = |b| ui.is_mouse_down(b);
            let buttons = (io.key_alt(), held(MouseButton::Left), held(MouseButton::Middle), held(MouseButton::Right));
            let what = match buttons {
                (false, _, _, true) if io.key_shift() => Some(Pan),
                (true, _, _, true) | (true, true, true, _) => Some(Dolly),
                (true, true, ..) | (false, _, _, true) => Some(Rotate),
                (_, _, true, _) => Some(Pan),
                _ => None,
            };
            if let Some(what) = what.filter(|_| x != 0.0 || y != 0.0) {
                drag(what, [x, -y]);
            }
        }
        "Free camera: right drag rotates, scroll moves nearer or farther, Shift with either pans"
    }
}

/// How far a stick is held for a pixel of a drag (it turns the camera a hundredth of a radian).
const TURN: f32 = 0.3;
/// How many times as fast a step of the wheel makes the flying, and how slow and fast it may get.
const FASTER: f32 = 1.15;
const SPEEDS: [f32; 2] = [0.2, 32.0];
/// The drag a notch of the wheel is, nearer or farther.
const WHEEL: f32 = 20.0;
/// And panning: a trackpad's scroll as a drag as long (controls_ui counts 40 points as a notch).
const SCROLL: f32 = 40.0;
