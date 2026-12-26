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
    /// Packs as folders of what they hold, instead of the RomFS's folders.
    by_pack: bool,
    /// The folders were read with the packs' files in them.
    with_packs: bool,
    /// The file opened (its load path) and what it holds, and whether it was changed since it was opened or saved.
    viewing: Option<(String, Result<super::byml::Byml, String>)>,
    edited: bool,
    /// The catalog generation shown, and each of its packs' files.
    held: Option<(u64, Vec<Vec<String>>)>,
    /// A file asked of the game for viewing, answered on its thread.
    asked: Option<std::sync::mpsc::Receiver<(String, Result<super::byml::Byml, String>)>>,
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
            super::pack_catalog::reset();
        }
        ui.checkbox("By pack", &mut self.by_pack);
        let filter = self.filter.to_lowercase();
        let mut ask = None;
        let footer = ui.frame_height_with_spacing() * if self.selected.is_some() { 2.0 } else { 0.0 };
        ui.child_window("##assets_tree").size([0.0, -footer]).build(ui, || {
            if self.by_pack {
                self.packs(ui, &filter);
            } else {
                self.folder(ui, "", &filter, &mut ask);
            }
        });
        if let Some((path, kind)) = &self.selected {
            ui.separator();
            ui.text_wrapped(format!("{path} ({})", kind.label()));
        }
        ask
    }

    fn folder(&mut self, ui: &Ui, rel: &str, filter: &str, ask: &mut Option<Ask>) {
        // The packs' files join the folders they load from once every pack is read (read again then).
        let complete = super::pack_catalog::complete();
        if rel.is_empty() && complete != self.with_packs {
            self.with_packs = complete;
            self.folders.clear();
        }
        let entries = self
            .folders
            .entry(rel.to_string())
            .or_insert_with(|| {
                if !complete {
                    return assets::folder(rel);
                }
                super::pack_catalog::with(|c| {
                    let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
                    let packed = c.files.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, v)| (k.as_str(), v.len() as u32));
                    assets::loaded_folder(rel, packed)
                })
            })
            .clone();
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
                if ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) {
                    match a.kind {
                        Kind::Map => *ask = Some(Ask::OpenMap(path.clone())),
                        Kind::Byml => {
                            self.open(&path);
                            crate::host::workspace::show("ed_asset_view");
                        }
                        _ => {}
                    }
                }
            }
            if ui.is_item_hovered() {
                let place = match (a.loose, a.packs) {
                    (true, 0) => String::new(),
                    (true, n) => format!(" - loose, and in {n} pack{}", if n > 1 { "s" } else { "" }),
                    (false, n) => format!(" - in {n} pack{}", if n > 1 { "s" } else { "" }),
                };
                ui.tooltip_text(format!(
                    "{}{}{place}{}",
                    a.kind.label(),
                    if a.size > 0 { format!(" - {}", size(a.size)) } else { String::new() },
                    if a.changed { " - the project provides it" } else { "" }
                ));
            }
        }
    }
}

impl Panel {
    /// Each pack under Pack/ as a folder of the files it holds, by the paths the game loads them by.
    fn packs(&mut self, ui: &Ui, filter: &str) {
        let generation = super::pack_catalog::generation();
        let (packs, total, unreadable, counts) = super::pack_catalog::with(|c| {
            if self.held.as_ref().is_none_or(|h| h.0 != generation) {
                let mut held: Vec<Vec<String>> = vec![Vec::new(); c.packs.len()];
                for (path, packs) in &c.files {
                    for &p in packs {
                        held[p as usize].push(path.clone());
                    }
                }
                self.held = Some((generation, held));
            }
            let counts: std::collections::HashMap<String, usize> = c.files.iter().filter(|f| f.1.len() > 1).map(|(k, v)| (k.clone(), v.len())).collect();
            (c.packs.clone(), c.total, c.unreadable.len(), counts)
        });
        if packs.len() + unreadable < total {
            ui.text_disabled(format!("Reading the packs through the game: {} of {total}", packs.len() + unreadable));
        }
        if unreadable > 0 {
            ui.text_disabled(format!("{unreadable} packs could not be read"));
        }
        let held = &self.held.as_ref().unwrap().1;
        for (i, pack) in packs.iter().enumerate() {
            let files: Vec<&str> =
                held[i].iter().map(String::as_str).filter(|f| filter.is_empty() || f.to_lowercase().contains(filter)).collect();
            if !filter.is_empty() && files.is_empty() {
                continue;
            }
            if let Some(_open) = ui.tree_node(format!("{pack} ({})##{pack}", held[i].len())) {
                for f in files {
                    let chosen = self.selected.as_ref().is_some_and(|(p, _)| p == f);
                    if ui.selectable_config(format!("{f}##{pack}/{f}")).selected(chosen).build() {
                        self.selected = Some((f.to_string(), Kind::of(f)));
                    }
                    if ui.is_item_hovered() {
                        let n = counts.get(f).copied().unwrap_or(1);
                        ui.tooltip_text(format!("{}{}", Kind::of(f).label(), if n > 1 { format!(" - in {n} packs") } else { String::new() }));
                    }
                }
            }
        }
    }
}

