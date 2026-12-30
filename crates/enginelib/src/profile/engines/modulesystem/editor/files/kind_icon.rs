// The pictures drawn for folders and files, by kind.

use crate::profile::engines::modulesystem::editor::files::assets::Kind;
use dear_imgui_rs::Ui;

/// The colour and the short tag a kind of file is drawn with.
pub fn kind_style(kind: Kind) -> ([f32; 3], &'static str) {
    match kind {
        Kind::Folder => ([0.86, 0.68, 0.30], ""),
        Kind::Map => ([0.30, 0.72, 0.45], "MAP"),
        Kind::Byml => ([0.36, 0.56, 0.86], "DATA"),
        Kind::Archive => ([0.78, 0.52, 0.28], "PACK"),
        Kind::Model => ([0.62, 0.45, 0.85], "MDL"),
        Kind::Texture => ([0.85, 0.42, 0.62], "TEX"),
        Kind::Logic => ([0.90, 0.78, 0.30], "AI"),
        Kind::Event => ([0.90, 0.60, 0.30], "EVT"),
        Kind::Text => ([0.60, 0.70, 0.75], "TXT"),
        Kind::Effect => ([0.45, 0.80, 0.85], "FX"),
        Kind::Layout => ([0.55, 0.78, 0.50], "UI"),
        Kind::Physics => ([0.80, 0.45, 0.40], "PHY"),
        Kind::Sound => ([0.45, 0.60, 0.90], "SND"),
        Kind::Parameters => ([0.50, 0.72, 0.62], "PRM"),
        Kind::Other => ([0.55, 0.55, 0.55], ""),
    }
}

/// A folder or a file picture in the square of side `s` at `min`: the folder a tabbed body, a file a page with a coloured
/// band carrying its tag.
pub fn kind_icon(ui: &Ui, min: [f32; 2], s: f32, kind: Kind) {
    let draw = ui.get_window_draw_list();
    let ([r, g, b], tag) = kind_style(kind);
    let c = |k: f32| [r * k, g * k, b * k, 1.0];
    let at = |x: f32, y: f32| [min[0] + s * x, min[1] + s * y];
    if kind == Kind::Folder {
        draw.add_rect(at(0.08, 0.20), at(0.45, 0.34), c(0.8)).filled(true).rounding(s * 0.04).build();
        draw.add_rect(at(0.08, 0.28), at(0.92, 0.80), c(1.0)).filled(true).rounding(s * 0.05).build();
        draw.add_rect(at(0.08, 0.38), at(0.92, 0.80), c(0.85)).filled(true).rounding(s * 0.05).build();
        return;
    }
    draw.add_rect(at(0.18, 0.08), at(0.82, 0.92), [0.88, 0.88, 0.9, 1.0]).filled(true).rounding(s * 0.05).build();
    draw.add_rect(at(0.18, 0.60), at(0.82, 0.92), c(1.0)).filled(true).rounding(s * 0.05).build();
    for k in 0..3 {
        let y = 0.20 + 0.13 * k as f32;
        draw.add_line(at(0.28, y), at(0.72, y), [0.6, 0.6, 0.64, 1.0]).build();
    }
    if s >= 40.0 && !tag.is_empty() {
        let w = ui.calc_text_size(tag)[0];
        draw.add_text([min[0] + (s - w) / 2.0, min[1] + s * 0.76 - ui.text_line_height() / 2.0], [1.0, 1.0, 1.0, 1.0], tag);
    }
}
