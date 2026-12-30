// The Systems window: the game's systems (the modules of its ModuleSystem), each by the name, the colour and the order it
// gives the developers' tools itself.

mod tool_icon;

use std::collections::BTreeSet;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use crate::host::ui::cards;
use crate::profile::engines::modulesystem::engine::component::english_names::english;
use crate::profile::engines::modulesystem::engine::module::module_system::{Module, ModuleSystem};
use crate::profile::engines::modulesystem::engine::system::pause_mgr::PauseMgr;
use crate::guest::memory::read_u64;
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{pack_catalog, param_registry};
use crate::profile::engines::modulesystem::editor::files::documents::{Documents, Holder, Key};
use crate::profile::engines::modulesystem::editor::files::parameter_files::{self, Loaded};
use crate::profile::given::{in_main, Given};

/// What a pause has to stop (a name of the game's PauseConfig) for a system to stand still, by the system's class; those
/// of the systems that something of their own stops.
pub static STOPS: Given<&'static [(usize, &'static CStr)]> = Given::new();

/// Where the game's object for a system's parameter file is.
pub enum File {
    /// The game's own reference to it.
    Named(&'static str),
    /// The pointer reached by following `steps` (the pointer at each offset from the one before) from the system's module.
    Module(&'static [u64]),
    /// The same from the static at main + `global`.
    Static { global: usize, steps: &'static [u64] },
}

/// A parameter file a system goes by: its settings.
pub struct Settings {
    /// The system's class.
    pub class: usize,
    pub file: File,
}

pub static SETTINGS: Given<&'static [Settings]> = Given::new();

/// Numbers a system counts by itself, by our own label for them: (module) -> each thing's name and its number.
pub struct Counts {
    pub class: usize,
    pub label: &'static str,
    pub read: fn(u64) -> Vec<(String, u32)>,
}

pub static COUNTS: Given<&'static [Counts]> = Given::new();

/// The settings of one system, as they were read.
struct Shown {
    module: u64,
    files: Vec<Loaded>,
}

/// Reads the files of the system `module` of class `class`, and what an edit of each starts from. On the game's main thread.
fn read_files(module: u64, class: usize, staged: &ModBuilder, project: &Project) -> (Shown, Vec<(Key, Vec<u8>)>) {
    let mut read = Vec::new();
    let mut files = Vec::new();
    for of in SETTINGS.get().into_iter().flat_map(|s| s.iter()).filter(|s| s.class == class) {
        let follow = |from: u64, steps: &[u64]| steps.iter().try_fold(from, |at, step| read_u64(at.checked_add(*step)?)).filter(|&o| o != 0);
        // A file by name is held while it is read.
        let (held, file) = match of.file {
            File::Named(reference) => {
                let held = param_registry::ParamFile::open(reference);
                let file = held.as_ref().map(|h| h.object());
                (held, file)
            }
            File::Module(steps) => (None, follow(module, steps)),
            File::Static { global, steps } => (None, read_u64(in_main(global)).and_then(|at| follow(at, steps))),
        };
        files.extend(file.map(|f| Loaded::of(f, staged, project, &mut read)));
        drop(held);
    }
    (Shown { module, files }, read)
}

/// What the window has stopped.
static STOPPED: Mutex<BTreeSet<&'static CStr>> = Mutex::new(BTreeSet::new());

/// Has the game's pause manager stop `thing` alone, or lets it go on: a pause type of that name, which the game has none
/// of. Between two frames.
fn stop(thing: &'static CStr, on: bool) {
    let mut stopped = STOPPED.lock().unwrap();
    if stopped.contains(thing) == on {
        return;
    }
    let (Some(mgr), Some(hash)) = (PauseMgr::instance(), PauseMgr::hash(thing)) else { return };
    if !on {
        mgr.release(hash);
        stopped.remove(thing);
    } else if mgr.add_type(hash, &[hash]).and_then(|()| mgr.request(hash)).is_some() {
        stopped.insert(thing);
    }
}

/// The width of the list, until it is dragged.
const LIST_WIDTH: f32 = 260.0;

#[derive(Clone, Debug, Default, PartialEq)]
struct System {
    /// The module itself, which tells apart those of one class.
    module: u64,
    class: usize,
    name: String,
    shown: String,
    icon: String,
    order: Option<i32>,
    color: Option<[f32; 4]>,
}

static SYSTEMS: Mutex<Vec<System>> = Mutex::new(Vec::new());
static READING: AtomicBool = AtomicBool::new(false);

/// A system's icon and order, from what it tells the tools: "Icon=...,Order=880", or an icon alone.
fn meta(text: &str) -> (String, Option<i32>) {
    let (mut icon, mut order) = (String::new(), None);
    for part in text.split(',') {
        match part.split_once('=') {
            Some(("Order", v)) => order = v.parse().ok(),
            Some(("Icon", v)) => icon = v.to_string(),
            _ => icon = part.to_string(),
        }
    }
    (icon, order)
}

fn rgba(color: u32) -> [f32; 4] {
    color.to_be_bytes().map(|c| c as f32 / 255.0)
}

/// # Safety
/// On one of the game's threads.
unsafe fn read(m: Module) -> Option<System> {
    let (icon, order) = meta(&m.meta());
    Some(System { module: m.0, class: m.class()?, name: m.name(), shown: m.shown_name(), icon, order, color: m.color().map(rgba) })
}

/// Reads the list, on the game's thread.
fn read_all() {
    let modules = ModuleSystem::instance().map(|s| s.modules()).unwrap_or_default();
    // SAFETY: the game's own modules, on its thread; they live as long as the game.
    let mut systems: Vec<System> = modules.into_iter().filter_map(|m| unsafe { read(m) }).collect();
    // Those with an order first, the highest at the top; the others, which the game gives none, by name.
    systems.sort_by_cached_key(|s| (std::cmp::Reverse(s.order.unwrap_or(i32::MIN)), s.label().to_lowercase()));
    *SYSTEMS.lock().unwrap() = systems;
    READING.store(false, Ordering::Release);
}

impl System {
    /// Its name as listed: as the tools show it, with an English one beside where that is not.
    fn label(&self) -> String {
        let english = english(self.class);
        let own = if self.shown.is_empty() { &self.name } else { &self.shown };
        let beside = english.or((self.name != *own && !self.name.is_empty()).then_some(self.name.as_str()));
        match (own.is_empty(), beside) {
            (true, None) => format!("(no name, class main+{:#x})", self.class),
            (true, Some(e)) => e.to_string(),
            (false, None) => own.clone(),
            (false, Some(e)) => format!("{e}  ({own})"),
        }
    }
}

/// The window's own state.
pub struct Panel {
    filter: String,
    selected: Option<u64>,
    width: f32,
    /// The selected system's files; what they were read by: the packs known and the documents' changes.
    shown: Option<Shown>,
    read_by: (u64, bool, u64),
    asked: Option<Receiver<(Shown, Vec<(Key, Vec<u8>)>)>>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { filter: String::new(), selected: None, width: LIST_WIDTH, shown: None, read_by: (0, false, 0), asked: None }
    }
}

impl Panel {
    /// Reads the files again: they may be others now.
    pub fn read_again(&mut self) {
        self.read_by = (0, false, 0);
    }

    /// The settings of the system `s`: its parameter files.
    fn settings(&mut self, ui: &Ui, s: &System, docs: &mut Documents, staged: &ModBuilder, project: impl FnOnce() -> Project) {
        if !SETTINGS.get().is_some_and(|all| all.iter().any(|x| x.class == s.class)) {
            return;
        }
        if let Some((shown, read)) = self.asked.as_ref().and_then(|a| a.try_recv().ok()) {
            docs.hold(Holder::Systems, read);
            self.shown = Some(shown);
            self.asked = None;
        }
        let shown = self.shown.as_ref().filter(|f| f.module == s.module);
        // What a field is where a file does not set it changes with the files that one takes values from.
        let changes = shown.map_or(0, |f| f.files.iter().flat_map(|l| &l.files).filter_map(|f| f.revision(docs)).sum());
        let now = (s.module, pack_catalog::complete(), changes);
        if self.asked.is_none() && self.read_by != now && !ui.is_any_item_active() {
            self.read_by = now;
            let (done, answer) = std::sync::mpsc::channel();
            let (module, class, staged, project) = (s.module, s.class, staged.clone(), project());
            crate::profile::game_thread::post(move || drop(done.send(read_files(module, class, &staged, &project))));
            self.asked = Some(answer);
        }
        ui.separator();
        ui.text_disabled("Settings");
        let Some(shown) = shown else { return ui.text_disabled("Reading the files through the game...") };
        for file in &shown.files {
            parameter_files::chain(ui, &file.files, &file.fields, docs);
        }
        for of in COUNTS.get().into_iter().flat_map(|c| c.iter()).filter(|c| c.class == s.class) {
            if ui.collapsing_header(of.label, dear_imgui_rs::TreeNodeFlags::empty()) {
                for (name, n) in (of.read)(s.module) {
                    ui.text_disabled(format!("{name}: {n}"));
                }
            }
        }
    }

    pub fn draw(&mut self, ui: &Ui, docs: &mut Documents, staged: &ModBuilder, project: impl FnOnce() -> Project) {
        let systems = SYSTEMS.lock().unwrap().clone();
        if systems.is_empty() {
            if crate::profile::engines::modulesystem::engine::module::module_system::MODULES_AT.get().is_none() {
                ui.text_disabled("Not known for this game's version.");
            } else if !READING.swap(true, Ordering::AcqRel) {
                crate::profile::game_thread::post(read_all);
            }
            return;
        }
        // The selected system beside the list, or below it where it would have less room than the list.
        let [room, height] = ui.content_region_avail();
        let below = room < 2.0 * self.width;
        let list = if below {
            ui.child_window("##systems_above").size([0.0, height / 2.0]).child_flags(dear_imgui_rs::ChildFlags::RESIZE_Y)
        } else {
            ui.child_window("##systems_list").size([self.width, height])
        };
        list.build(ui, || {
            ui.set_next_item_width(-1.0);
            ui.input_text("##systems_filter", &mut self.filter).hint("Filter").build();
            let filter = self.filter.to_lowercase();
            for s in &systems {
                let label = s.label();
                if !filter.is_empty() && !label.to_lowercase().contains(&filter) {
                    continue;
                }
                if !tool_icon::draw(ui, &s.icon) {
                    super::ui::widgets::swatch(ui, s.color.unwrap_or([0.75, 0.75, 0.75, 1.0]));
                }
                if ui.selectable_config(format!("{label}##system{:x}", s.module)).selected(self.selected == Some(s.module)).build() {
                    self.selected = Some(s.module);
                }
            }
        });
        if !below {
            cards::splitter(ui, &mut self.width, height);
        }
        ui.child_window("##systems_one").size([0.0, 0.0]).build(ui, || {
            let Some(s) = systems.iter().find(|s| Some(s.module) == self.selected) else {
                ui.text_disabled("Select a system.");
                return;
            };
            ui.text(s.label());
            ui.separator();
            for (what, value) in [
                ("Name", s.name.clone()),
                ("Shown as", s.shown.clone()),
                ("Order", s.order.map_or(String::new(), |o| o.to_string())),
                ("Icon", s.icon.clone()),
            ] {
                if !value.is_empty() {
                    ui.text_disabled(what);
                    ui.same_line_with_pos(90.0);
                    ui.text(value);
                }
            }
            if let Some(thing) = STOPS.get().and_then(|t| t.iter().find(|t| t.0 == s.class)).map(|t| t.1) {
                ui.separator();
                let mut on = STOPPED.lock().unwrap().contains(thing);
                if ui.checkbox("Stop this system", &mut on) {
                    crate::profile::game_thread::post_between_frames(move || stop(thing, on));
                }
                if ui.is_item_hovered() {
                    let mut text = format!("The game's own pause of {}.", thing.to_string_lossy());
                    let with = |o: &&System| o.class != s.class && STOPS.get().is_some_and(|t| t.contains(&(o.class, thing)));
                    for other in systems.iter().filter(with) {
                        text += &format!("\nIt stops {} too.", other.label());
                    }
                    ui.tooltip_text(text);
                }
            }
            let module = Module(s.module);
            if let Some(mut on) = module.draws() {
                ui.separator();
                if ui.checkbox("Draw debug view", &mut on) {
                    module.set_draws(on);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text("The game's own debug drawing of this system, in the world.");
                }
            }
            self.settings(ui, s, docs, staged, project);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_forms() {
        assert_eq!(meta("Icon=EFFECT,Order=890"), ("EFFECT".to_string(), Some(890)));
        assert_eq!(meta("UI.png"), ("UI.png".to_string(), None));
        assert_eq!(meta(""), (String::new(), None));
    }

    #[test]
    fn colors_are_red_first() {
        assert_eq!(rgba(0xff00_00ff), [1.0, 0.0, 0.0, 1.0]);
    }
}
