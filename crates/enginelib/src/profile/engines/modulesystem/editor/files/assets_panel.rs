// The Files window: the game's files as a folder tree beside a grid of icon cards, with the mods over them; folders are
// read when first opened. A file the project (a mod) provides is marked; the search box narrows the folder shown; a map
// opens in the Outliner, an actor's parameters in the Actor window, any other file in the Documents window, and each of them
// there as a more general form of file too. Packs and other archives are folders of the files they hold.

use crate::profile::engines::modulesystem::editor::files::assets::{self, Asset, Kind};
use crate::host::ui::cards;
use crate::profile::engines::modulesystem::editor::files::documents::{Form, Key};
use dear_imgui_rs::{StyleColor, Ui};
use std::collections::HashMap;
use std::sync::Arc as Rc;

/// What the grid shows.
#[derive(Clone, PartialEq, Debug)]
enum Loc {
    /// A RomFS folder, by its RomFS-relative path ("" the root).
    Files(String),
    /// Every pack, as a folder of what it holds.
    Packs,
    /// The files one pack holds.
    Pack(String),
    /// The files another archive holds, read when it is opened.
    Archive(String),
}

/// A card of the grid.
struct Item {
    name: String,
    /// The path the game loads it by (a folder's: where it leads); for a pack, its name.
    path: String,
    kind: Kind,
    size: u64,
    changed: bool,
    packs: u32,
    loose: bool,
    /// Opens in the grid when double-clicked.
    folder: bool,
    /// What a pack holds.
    count: Option<usize>,
}

pub struct Panel {
    /// Folders read so far, by their RomFS-relative path ("" the root).
    folders: HashMap<String, Rc<Vec<Asset>>>,
    filter: String,
    loc: Loc,
    back: Vec<Loc>,
    forward: Vec<Loc>,
    /// The tree opens the way to the folder shown (after a move that did not come from the tree).
    reveal: bool,
    items: Rc<Vec<Item>>,
    items_key: String,
    /// Bumped whenever what the folders hold is read again.
    epoch: u64,
    icon: f32,
    side: f32,
    project_only: bool,
    /// The file last clicked, and what it is.
    selected: Option<(String, Kind)>,
    /// The folders were read with the packs' files in them.
    with_packs: bool,
    /// The catalog generation shown, its packs, each pack's files, and the paths several packs hold.
    held: Option<Held>,
    /// What the archives opened hold (not packs), by the archive; an answer still to come from the game.
    archives: HashMap<String, Result<Vec<String>, String>>,
    asked: Option<std::sync::mpsc::Receiver<(String, Result<Vec<String>, String>)>>,
}

struct Held {
    generation: u64,
    packs: Vec<String>,
    files: Vec<Vec<String>>,
    shared: HashMap<String, usize>,
    total: usize,
    unreadable: usize,
}

impl Default for Panel {
    fn default() -> Self {
        Panel {
            folders: HashMap::new(),
            filter: String::new(),
            loc: Loc::Files(String::new()),
            back: Vec::new(),
            forward: Vec::new(),
            reveal: true,
            items: Rc::new(Vec::new()),
            items_key: String::new(),
            epoch: 0,
            icon: cards::DEFAULT_ICON,
            side: 190.0,
            project_only: false,
            selected: None,
            with_packs: false,
            held: None,
            archives: HashMap::new(),
            asked: None,
        }
    }
}

/// What the window asks of the editor this frame.
pub enum Ask {
    /// Open this map file (RomFS-relative) in the Outliner.
    OpenMap(String),
    /// Open this actor type in the Actor window.
    OpenActor(String),
    /// Open this file in the Documents window, in this form or as what it is.
    Open(Key, Option<Form>),
}

const DIM: [f32; 4] = [0.62, 0.62, 0.64, 1.0];
const TEXT: [f32; 4] = [0.92, 0.92, 0.92, 1.0];

impl Panel {
    pub fn draw(&mut self, ui: &Ui) -> Option<Ask> {
        self.refresh_packs();
        if let Some((path, files)) = self.asked.as_ref().and_then(|a| a.try_recv().ok()) {
            self.archives.insert(path, files);
            self.asked = None;
            self.epoch += 1;
        }
        self.toolbar(ui);
        self.crumbs(ui);
        ui.separator();
        let mut ask = None;
        let footer = ui.frame_height_with_spacing();
        let height = ui.content_region_avail()[1] - footer;
        let side = self.side;
        ui.child_window("##assets_side").size([side, height]).build(ui, || self.tree(ui));
        cards::splitter(ui, &mut self.side, height);
        ui.child_window("##assets_grid").size([0.0, height]).build(ui, || self.grid(ui, &mut ask));
        self.status(ui);
        self.reveal = false;
        ask
    }

