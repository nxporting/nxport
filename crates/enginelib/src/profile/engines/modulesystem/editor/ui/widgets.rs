// Widgets the editor's windows share: colours, icons and places.

use super::*;

/// A square of a colour at the start of a line.
pub(crate) fn swatch(ui: &Ui, color: [f32; 4]) {
    crate::profile::libs::sead::hostio::swatches(ui, &[color]);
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

/// Three f32 inputs on one line with a label; returns whether any changed.
pub(super) fn vec3(ui: &Ui, label: &str, v: &mut [f32; 3]) -> bool {
    ui.drag_float3(label, v)
}
