// The Documents window: each open file in a tab of its own, in the editor made for what it is. A value that names another
// file is a link to it. Every file can be written out and replaced by one from disk.

use std::collections::HashMap;

use dear_imgui_rs::{ListClipper, TabItemFlags, Ui};

use crate::host::file_panel;
use crate::host::workspace::images;
use crate::profile::libs::agl::{texture_data::TextureFile, utl::texture_data_png as png_file};
use crate::profile::libs::lms::message::{self as msbt, Msbt};

use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::editor::files::documents::{Content, Document, Documents, Form, Key};
use crate::profile::libs::byaml::message::dynamic_widget;

const EXPORT: &str = "editor_export";
const REPLACE: &str = "editor_replace";
const ERROR: [f32; 4] = [1.0, 0.5, 0.4, 1.0];

/// What the window keeps between frames.
#[derive(Default)]
pub struct Panel {
    /// The document an Export or Replace panel was opened for.
    chosen_for: Option<Key>,
    /// The path typed where there is no file panel.
    typed: String,
    /// What the last Export or Replace came to.
    note: String,
    search: String,
    /// The message shown (its index), the text typed for it, and why that is no message.
    message: Option<(Key, usize, String, Option<String>)>,
    links: Links,
    picture: Picture,
}

/// The texture shown: which layer and level, its colours or one channel, and the workspace's picture of it.
#[derive(Default)]
struct Picture {
    layer: i32,
    level: i32,
    /// 0 the colours, 1 to 4 red, green, blue and alpha.
    channel: usize,
    /// The picture's key, and its size (None: it could not be decoded).
    shown: Option<(String, Option<[f32; 2]>)>,
}

/// Which texts name files: looked up once each, until the packs' catalog changes.
#[derive(Default)]
struct Links {
    generation: u64,
    known: HashMap<String, Option<Key>>,
}

impl Links {
    /// The file `text` names (a "?" or "Work/" reference, or a path the game loads by).
    fn target(&mut self, text: &str) -> Option<Key> {
        if !text.contains('/') || !text.contains('.') {
            return None;
        }
        let now = crate::profile::engines::modulesystem::ares::pack_catalog::generation();
        if self.generation != now {
            self.generation = now;
            self.known.clear();
        }
        self.known.entry(text.to_string()).or_insert_with(|| find(&crate::profile::engines::modulesystem::engine::actor::actor_pack::file_by_text(text))).clone()
    }
}

/// The file the game loads by `path`: loose, else in the first pack that has it.
pub fn find(path: &str) -> Option<Key> {
    let path = path.strip_suffix(".zs").unwrap_or(path);
    let at = crate::horizon::fs::romfs::romfs_path(path);
    let loose = at.is_file() || std::path::Path::new(&format!("{}.zs", at.display())).is_file();
    let archive = if loose { None } else { Some(crate::profile::engines::modulesystem::ares::pack_catalog::pack_of(path)?) };
    Some(Key { archive, path: path.to_string() })
}

impl Panel {
    /// Draws the open documents; the file a link was clicked to, if one was.
    pub fn draw(&mut self, ui: &Ui, docs: &mut Documents) -> Option<Key> {
        docs.update();
        self.take_chosen(docs);
        for e in &docs.errors {
            ui.text_colored(ERROR, format!("Not opened: {e}"));
        }
        if docs.loading() {
            ui.text_disabled("Reading the file through the game...");
        }
        if !docs.open.iter().any(|d| d.shown) {
            ui.text_disabled("Double-click a file in Files.");
            return None;
        }
        let mut follow = None;
        let front = docs.front.take();
        if let Some(_bar) = ui.tab_bar("##documents") {
            for d in docs.open.iter_mut().filter(|d| d.shown) {
                let id = format!("{}###{}|{}", d.key.name(), d.key.archive.as_deref().unwrap_or(""), d.key.path);
                let mut flags = TabItemFlags::empty();
                if d.changed() {
                    flags |= TabItemFlags::UNSAVED_DOCUMENT;
                }
                if front.as_ref() == Some(&d.key) {
                    flags |= TabItemFlags::SET_SELECTED;
                }
                let mut open = true;
                if let Some(_tab) = ui.tab_item_with_flags(&id, Some(&mut open), flags) {
                    self.document(ui, d, &mut follow);
                }
                d.shown = open;
            }
        }
        follow
    }

    /// The path chosen in a panel opened before.
    fn take_chosen(&mut self, docs: &mut Documents) {
        let (export, replace) = (file_panel::take(EXPORT), file_panel::take(REPLACE));
        let Some(d) = self.chosen_for.as_ref().and_then(|k| docs.open.iter_mut().find(|d| d.key == *k)) else { return };
        if let Some(to) = export {
            self.note = export_to(d, &to, self.picture.layer, self.picture.level);
        }
        if let Some(from) = replace {
            self.note = replace_by(d, &from, self.picture.layer);
            self.message = None;
        }
    }