    /// Back, forward and up, the search box, the size and filter popups, and Reload.
    fn toolbar(&mut self, ui: &Ui) {
        let go = |ui: &Ui, label: &str, on: bool| {
            let _dim = (!on).then(|| ui.push_style_color(StyleColor::Text, DIM));
            ui.button(label) && on
        };
        if go(ui, "<", !self.back.is_empty()) {
            if let Some(to) = self.back.pop() {
                self.forward.push(std::mem::replace(&mut self.loc, to));
                self.reveal = true;
            }
        }
        ui.same_line();
        if go(ui, ">", !self.forward.is_empty()) {
            if let Some(to) = self.forward.pop() {
                self.back.push(std::mem::replace(&mut self.loc, to));
                self.reveal = true;
            }
        }
        ui.same_line();
        let up = match &self.loc {
            Loc::Files(p) if !p.is_empty() => Some(Loc::Files(p.rsplit_once('/').map_or(String::new(), |(a, _)| a.to_string()))),
            Loc::Pack(_) => Some(Loc::Packs),
            Loc::Archive(path) => Some(Loc::Files(path.rsplit_once('/').map_or(String::new(), |(f, _)| f.to_string()))),
            _ => None,
        };
        if go(ui, "^", up.is_some()) {
            self.go(up.unwrap());
            self.reveal = true;
        }
        ui.same_line();
        ui.set_next_item_width(-190.0);
        ui.input_text("##assets_filter", &mut self.filter).hint("Search").build();
        ui.same_line();
        cards::size_popup(ui, &mut self.icon);
        ui.same_line();
        if ui.button("Filter") {
            ui.open_popup("##assets_filter_menu");
        }
        if let Some(_p) = ui.begin_popup("##assets_filter_menu") {
            ui.checkbox("Only what the project provides", &mut self.project_only);
        }
        ui.same_line();
        if ui.button("Reload") {
            self.folders.clear();
            self.epoch += 1;
            crate::profile::engines::modulesystem::ares::pack_catalog::reset();
        }
    }

    /// The way to what is shown, each step a button.
    fn crumbs(&mut self, ui: &Ui) {
        let mut steps: Vec<(String, Loc)> = Vec::new();
        match &self.loc {
            Loc::Files(path) => {
                steps.push(("Game files".into(), Loc::Files(String::new())));
                let mut at = String::new();
                for part in path.split('/').filter(|p| !p.is_empty()) {
                    if !at.is_empty() {
                        at.push('/');
                    }
                    at.push_str(part);
                    steps.push((part.to_string(), Loc::Files(at.clone())));
                }
            }
            Loc::Packs => steps.push(("Packs".into(), Loc::Packs)),
            Loc::Pack(name) => {
                steps.push(("Packs".into(), Loc::Packs));
                steps.push((name.clone(), self.loc.clone()));
            }
            Loc::Archive(path) => {
                let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
                steps.push((if folder.is_empty() { "RomFS".into() } else { folder.to_string() }, Loc::Files(folder.to_string())));
                steps.push((path.rsplit('/').next().unwrap_or(path).to_string(), self.loc.clone()));
            }
        }
        let flat = ui.push_style_color(StyleColor::Button, [0.0, 0.0, 0.0, 0.0]);
        let mut to = None;
        let last = steps.len() - 1;
        for (i, (label, loc)) in steps.into_iter().enumerate() {
            if i > 0 {
                ui.same_line_with_spacing(0.0, 0.0);
                ui.text_disabled(">");
                ui.same_line_with_spacing(0.0, 0.0);
            }
            if ui.small_button(format!("{label}##crumb{i}")) && i != last {
                to = Some(loc);
            }
            if i != last {
                ui.same_line_with_spacing(0.0, 0.0);
            }
        }
        drop(flat);
        ui.new_line();
        if let Some(to) = to {
            self.go(to);
            self.reveal = true;
        }
    }

