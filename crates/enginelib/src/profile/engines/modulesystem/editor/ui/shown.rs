// What the View menu shows over the world: collision, nav mesh, areas and rails.

use super::*;

const THICKNESS_STEP: f32 = 0.25;
pub(super) const THICKNESS_RANGE: (f32, f32) = (0.25, 6.0);

fn thickness_file() -> Option<std::path::PathBuf> {
    Some(crate::config::support_dir()?.join("editor_line_thickness.txt"))
}

/// Sets the thickness of every debug line and outline (a factor on their width) and keeps it for the next run.
pub(super) fn set_line_thickness(t: f32) {
    let t = t.clamp(THICKNESS_RANGE.0, THICKNESS_RANGE.1);
    crate::gpu::set_line_thickness(t);
    if let Some(f) = thickness_file() {
        let _ = std::fs::write(f, t.to_string());
    }
}

/// Ctrl+Alt+= and Ctrl+Alt+- change the thickness; the saved value is read on the first frame.
pub(super) fn line_thickness_keys(ui: &Ui) {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        if let Some(t) = thickness_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.trim().parse::<f32>().ok()) {
            crate::gpu::set_line_thickness(t.clamp(THICKNESS_RANGE.0, THICKNESS_RANGE.1));
        }
    });
    let io = ui.io();
    if !(io.key_ctrl() && io.key_alt()) || io.want_text_input() {
        return;
    }
    let t = crate::gpu::line_thickness();
    if ui.is_key_pressed(Key::Equal) {
        set_line_thickness(t + THICKNESS_STEP);
    } else if ui.is_key_pressed(Key::Minus) {
        set_line_thickness(t - THICKNESS_STEP);
    }
}

/// The rails of the map files the game has loaded, in the world (a file read earlier stays read after its scene is gone).
/// Where the version's rail manager is not known, those of every file read.
pub(super) fn drawn_rails(doc: &Document) -> Vec<super::super::debug_draw::DrawnRail> {
    let selected = doc.selected_rail();
    let mut out = Vec::new();
    for (file, placed) in doc.rail_files() {
        let rails = doc.rails(&file).unwrap_or_default();
        if !rails_loaded(rails) {
            continue;
        }
        for rail in rails {
            let pieces = crate::profile::engines::modulesystem::engine::banc::rails::curve(rail).into_iter().map(|piece| piece.map(|p| transform::placed_at(&placed, p))).collect();
            let selected = selected.is_some_and(|s| s.file == file && Some(s.hash) == crate::profile::engines::modulesystem::engine::banc::rails::hash(rail));
            let handle = if selected { doc.selected_handle() } else { None };
            let points = if selected {
                Vec::new()
            } else {
                crate::profile::engines::modulesystem::engine::banc::rails::points(rail).iter().filter_map(crate::profile::engines::modulesystem::engine::banc::rails::position).map(|p| transform::placed_at(&placed, p)).collect()
            };
            out.push(super::super::debug_draw::DrawnRail { pieces, selected, points, handle });
        }
    }
    out
}
