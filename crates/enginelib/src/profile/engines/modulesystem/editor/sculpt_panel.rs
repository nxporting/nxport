// The Terrain window and the mouse in the game's picture while sculpting (sculpt does the work on the game's thread): the
// brush, its radius, strength and falloff, the circle drawn on the ground under the cursor, and Blender's keys: F drags the
// radius, Shift+F the strength (the circle's edge follows the mouse; a click or Enter keeps it, Esc or the right button puts
// it back), Shift is the opposite brush, Ctrl flattens to the height under the press.

use super::sculpt::{self, Brush, Falloff, Input, Settings};
use dear_imgui_rs::{Key, MouseButton, Ui};

/// The radius or the strength being dragged: what it was, and where the circle's centre is in the picture and its radius in
/// pixels when the drag began.
struct Drag {
    strength: bool,
    was: f32,
    centre: [f32; 2],
    pixels: f32,
}

#[derive(Default)]
struct Panel {
    on: bool,
    settings: Settings,
    drag: Option<Drag>,
    /// A stroke began in the picture and the button is still down.
    stroking: bool,
    /// The click that ended a drag is not a stroke.
    locked: bool,
}

fn panel() -> std::sync::MutexGuard<'static, Panel> {
    static P: std::sync::OnceLock<std::sync::Mutex<Panel>> = std::sync::OnceLock::new();
    P.get_or_init(std::sync::Mutex::default).lock().unwrap()
}

/// Whether sculpt mode is on.
pub fn active() -> bool {
    panel().on
}

/// The Terrain window. True where Save to mod was pressed.
pub fn draw(ui: &Ui) -> bool {
    let mut p = panel();
    let out = sculpt::output();
    ui.checkbox("Sculpt mode", &mut p.on);
    let s = &mut p.settings;
    ui.text("Brush");
    for (label, brush) in [("Raise", Brush::Raise), ("Lower", Brush::Lower), ("Smooth", Brush::Smooth), ("Flatten", Brush::Flatten)] {
        ui.same_line();
        if ui.radio_button_bool(label, s.brush == brush) {
            s.brush = brush;
        }
    }
    ui.slider_f32("Radius (F)", &mut s.radius, 1.0, 200.0);
    ui.slider_f32("Strength (Shift+F)", &mut s.strength, 0.0, 1.0);
    ui.text("Falloff");
    for (label, falloff) in [("Smooth", Falloff::Smooth), ("Sphere", Falloff::Sphere), ("Flat", Falloff::Flat)] {
        ui.same_line();
        if ui.radio_button_bool(format!("{label}##falloff"), s.falloff == falloff) {
            s.falloff = falloff;
        }
    }
    ui.separator();
    ui.text(format!("Tiles edited: {}", out.tiles));
    let save = {
        ui.same_line();
        let save = ui.button("Save to mod");
        ui.same_line();
        let _off = ui.begin_disabled_with_cond(out.strokes == 0);
        if ui.button("Undo") {
            sculpt::undo();
        }
        save
    };
    if !out.status.is_empty() {
        ui.text_wrapped(&out.status);
    }
    ui.text_disabled("Left drag paints; Shift is the opposite brush; Ctrl flattens to the height under the press.");
    ui.text_disabled("Collision does not follow: the physics meshes are separate from the terrain's heights.");
    save
}

const OUTER: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
const INNER: [f32; 4] = [1.0, 1.0, 1.0, 0.45];

/// Each frame: sends the brush and the ray under the cursor to the game, handles F / Shift+F, and draws the circles. The
/// rectangle is the game's picture in the window's pixels. True while sculpting, when the mouse and keys are the brush's.
pub fn frame(ui: &Ui, picture: [f32; 4], hovered: bool) -> bool {
    let mut p = panel();
    let on = p.on;
    let [gx, gy, gw, gh] = picture;
    let view = super::with(|b| b.view()).flatten();
    let io = ui.io();
    let (ctrl, shift) = (io.key_ctrl() || io.key_super(), io.key_shift());
    let mouse = io.mouse_pos();
    let mut input = Input { on, ray: None, down: false, shift, ctrl, settings: p.settings };
    let out = sculpt::output();
    let project = |q: [f32; 3]| view.as_ref().and_then(|v| v.project(q, [gw, gh])).map(|a| [a[0] + gx, a[1] + gy]);
    if on && gw > 0.0 && gh > 0.0 {
        let can_type = !io.want_text_input();
        if let Some(d) = &p.drag {
            // The circle's edge follows the mouse.
            let reach = (mouse[0] - d.centre[0]).hypot(mouse[1] - d.centre[1]);
            if d.strength {
                p.settings.strength = (reach / d.pixels).clamp(0.0, 1.0);
            } else {
                p.settings.radius = (d.was * reach / d.pixels).clamp(1.0, 200.0);
            }
            if ui.is_key_pressed(Key::Escape) || ui.is_mouse_clicked(MouseButton::Right) {
                if let Some(d) = p.drag.take() {
                    if d.strength { p.settings.strength = d.was } else { p.settings.radius = d.was }
                }
                p.locked = true;
            } else if ui.is_mouse_clicked(MouseButton::Left) || ui.is_key_pressed(Key::Enter) {
                p.drag = None;
                p.locked = true;
            }
        } else if hovered && can_type && ui.is_key_pressed(Key::F) && !p.stroking {
            // Pixels per metre where the cursor is, from the circle on the ground.
            let measured = out.ground.and_then(|c| Some((project(c)?, project(*out.outer.first()?)?)));
            if let Some((centre, edge)) = measured {
                let outer = (edge[0] - centre[0]).hypot(edge[1] - centre[1]);
                let strength = shift;
                let pixels = if strength { outer } else { outer.max(1.0) };
                if pixels > 0.0 {
                    p.drag = Some(Drag { strength, was: if strength { p.settings.strength } else { p.settings.radius }, centre, pixels });
                }
            }
        }
        if !ui.is_mouse_down(MouseButton::Left) {
            p.stroking = false;
            p.locked = false;
        } else if ui.is_mouse_clicked(MouseButton::Left) && hovered && !io.key_alt() && p.drag.is_none() && !p.locked {
            p.stroking = true;
        }
        input.settings = p.settings;
        input.down = p.stroking && p.drag.is_none() && !p.locked;
        if p.drag.is_none() && (hovered || p.stroking) {
            if let Some(v) = &view {
                input.ray = Some((v.eye, v.ray([mouse[0] - gx, mouse[1] - gy], [gw, gh])));
            }
        }
    } else {
        p.stroking = false;
        p.drag = None;
    }
    sculpt::set_input(input);
    if on && gw > 0.0 {
        let draw = ui.get_background_draw_list();
        for (circle, color, width) in [(&out.outer, OUTER, 1.5), (&out.inner, INNER, 1.0)] {
            let points: Vec<[f32; 2]> = circle.iter().filter_map(|&q| project(q)).collect();
            if points.len() == circle.len() && points.len() > 2 {
                draw.add_polyline(points, color).thickness(width).build();
            }
        }
    }
    on
}