    /// The folders as a tree, and the packs.
    fn tree(&mut self, ui: &Ui) {
        let here = self.loc == Loc::Files(String::new());
        ui.set_next_item_open_with_cond(true, dear_imgui_rs::Condition::Once);
        let root = ui
            .tree_node_config("Game files")
            .selected(here)
            .open_on_arrow(true)
            .span_avail_width(true)
            .push();
        if ui.is_item_clicked() && !ui.is_item_toggled_open() {
            self.go(Loc::Files(String::new()));
        }
        if root.is_some() {
            self.folder_nodes(ui, "");
        }
        let packs = matches!(self.loc, Loc::Packs | Loc::Pack(_));
        let count = self.held.as_ref().map_or(0, |h| h.packs.len());
        let leaf = ui.tree_node_config(format!("Packs ({count})###packs_root")).selected(packs).leaf(true).span_avail_width(true).push();
        if ui.is_item_clicked() {
            self.go(Loc::Packs);
        }
        drop(leaf);
    }

    /// The folders inside `rel`, each a node that opens to its own.
    fn folder_nodes(&mut self, ui: &Ui, rel: &str) {
        let list = self.listing(rel);
        for a in list.iter().filter(|a| a.kind == Kind::Folder) {
            let path = if rel.is_empty() { a.name.clone() } else { format!("{rel}/{}", a.name) };
            let shown = matches!(&self.loc, Loc::Files(p) if *p == path);
            if self.reveal && matches!(&self.loc, Loc::Files(p) if p.starts_with(&format!("{path}/"))) {
                ui.set_next_item_open(true);
            }
            let node = ui.tree_node_config(format!("{}##tree/{path}", a.name)).selected(shown).open_on_arrow(true).span_avail_width(true).push();
            if ui.is_item_clicked() && !ui.is_item_toggled_open() {
                self.go(Loc::Files(path.clone()));
            }
            if node.is_some() {
                self.folder_nodes(ui, &path);
            }
        }
    }