    fn document(&mut self, ui: &Ui, d: &mut Document, follow: &mut Option<Key>) {
        ui.text(&d.key.path);
        if let Some(archive) = &d.key.archive {
            ui.text_disabled(format!("in {archive}"));
        }
        let packs = crate::profile::engines::modulesystem::ares::pack_catalog::with(|c| c.files.get(&d.key.path).map(|p| p.iter().map(|&i| c.packs[i as usize].clone()).collect::<Vec<_>>())).unwrap_or_default();
        if d.key.archive.as_ref().is_some_and(|a| packs.contains(a)) && packs.len() > 1 {
            ui.same_line();
            ui.text_disabled(format!("and {} other packs", packs.len() - 1));
            if ui.is_item_hovered() {
                const SHOWN: usize = 30;
                let more = packs.len().saturating_sub(SHOWN);
                let list = packs.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("\n");
                let rest = if more > 0 { format!("\nand {more} more") } else { String::new() };
                ui.tooltip_text(format!("Save changes the copy in {} only.\n\n{list}{rest}", d.key.archive.as_deref().unwrap_or_default()));
            }
        }
        for form in Form::of(&d.key.path) {
            if ui.radio_button_bool(form.label(), d.form == *form) {
                d.show_as(*form);
                self.message = None;
            }
            ui.same_line();
        }
        if ui.button("Export...") {
            self.ask(ui, d, true);
        }
        ui.same_line();
        if ui.button("Replace...") {
            self.ask(ui, d, false);
        }
        ui.same_line();
        {
            let _off = ui.begin_disabled_with_cond(!d.changed());
            if ui.button("Revert") {
                d.revert();
                self.message = None;
            }
            if ui.is_item_hovered() {
                ui.tooltip_text("Back to the file as it was opened or last saved");
            }
        }
        self.typed_path(ui, d);
        if !self.note.is_empty() && self.chosen_for.as_ref() == Some(&d.key) {
            ui.text_wrapped(&self.note);
        }
        ui.separator();
        let picture = format!("document/{}/{}/{}", d.key.archive.as_deref().unwrap_or(""), d.key.path, d.revision());
        let changed = match &mut d.content {
            Err(e) => {
                ui.text_colored(ERROR, format!("Not readable as {}: {e}", d.form.label()));
                false
            }
            Ok(Content::Byml(doc)) => {
                let links = &mut self.links;
                let mut changed = false;
                ui.child_window("##byml").build(ui, || changed = root(ui, doc, links, follow));
                changed
            }
            Ok(Content::Messages(m)) => messages(ui, &d.key, m, &mut self.search, &mut self.message),
            Ok(Content::Texture(t)) => {
                self.picture.draw(ui, t, &picture);
                false
            }
            Ok(Content::Bytes(b)) => {
                hex(ui, b);
                false
            }
        };
        if changed {
            d.touch();
        }
    }

    fn ask(&mut self, ui: &Ui, d: &Document, export: bool) {
        self.chosen_for = Some(d.key.clone());
        self.note.clear();
        let asked = if export { file_panel::save(EXPORT, &export_name(d)) } else { file_panel::open(REPLACE) };
        if !asked {
            ui.open_popup(if export { "Export to" } else { "Replace by" });
        }
    }

    /// Where the system has no file panel: the path, typed.
    fn typed_path(&mut self, ui: &Ui, d: &mut Document) {
        for (name, export) in [("Export to", true), ("Replace by", false)] {
            let Some(_open) = ui.begin_popup(name) else { continue };
            ui.input_text("Path", &mut self.typed).build();
            if ui.button(name) {
                let path = std::path::PathBuf::from(self.typed.trim());
                self.note = if export { export_to(d, &path, self.picture.layer, self.picture.level) } else { replace_by(d, &path, self.picture.layer) };
                self.message = None;
                ui.close_current_popup();
            }
        }
    }
}

/// The name proposed for a file written out: a texture's as the picture it is shown as.
fn export_name(d: &Document) -> String {
    match &d.content {
        Ok(Content::Texture(_)) => format!("{}.png", d.key.name().rsplit_once('.').map_or(d.key.name(), |(n, _)| n)),
        _ => d.key.name().to_string(),
    }
}

