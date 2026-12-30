// The Terrain window and the mouse in the game's picture while sculpting or painting the ground (sculpt does the work on the game's thread): the
// brush, its radius, strength and falloff, the circle drawn on the ground under the cursor, and Blender's keys: F drags the
// radius, Shift+F the strength (the circle's edge follows the mouse; a click or Enter keeps it, Esc or the right button puts
// it back), Shift is the opposite brush, Ctrl flattens to the height under the press. Painting puts the material chosen on
// the ground; Alt+click chooses the one under the cursor.

use crate::host::ui::cards;
use crate::profile::engines::modulesystem::terrain::ground_palette::{self, GroundMaterial};
use crate::profile::engines::modulesystem::terrain::material_edit::dominant;
use crate::profile::engines::modulesystem::terrain::sculpt::{self, Brush, Falloff, Input, Mode, Output, Settings};
use crate::profile::libs::sead::camera::View;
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
    /// Only the materials used in the tile under the cursor are listed.
    nearby: bool,
}

fn panel() -> std::sync::MutexGuard<'static, Panel> {
    static P: std::sync::OnceLock<std::sync::Mutex<Panel>> = std::sync::OnceLock::new();
    P.get_or_init(std::sync::Mutex::default).lock().unwrap()
}

/// Whether sculpt mode is on.
pub fn active() -> bool {
    panel().on
}

/// What the Terrain window asks of the editor.
pub enum Ask {
    Save,
    Undo,
}

/// The Terrain window. `can_undo`: something was changed in the editor.
pub fn draw(ui: &Ui, can_undo: bool) -> Option<Ask> {
    let mut p = panel();
    let out = sculpt::output();
    ui.checkbox("Edit terrain", &mut p.on);
    let Panel { settings: s, nearby, .. } = &mut *p;
    ui.text("Mode");
    for (label, mode) in [("Sculpt", Mode::Sculpt), ("Paint", Mode::Paint)] {
        ui.same_line();
        if ui.radio_button_bool(label, s.mode == mode) {
            s.mode = mode;
        }
    }
    if s.mode == Mode::Sculpt {
        ui.text("Brush");
    }
    let brushes: &[_] = if s.mode == Mode::Sculpt { &BRUSHES } else { &[] };
    for &(label, brush) in brushes {
        ui.same_line();
        if ui.radio_button_bool(format!("{label}##brush"), s.brush == brush) {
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
    let painting = s.mode == Mode::Paint;
    if painting {
        materials(ui, s, nearby, &out);
    }
    ui.separator();
    ui.text(format!("Tiles edited: {}", out.tiles));
    let asked = {
        ui.same_line();
        let save = ui.button("Save to mod").then_some(Ask::Save);
        ui.same_line();
        let _off = ui.begin_disabled_with_cond(!can_undo);
        ui.button("Undo").then_some(Ask::Undo).or(save)
    };
    if !out.status.is_empty() {
        ui.text_wrapped(&out.status);
    }
    ui.text_disabled(if painting {
        "Left drag paints; Alt+click picks the material under the cursor."
    } else {
        "Left drag sculpts; Shift is the opposite brush; Ctrl flattens to the height under the press."
    });
    ui.text_disabled("The ground's collision follows when a stroke ends.");
    asked
}

const BRUSHES: [(&str, Brush); 4] = [("Raise", Brush::Raise), ("Lower", Brush::Lower), ("Smooth", Brush::Smooth), ("Flatten", Brush::Flatten)];
/// The sides of a material's picture in the grid, and beside its name.
const PICTURE: f32 = 64.0;
const SMALL: f32 = 24.0;
/// The rows of pictures shown at once.
const ROWS: f32 = 3.0;

/// A material's picture, or its average colour until that is read.
fn swatch(ui: &Ui, m: &GroundMaterial, at: [f32; 2], side: f32) {
    let draw = ui.get_window_draw_list();
    let end = [at[0] + side, at[1] + side];
    match ground_palette::picture(m.layer) {
        Some(picture) => draw.add_image(picture, at, end, [0.0, 0.0], [1.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
        None => {
            let [r, g, b] = m.color;
            draw.add_rect(at, end, [r, g, b, 1.0]).filled(true).build();
        }
    }
}

/// The material to paint with, and those of the ground under the cursor.
fn materials(ui: &Ui, s: &mut Settings, nearby: &mut bool, out: &Output) {
    let all = ground_palette::materials();
    ui.text("Material");
    for (label, only) in [("All", false), ("Used nearby", true)] {
        ui.same_line();
        if ui.radio_button_bool(label, *nearby == only) {
            *nearby = only;
        }
    }
    let shown: Vec<&GroundMaterial> = all.iter().filter(|m| !*nearby || out.nearby.contains(&m.id)).collect();
    let height = ROWS * (PICTURE + ui.text_line_height_with_spacing() + 4.0);
    ui.child_window("##ground_materials").size([0.0, height]).build(ui, || {
        let click = cards::grid(
            ui,
            shown.len(),
            PICTURE,
            &|i| s.material == Some(shown[i].id),
            &mut |ui, i, card| {
                swatch(ui, shown[i], [card.min[0] + (card.size[0] - card.icon) / 2.0, card.min[1]], card.icon);
                cards::name(ui, card, &shown[i].name, [0.92, 0.92, 0.92, 1.0]);
            },
            &mut |ui, i| {
                if ui.is_item_hovered() {
                    ui.tooltip_text(format!("{} ({})", shown[i].name, shown[i].id));
                }
            },
        );
        if let Some(click) = click {
            s.material = Some(shown[click.index].id);
        }
    });
    let row = |label: &str, id: Option<u8>, share: Option<f32>| {
        ui.text(label);
        let Some(m) = id.and_then(|id| all.get(usize::from(id))) else { return };
        ui.same_line();
        swatch(ui, m, ui.cursor_screen_pos(), SMALL);
        ui.dummy([SMALL, SMALL]);
        ui.same_line();
        ui.text(share.map_or(m.name.clone(), |p| format!("{}  {:.0}%", m.name, p * 100.0)));
    };
    row("Painting with", s.material, None);
    ui.text("Under the cursor");
    let blend = out.texel.map(|t| f32::from(t[2]) / 255.0);
    row("A", out.texel.map(|t| t[0]), blend.map(|b| 1.0 - b));
    row("B", out.texel.map(|t| t[1]), blend);
}

const OUTER: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
const INNER: [f32; 4] = [1.0, 1.0, 1.0, 0.45];

/// Each frame: sends the brush and the ray under the cursor to the game, handles F / Shift+F, and draws the circles. The
/// rectangle is the game's picture in the window's pixels, `view` how it is seen. True while sculpting, when the mouse and keys are the brush's.
pub fn frame(ui: &Ui, view: Option<View>, picture: [f32; 4], hovered: bool) -> bool {
    let mut p = panel();
    let on = p.on;
    let [gx, gy, gw, gh] = picture;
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
        if p.settings.mode == Mode::Paint && hovered && io.key_alt() && ui.is_mouse_clicked(MouseButton::Left) {
            p.settings.material = out.texel.map(dominant).or(p.settings.material);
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
        let _inside = draw.push_clip_rect([gx, gy], [gx + gw, gy + gh], false);
        for (circle, color, width) in [(&out.outer, OUTER, 1.5), (&out.inner, INNER, 1.0)] {
            let points: Vec<[f32; 2]> = circle.iter().filter_map(|&q| project(q)).collect();
            if points.len() == circle.len() && points.len() > 2 {
                draw.add_polyline(points, color).thickness(width).build();
            }
        }
    }
    on
}