    /// The entries of a RomFS folder as the game's loads see them (read once, until Reload).
    fn listing(&mut self, rel: &str) -> Rc<Vec<Asset>> {
        // The packs' files join the folders they load from once every pack is read (read again then).
        let complete = crate::profile::engines::modulesystem::ares::pack_catalog::complete();
        if complete != self.with_packs {
            self.with_packs = complete;
            self.folders.clear();
            self.epoch += 1;
        }
        self.folders
            .entry(rel.to_string())
            .or_insert_with(|| {
                Rc::new(if !complete {
                    assets::folder(rel)
                } else {
                    crate::profile::engines::modulesystem::ares::pack_catalog::with(|c| {
                        let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
                        let packed = c.files.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, v)| (k.as_str(), v.len() as u32));
                        assets::loaded_folder(rel, packed)
                    })
                })
            })
            .clone()
    }

    fn go(&mut self, to: Loc) {
        if to != self.loc {
            self.back.push(std::mem::replace(&mut self.loc, to));
            self.forward.clear();
        }
    }

    /// The cards of the place shown, rebuilt when it, the search or what is read changes.
    fn cards(&mut self) -> Rc<Vec<Item>> {
        let generation = self.held.as_ref().map_or(0, |h| h.generation);
        let here = self.loc.clone();
        let list = match &here {
            Loc::Files(rel) => Some(self.listing(rel)),
            _ => None,
        };
        let key = format!("{:?}|{}|{}|{generation}|{}", self.loc, self.filter, self.project_only, self.epoch);
        if key == self.items_key {
            return self.items.clone();
        }
        let needle = self.filter.to_lowercase();
        let hit = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);
        let mut out = Vec::new();
        match &self.loc {
            Loc::Files(rel) => {
                for a in list.iter().flat_map(|l| l.iter()) {
                    let folder = a.kind == Kind::Folder;
                    if !hit(&a.name) || (self.project_only && !folder && !a.changed) {
                        continue;
                    }
                    let path = if rel.is_empty() { a.name.clone() } else { format!("{rel}/{}", a.name) };
                    out.push(Item { name: a.name.clone(), path, kind: a.kind, size: a.size, changed: a.changed, packs: a.packs, loose: a.loose, folder, count: None });
                }
            }
            Loc::Packs => {
                if let Some(h) = &self.held {
                    for (i, name) in h.packs.iter().enumerate().filter(|(_, n)| hit(n)) {
                        out.push(Item { name: name.clone(), path: name.clone(), kind: Kind::Folder, size: 0, changed: false, packs: 0, loose: false, folder: true, count: Some(h.files[i].len()) });
                    }
                }
            }
            Loc::Pack(pack) => {
                if let Some(h) = &self.held {
                    if let Some(i) = h.packs.iter().position(|p| p == pack) {
                        for f in h.files[i].iter().filter(|f| hit(f)) {
                            let name = f.rsplit_once('/').map_or(f.as_str(), |(_, n)| n).to_string();
                            let packs = h.shared.get(f).copied().unwrap_or(1) as u32;
                            out.push(Item { name, path: f.clone(), kind: Kind::of(f), size: 0, changed: false, packs, loose: false, folder: false, count: None });
                        }
                    }
                }
            }
            Loc::Archive(path) => {
                if let Some(Ok(files)) = self.archives.get(path) {
                    for f in files.iter().filter(|f| hit(f)) {
                        out.push(Item { name: f.clone(), path: f.clone(), kind: Kind::of(f), size: 0, changed: false, packs: 0, loose: false, folder: false, count: None });
                    }
                }
            }
        }
        self.items_key = key;
        self.items = Rc::new(out);
        self.items.clone()
    }

    fn grid(&mut self, ui: &Ui, ask: &mut Option<Ask>) {
        let items = self.cards();
        if let (Loc::Packs | Loc::Pack(_), Some(h)) = (&self.loc, &self.held) {
            if h.packs.len() + h.unreadable < h.total {
                ui.text_disabled(format!("Reading the packs through the game: {} of {}", h.packs.len() + h.unreadable, h.total));
            }
            if h.unreadable > 0 {
                ui.text_disabled(format!("{} packs could not be read", h.unreadable));
            }
        }
        if let Loc::Archive(path) = &self.loc {
            match self.archives.get(path) {
                Some(Ok(_)) => {}
                Some(Err(e)) => ui.text_colored([1.0, 0.5, 0.4, 1.0], format!("Not readable: {e}")),
                None => ui.text_disabled("Reading the archive through the game..."),
            }
        }
        if items.is_empty() {
            ui.text_disabled(if self.filter.is_empty() { "Nothing here." } else { "Nothing matches the search." });
            return;
        }
        let chosen = self.selected.as_ref().map(|(p, _)| p.clone());
        let mut copy = None;
        let mut asked = None;
        let archive = match &self.loc {
            Loc::Pack(a) | Loc::Archive(a) => Some(a.clone()),
            _ => None,
        };
        let click = cards::grid(
            ui,
            items.len(),
            self.icon,
            &|i| chosen.as_deref() == Some(items[i].path.as_str()) && !items[i].folder,
            &mut |ui, i, card| {
                let it = &items[i];
                crate::profile::engines::modulesystem::editor::files::kind_icon::kind_icon(ui, card.min, card.icon, it.kind);
                if it.changed {
                    cards::changed_mark(ui, card);
                }
                let label = match it.count {
                    Some(n) if card.list => format!("{}  ({n})", it.name),
                    _ => it.name.clone(),
                };
                cards::name(ui, card, &label, if it.folder { TEXT } else { [0.85, 0.85, 0.88, 1.0] });
            },
            &mut |ui, i| {
                let it = &items[i];
                if ui.is_item_hovered() {
                    ui.tooltip_text(describe(it));
                }
                if let Some(_p) = ui.begin_popup_context_item() {
                    if !it.folder {
                        if it.kind != Kind::Archive && ui.menu_item("Open") {
                            asked = open(&it.path, archive.as_deref(), it.kind, None);
                        }
                        if let Some(_as) = ui.begin_menu("Open as") {
                            for form in Form::of(&it.path) {
                                if ui.menu_item(form.label()) {
                                    asked = open(&it.path, archive.as_deref(), it.kind, Some(*form));
                                }
                            }
                        }
                    }
                    if ui.menu_item("Copy path") {
                        copy = Some(it.path.clone());
                    }
                }
            },
        );
        if let Some(text) = copy {
            if let Ok(c) = std::ffi::CString::new(text) {
                unsafe { dear_imgui_rs::sys::igSetClipboardText(c.as_ptr()) };
            }
        }
        if asked.is_some() {
            *ask = asked;
        }
        let Some(click) = click else { return };
        let it = &items[click.index];
        if !it.folder {
            self.selected = Some((it.path.clone(), it.kind));
        }
        if !click.double {
            return;
        }
        if it.folder {
            let to = match self.loc {
                Loc::Packs => Loc::Pack(it.path.clone()),
                _ => Loc::Files(it.path.clone()),
            };
            self.go(to);
            self.reveal = true;
            return;
        }
        // An archive opens as a folder, except one inside another.
        if it.kind == Kind::Archive && archive.is_none() {
            let path = it.path.strip_suffix(".zs").unwrap_or(&it.path).to_string();
            if self.held.as_ref().is_some_and(|h| h.packs.contains(&path)) {
                self.go(Loc::Pack(path));
            } else {
                if !self.archives.contains_key(&path) {
                    self.asked = Some(read_archive(path.clone()));
                }
                self.go(Loc::Archive(path));
            }
            return;
        }
        *ask = open(&it.path, archive.as_deref(), it.kind, None);
    }

    /// The line under the grid: the file selected, or what is shown.
    fn status(&self, ui: &Ui) {
        match &self.selected {
            Some((path, kind)) => ui.text_disabled(format!("{path}  ({})", kind.label())),
            None => ui.text_disabled(format!("{} items", self.items.len())),
        }
        ui.same_line();
        let n = self.items.len();
        let text = format!("{n} items");
        let w = ui.calc_text_size(&text)[0];
        if self.selected.is_some() {
            ui.set_cursor_pos([ui.window_size()[0] - w - 10.0, ui.cursor_pos()[1]]);
            ui.text_disabled(text);
        }
    }

    /// The packs read so far through the game, as folders of the files they hold.
    fn refresh_packs(&mut self) {
        let generation = crate::profile::engines::modulesystem::ares::pack_catalog::generation();
        if self.held.as_ref().is_some_and(|h| h.generation == generation) {
            return;
        }
        self.held = Some(crate::profile::engines::modulesystem::ares::pack_catalog::with(|c| {
            let mut files: Vec<Vec<String>> = vec![Vec::new(); c.packs.len()];
            for (path, packs) in &c.files {
                for &p in packs {
                    files[p as usize].push(path.clone());
                }
            }
            let shared = c.files.iter().filter(|f| f.1.len() > 1).map(|(k, v)| (k.clone(), v.len())).collect();
            Held { generation, packs: c.packs.clone(), files, shared, total: c.total, unreadable: c.unreadable.len() }
        }));
    }
}