/// Writes the file out; a texture to a ".png" as the picture of a layer's level.
fn export_to(d: &Document, to: &std::path::Path, layer: i32, level: i32) -> String {
    let bytes = match &d.content {
        Ok(Content::Texture(t)) if to.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) => {
            t.pixels(layer as usize, level as usize).ok_or_else(|| "the texture could not be decoded".to_string()).and_then(|(w, h, px)| png_file::write(w, h, &px))
        }
        _ => Ok(d.bytes()),
    };
    match bytes.and_then(|b| std::fs::write(to, b).map_err(|e| e.to_string())) {
        Ok(()) => format!("Written to {}", to.display()),
        Err(e) => format!("Not written: {}: {e}", to.display()),
    }
}

/// Puts a file from disk in the document's place, or a PNG in a texture's layer.
fn replace_by(d: &mut Document, from: &std::path::Path, layer: i32) -> String {
    let replaced = std::fs::read(from).map_err(|e| e.to_string()).and_then(|b| match &mut d.content {
        Ok(Content::Texture(t)) if b.starts_with(b"\x89PNG") => {
            let (w, h, px) = png_file::read(&b)?;
            if (w, h) != (t.width, t.height) {
                return Err(format!("it has {w} x {h} pixels, the texture {} x {}", t.width, t.height));
            }
            t.set_layer(layer as usize, &px)?;
            d.touch();
            Ok(())
        }
        _ => d.replace(b),
    });
    match replaced {
        Ok(()) => format!("Replaced by {}; Save keeps it", from.display()),
        Err(e) => format!("Not replaced: {}: {e}", from.display()),
    }
}

impl Picture {
    fn draw(&mut self, ui: &Ui, t: &TextureFile, name: &str) {
        ui.text(format!("{} x {}, {} layers, {} levels, {:?} ({:#x})", t.width, t.height, t.layers, t.levels, t.codec, t.format));
        self.layer = self.layer.clamp(0, t.layers as i32 - 1);
        self.level = self.level.clamp(0, t.levels as i32 - 1);
        for (label, value, count) in [("Layer", &mut self.layer, t.layers), ("Level", &mut self.level, t.levels)] {
            if count > 1 {
                ui.set_next_item_width(140.0);
                ui.slider(label, 0, count as i32 - 1, value);
                ui.same_line();
            }
        }
        for (i, label) in ["RGBA", "R", "G", "B", "A"].into_iter().enumerate() {
            if ui.radio_button_bool(label, self.channel == i) {
                self.channel = i;
            }
            if i < 4 {
                ui.same_line();
            }
        }
        let key = format!("{name}/{}/{}/{}", self.layer, self.level, self.channel);
        if self.shown.as_ref().is_none_or(|s| s.0 != key) {
            if let Some((old, _)) = self.shown.take() {
                images::remove(&old);
            }
            let size = t.pixels(self.layer as usize, self.level as usize).map(|(w, h, mut px)| {
                if self.channel > 0 {
                    px.chunks_exact_mut(4).for_each(|p| {
                        let v = p[self.channel - 1];
                        p.copy_from_slice(&[v, v, v, 255]);
                    });
                }
                images::queue(key.clone(), w as u32, h as u32, px);
                [w as f32, h as f32]
            });
            self.shown = Some((key.clone(), size));
        }
        let Some((_, Some([w, h]))) = self.shown else {
            ui.text_colored(ERROR, "This texture could not be decoded.");
            return;
        };
        let room = ui.content_region_avail();
        // As large as the window lets it be; a small one by whole pixels.
        let fit = (room[0] / w).min(room[1] / h).max(0.01);
        let scale = if fit >= 1.0 { fit.floor() } else { fit };
        if let Some(id) = images::get(&key) {
            dear_imgui_rs::Image::new(ui, id, [w * scale, h * scale]).build();
        }
    }
}

/// A BYML document's top level, its entries open to see.
fn root(ui: &Ui, doc: &mut Byml, links: &mut Links, follow: &mut Option<Key>) -> bool {
    match doc {
        Byml::Dict(d) => d.iter_mut().fold(false, |c, (k, v)| node(ui, k, v, links, follow) | c),
        Byml::Array(a) => rows(ui, a, links, follow),
        other => node(ui, "", other, links, follow),
    }
}

/// An array's entries, only those in view drawn.
fn rows(ui: &Ui, a: &mut [Byml], links: &mut Links, follow: &mut Option<Key>) -> bool {
    a.iter_mut().enumerate().fold(false, |c, (i, v)| {
        let _id = ui.push_id(i as i32);
        node(ui, &i.to_string(), v, links, follow) | c
    })
}

/// What tells an entry of a list from the others: its name, where it has one.
fn entry_name(v: &Byml) -> Option<&str> {
    ["Name", "name", "__RowId", "Gyaml", "Label", "Key"].iter().find_map(|k| v.get(k)?.as_str())
}