impl Panel {
    /// Reads the file the game loads by `path` (loose or from its pack) for viewing.
    fn open(&mut self, path: &str) {
        let path = path.strip_suffix(".zs").unwrap_or(path).to_string();
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let unregistered = crate::profile::engines::modulesystem::ares::ParameterFile::of(&path).filter(|f| !f.registered());
            let parsed = match &unregistered {
                Some(f) => Err(format!("the game has no parameter type {} registered, so it cannot load this file", f.type_name())),
                None => super::pack_catalog::read_file(&path).ok_or_else(|| "not found".to_string()),
            }
                .and_then(|bytes| super::byml::parse(&bytes).map_err(|e| format!("{e:?}")));
            let _ = done.send((path, parsed));
        });
        self.asked = Some(answer);
    }

    /// The opened file, changed: (its load path, what it holds now), for Save.
    pub fn changed(&self) -> Option<(String, super::byml::Byml)> {
        let (path, doc) = self.viewing.as_ref().filter(|_| self.edited)?;
        Some((path.clone(), doc.as_ref().ok()?.clone()))
    }

    /// Save took the change.
    pub fn saved(&mut self) {
        self.edited = false;
    }

    /// The opened file, as a tree whose values can be changed (Save writes it into the project).
    pub fn view(&mut self, ui: &Ui) {
        if let Some(got) = self.asked.as_ref().and_then(|a| a.try_recv().ok()) {
            self.viewing = Some(got);
            self.edited = false;
            self.asked = None;
        }
        if self.asked.is_some() {
            ui.text_disabled("Loading through the game...");
            return;
        }
        let Some((path, parsed)) = &mut self.viewing else {
            ui.text_disabled("Double-click a data file in Assets to look inside it.");
            return;
        };
        ui.text(format!("{path}{}", if self.edited { "  (changed: Save keeps it in the project)" } else { "" }));
        ui.separator();
        let mut changed = false;
        match parsed {
            Err(e) => ui.text_colored([1.0, 0.5, 0.4, 1.0], format!("Not readable: {e}")),
            Ok(doc) => {
                let id = path.clone();
                ui.child_window("##asset_tree").build(ui, || changed = node(ui, "root", doc, &id));
            }
        }
        self.edited |= changed;
    }
}

/// One node of a BYML document: containers as tree nodes, values as fields (numbers, booleans, text); whether it changed.
fn node(ui: &Ui, key: &str, v: &mut super::byml::Byml, id: &str) -> bool {
    use super::byml::Byml;
    let id = format!("{id}/{key}");
    let label = format!("{key}##{id}");
    match v {
        Byml::Dict(d) => {
            let mut changed = false;
            if let Some(_open) = ui.tree_node(format!("{key}  {{{}}}##{id}", d.len())) {
                for (k, child) in d.iter_mut() {
                    changed |= node(ui, k, child, &id);
                }
            }
            changed
        }
        Byml::Array(a) => {
            let mut changed = false;
            if let Some(_open) = ui.tree_node(format!("{key}  [{}]##{id}", a.len())) {
                for (i, child) in a.iter_mut().enumerate() {
                    changed |= node(ui, &i.to_string(), child, &id);
                }
            }
            changed
        }
        Byml::F32(x) => ui.drag_config(&label).speed(0.01).build(ui, x),
        Byml::I32(x) => ui.drag_config(&label).build(ui, x),
        Byml::Bool(b) => ui.checkbox(&label, b),
        Byml::String(s) => ui.input_text(&label, s).build(),
        Byml::Binary(b) => {
            ui.text(format!("{key}: {} bytes", b.len()));
            false
        }
        other => {
            ui.text(format!("{key}: {}", scalar(other)));
            false
        }
    }
}

fn scalar(v: &super::byml::Byml) -> String {
    use super::byml::Byml;
    match v {
        Byml::Null => "null".into(),
        Byml::Bool(b) => b.to_string(),
        Byml::I32(x) => x.to_string(),
        Byml::U32(x) => format!("{x} ({x:#x})"),
        Byml::I64(x) => x.to_string(),
        Byml::U64(x) => format!("{x} ({x:#x})"),
        Byml::F32(x) => x.to_string(),
        Byml::F64(x) => x.to_string(),
        _ => String::new(),
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