/// The tooltip of a card.
fn describe(it: &Item) -> String {
    if let Some(n) = it.count {
        return format!("{} - {n} files", it.name);
    }
    if it.folder {
        return it.path.clone();
    }
    let place = match (it.loose, it.packs) {
        (true, 0) => String::new(),
        (true, n) => format!(" - loose, and in {n} pack{}", if n > 1 { "s" } else { "" }),
        (false, n) => format!(" - in {n} pack{}", if n > 1 { "s" } else { "" }),
    };
    format!(
        "{}\n{}{}{place}{}",
        it.path,
        it.kind.label(),
        if it.size > 0 { format!(" - {}", size(it.size)) } else { String::new() },
        if it.changed { " - the project provides it" } else { "" }
    )
}

/// The actor type a file is the parameters of.
fn actor_of(path: &str) -> Option<&str> {
    path.strip_prefix("Actor/")?.strip_suffix(".engine__actor__ActorParam.bgyml").filter(|n| !n.contains('/'))
}

/// What to do to open the file `path`, held by `archive` where it was found in one, in `form` or as what it is.
fn open(path: &str, archive: Option<&str>, kind: Kind, form: Option<Form>) -> Option<Ask> {
    if form.is_none() {
        if kind == Kind::Map {
            return Some(Ask::OpenMap(path.to_string()));
        }
        if let Some(actor) = actor_of(path) {
            return Some(Ask::OpenActor(actor.to_string()));
        }
    }
    let path = path.strip_suffix(".zs").unwrap_or(path);
    let key = match archive {
        // A map file is read and saved by its scene, wherever it lies.
        Some(a) if kind != Kind::Map => Key { archive: Some(a.to_string()), path: path.to_string() },
        _ if kind == Kind::Map => Key { archive: None, path: path.to_string() },
        _ => crate::profile::engines::modulesystem::editor::files::documents_panel::find(path)?,
    };
    Some(Ask::Open(key, form))
}

/// Has the game load the archive `path`, and reads what it holds. (Not with the game's archive class, which refuses the layout and
/// font archives: TotK 1.1.2 has other classes for those.)
fn read_archive(path: String) -> std::sync::mpsc::Receiver<(String, Result<Vec<String>, String>)> {
    let (done, answer) = std::sync::mpsc::channel();
    crate::profile::game_thread::post(move || {
        let files = crate::profile::engines::modulesystem::ares::file(&path)
            .ok_or_else(|| "the game does not load it".to_string())
            .and_then(|b| crate::profile::libs::sead::resource::archive_writer::read(&b).map(|(files, _)| files.into_iter().map(|f| f.name).collect()));
        let _ = done.send((path, files));
    });
    answer
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
