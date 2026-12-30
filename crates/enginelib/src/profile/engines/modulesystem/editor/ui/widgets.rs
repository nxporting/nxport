// Widgets the editor's windows share: colours, icons, places, and the fields of map file and parameter values.

use super::*;

/// A square of a colour at the start of a line.
pub(crate) fn swatch(ui: &Ui, color: [f32; 4]) {
    swatches(ui, &[color]);
}

/// A square at the start of a line, divided among `colors` from left to right.
pub(super) fn swatches(ui: &Ui, colors: &[[f32; 4]]) {
    let (at, h) = (ui.cursor_screen_pos(), ui.text_line_height());
    let width = h * 0.6 / colors.len().max(1) as f32;
    let list = ui.get_window_draw_list();
    for (i, &color) in colors.iter().enumerate() {
        let x = at[0] + width * i as f32;
        list.add_rect([x, at[1] + h * 0.2], [x + width, at[1] + h * 0.8], color).filled(true).build();
    }
    ui.dummy([h * 0.8, h]);
    ui.same_line();
}

/// Label space left for an icon drawn in front of the text: spaces covering the icon (one line height) and a gap.
pub(super) fn icon_pad(ui: &Ui, icon: &Option<String>) -> String {
    if icon.is_none() {
        return String::new();
    }
    let space = ui.calc_text_size(" ")[0].max(1.0);
    " ".repeat((ui.text_line_height() * 1.4 / space).ceil() as usize)
}

/// Draw one of the game editor's icons (by the game's icon name) at the start of a text line at `at`.
pub(super) fn draw_icon(ui: &Ui, icon: &Option<String>, at: [f32; 2]) {
    let Some(icon) = icon else { return };
    let h = ui.text_line_height();
    let color = |name: &str| -> Option<[f32; 4]> {
        Some(match name {
            "RED" => [0.90, 0.25, 0.25, 1.0],
            "ORENGE" | "ORANGE" => [0.95, 0.55, 0.15, 1.0],
            "YELLOW" => [0.95, 0.85, 0.20, 1.0],
            "PURPLE" => [0.65, 0.35, 0.85, 1.0],
            "BLUE" => [0.30, 0.55, 0.95, 1.0],
            "GREEN" => [0.30, 0.80, 0.40, 1.0],
            _ => return None,
        })
    };
    let dl = ui.get_window_draw_list();
    if let Some(c) = icon.strip_prefix("CIRCLE_").and_then(color) {
        dl.add_circle([at[0] + h * 0.5, at[1] + h * 0.5], h * 0.32, c).filled(true).build();
    } else if let Some(c) = icon.strip_prefix("FOLDER_").and_then(color) {
        dl.add_rect([at[0] + h * 0.1, at[1] + h * 0.3], [at[0] + h * 0.5, at[1] + h * 0.45], c).filled(true).build();
        dl.add_rect([at[0] + h * 0.1, at[1] + h * 0.4], [at[0] + h * 0.95, at[1] + h * 0.85], c).filled(true).build();
    }
}

/// A short one-line display of a BYML value shown read-only (binary data, null).
fn fmt_scalar(b: &Byml) -> String {
    match b {
        Byml::Null => "null".to_string(),
        Byml::Bool(v) => v.to_string(),
        Byml::I32(v) => v.to_string(),
        Byml::U32(v) => v.to_string(),
        Byml::I64(v) => v.to_string(),
        Byml::U64(v) => format!("{v:#x}"),
        Byml::F32(v) => format!("{v}"),
        Byml::F64(v) => format!("{v}"),
        Byml::String(s) => s.clone(),
        Byml::Binary(b) => format!("<{} bytes>", b.len()),
        Byml::Array(a) => format!("[{} items]", a.len()),
        Byml::Dict(m) => format!("{{{} fields}}", m.len()),
    }
}

/// Three f32 inputs on one line with a label; returns whether any changed.
pub(super) fn vec3(ui: &Ui, label: &str, v: &mut [f32; 3]) -> bool {
    ui.drag_float3(label, v)
}

/// An editable widget for one field of a map entry: a branch for a dictionary or a list (other than a 3-float vector),
/// holding a widget for each of its values; returns the field's new value iff the user changed something in it.
pub(crate) fn field_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let vector = |a: &[Byml]| a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_)));
    match val {
        Byml::Dict(d) => {
            let _id = ui.push_id(key);
            let _open = ui.tree_node(format!("{key} ({})", d.len()))?;
            let mut out = None;
            for (k, v) in d {
                if let Some(to) = field_widget(ui, k, v) {
                    let mut d = d.clone();
                    d.insert(k.clone(), to);
                    out = Some(Byml::Dict(d));
                }
            }
            out
        }
        Byml::Array(a) if !vector(a) => {
            let _id = ui.push_id(key);
            let _open = ui.tree_node(format!("{key} [{}]", a.len()))?;
            let mut out = None;
            for (i, v) in a.iter().enumerate() {
                let _id = ui.push_id(i as i32);
                if let Some(to) = field_widget(ui, &i.to_string(), v) {
                    let mut a = a.to_vec();
                    a[i] = to;
                    out = Some(Byml::Array(a));
                }
            }
            out
        }
        _ => dynamic_widget(ui, key, val),
    }
}

/// An editable widget for one value, by its BYML type; returns the new value iff the user changed it. Widget ids are
/// namespaced with `##dyn`, so the visible label stays the key; binary data and null are shown, not edited.
pub(crate) fn dynamic_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let id = |k: &str| format!("{k}##dyn");
    match val {
        Byml::Bool(b) => {
            let mut v = *b;
            ui.checkbox(id(key), &mut v).then(|| Byml::Bool(v))
        }
        Byml::F32(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F32(v))
        }
        Byml::F64(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F64(v))
        }
        Byml::I32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I32(v))
        }
        Byml::U32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U32(v))
        }
        Byml::I64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I64(v))
        }
        Byml::U64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U64(v))
        }
        Byml::String(s) => {
            let mut v = s.clone();
            ui.input_text(id(key), &mut v).build().then(|| Byml::String(v))
        }
        // A 3-float array (an offset / colour / euler triple): a vec3 input. vec3 shows the label verbatim, so pass the
        // bare key (collisions with the SRT inputs above would need a Dynamic param literally named Translate/Rotate/Scale).
        Byml::Array(a) if a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_))) => {
            let mut v = [a[0].as_f32()?, a[1].as_f32()?, a[2].as_f32()?];
            vec3(ui, key, &mut v)
                .then(|| Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]))
        }
        other => {
            ui.bullet_text(format!("{key} = {}", fmt_scalar(other)));
            None
        }
    }
}
