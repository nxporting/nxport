// The Assets window: the game's files as a tree, with the mods over them; folders are read when first opened. A file the
// project (a mod) provides is marked; a search box narrows the opened folders; a map opens in the Map file window.

use super::assets::{self, Asset, Kind};
use dear_imgui_rs::Ui;
use std::collections::HashMap;

#[derive(Default)]
pub struct Panel {
    /// Folders read so far, by their RomFS-relative path ("" the root).
    folders: HashMap<String, Vec<Asset>>,
    filter: String,
    /// The file last clicked, and what it is.
    selected: Option<(String, Kind)>,
}

/// What the window asks of the editor this frame.
pub enum Ask {
    /// Open this map file (RomFS-relative) in the Map file window.
    OpenMap(String),
}

impl Panel {
    pub fn draw(&mut self, ui: &Ui) -> Option<Ask> {
        ui.set_next_item_width(-80.0);
        ui.input_text("##assets_filter", &mut self.filter).hint("search the opened folders").build();
        ui.same_line();
        if ui.button("Reload") {
            self.folders.clear();
        }
        let filter = self.filter.to_lowercase();
        let mut ask = None;
        let footer = ui.frame_height_with_spacing() * if self.selected.is_some() { 2.0 } else { 0.0 };
        ui.child_window("##assets_tree").size([0.0, -footer]).build(ui, || {
            self.folder(ui, "", &filter, &mut ask);
        });
        if let Some((path, kind)) = &self.selected {
            ui.separator();
            ui.text_wrapped(format!("{path} ({})", kind.label()));
        }
        ask
    }

    fn folder(&mut self, ui: &Ui, rel: &str, filter: &str, ask: &mut Option<Ask>) {
        let entries = self.folders.entry(rel.to_string()).or_insert_with(|| assets::folder(rel)).clone();
        for a in entries {
            let path = if rel.is_empty() { a.name.clone() } else { format!("{rel}/{}", a.name) };
            if a.kind == Kind::Folder {
                let label = format!("{}{}##{path}", if a.changed { "* " } else { "" }, a.name);
                if let Some(_open) = ui.tree_node(&label) {
                    self.folder(ui, &path, filter, ask);
                }
                continue;
            }
            if !filter.is_empty() && !a.name.to_lowercase().contains(filter) {
                continue;
            }
            let label = format!("{}{}##{path}", if a.changed { "* " } else { "" }, a.name);
            let chosen = self.selected.as_ref().is_some_and(|(p, _)| *p == path);
            if ui.selectable_config(&label).selected(chosen).allow_double_click(true).build() {
                self.selected = Some((path.clone(), a.kind));
                if ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) && a.kind == Kind::Map {
                    *ask = Some(Ask::OpenMap(path.clone()));
                }
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(format!(
                    "{} - {}{}",
                    a.kind.label(),
                    size(a.size),
                    if a.changed { " - the project provides it" } else { "" }
                ));
            }
        }
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