/// One node: containers as tree nodes, values as fields; whether it changed.
fn node(ui: &Ui, key: &str, v: &mut Byml, links: &mut Links, follow: &mut Option<Key>) -> bool {
    let vector = |a: &[Byml]| a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_)));
    let name = entry_name(v).map(|n| format!("  {n}")).unwrap_or_default();
    match v {
        Byml::Dict(d) => {
            let Some(_open) = ui.tree_node(format!("{key}{name}###{key}")) else { return false };
            d.iter_mut().fold(false, |c, (k, v)| node(ui, k, v, links, follow) | c)
        }
        Byml::Array(a) if !vector(a) => {
            let Some(_open) = ui.tree_node(format!("{key} [{}]###{key}", a.len())) else { return false };
            rows(ui, a, links, follow)
        }
        _ => {
            let target = v.as_str().and_then(|s| links.target(s));
            let to = dynamic_widget(ui, key, v);
            if let Some(target) = target {
                ui.same_line();
                let _id = ui.push_id(key);
                if ui.small_button("Open") {
                    *follow = Some(target.clone());
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(&target.path);
                }
            }
            match to {
                Some(to) => {
                    *v = to;
                    true
                }
                None => false,
            }
        }
    }
}

/// A message file: its labels beside the message chosen; whether one changed.
fn messages(ui: &Ui, key: &Key, m: &mut Msbt, search: &mut String, shown: &mut Option<(Key, usize, String, Option<String>)>) -> bool {
    if shown.as_ref().is_some_and(|s| s.0 != *key) {
        *shown = None;
    }
    ui.set_next_item_width(-1.0);
    ui.input_text("##messages_search", search).hint("Search labels and text").build();
    let text = |i: usize| m.message(i).map(|p| msbt::to_edit(&p));
    let needle = search.to_lowercase();
    let list: Vec<(String, usize, Option<String>)> = m
        .labels()
        .into_iter()
        .map(|(label, i)| (label, i, text(i)))
        .filter(|(label, _, text)| needle.is_empty() || label.to_lowercase().contains(&needle) || text.as_ref().is_some_and(|t| t.to_lowercase().contains(&needle)))
        .collect();
    let height = ui.content_region_avail()[1];
    ui.child_window("##labels").size([0.0, height * 0.6]).build(ui, || {
        let columns = ui.content_region_avail()[0] * 0.35;
        let clipper = ListClipper::new(list.len()).begin(ui);
        for row in clipper.iter() {
            let (label, i, text) = &list[row];
            let selected = shown.as_ref().is_some_and(|s| s.1 == *i);
            if ui.selectable_config(format!("{label}###{i}")).selected(selected).build() {
                *shown = text.clone().map(|t| (key.clone(), *i, t, None));
            }
            ui.same_line_with_pos(columns);
            match text {
                Some(t) => ui.text(t.replace('\n', " / ")),
                None => ui.text_disabled("(not readable)"),
            }
        }
    });
    ui.separator();
    let Some((_, index, text, error)) = shown else {
        ui.text_disabled("Click a message to edit it.");
        return false;
    };
    // As it is now, where it changed otherwise.
    if let (None, false, Some(now)) = (&error, ui.is_any_item_active(), m.message(*index)) {
        *text = msbt::to_edit(&now);
    }
    let mut changed = false;
    let room = ui.content_region_avail();
    if ui.input_text_multiline("##message", text, [room[0], room[1] - ui.text_line_height_with_spacing()]).build() {
        *error = msbt::from_edit(text).and_then(|p| m.set_message(*index, &p)).err();
        changed = error.is_none();
    }
    match error {
        Some(e) => ui.text_colored(ERROR, format!("Not taken: {e}")),
        None => ui.text_disabled("<group:type data> is a tag of the game's (a colour, a pause, an icon); \\< is the character <"),
    }
    changed
}

/// A file's bytes, sixteen a line.
fn hex(ui: &Ui, b: &[u8]) {
    ui.text_disabled(format!("{} bytes", b.len()));
    ui.child_window("##bytes").build(ui, || {
        let clipper = ListClipper::new(b.len().div_ceil(16)).begin(ui);
        for line in clipper.iter() {
            let row = &b[line * 16..b.len().min(line * 16 + 16)];
            let hex: String = row.iter().map(|x| format!("{x:02x} ")).collect();
            let text: String = row.iter().map(|&x| if (0x20..0x7f).contains(&x) { x as char } else { '.' }).collect();
            ui.text(format!("{:08x}  {hex:48} {text}", line * 16));
        }
    });
}
