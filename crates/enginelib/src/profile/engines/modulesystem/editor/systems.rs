// The Systems window: the game's systems (the modules of its ModuleSystem), each by the name, the colour and the order it
// gives the developers' tools itself.

use std::collections::BTreeSet;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use super::browse;
use crate::profile::engines::modulesystem::engine::module::module_system::{Module, ModuleSystem};
use crate::profile::engines::modulesystem::engine::system::pause_mgr::PauseMgr;
use crate::guest::memory::{read_f32, read_u32, read_u64, read_u8, write_f32, write_u32, write_u8};
use crate::profile::given::{in_main, Given};

/// English names of systems and components whose own are not, by class (main + the place of its method table).
pub static ENGLISH: Given<&'static [(usize, &'static str)]> = Given::new();

/// What a pause has to stop (a name of the game's PauseConfig) for a system to stand still, by the system's class; those
/// of the systems that something of their own stops.
pub static STOPS: Given<&'static [(usize, &'static CStr)]> = Given::new();

/// How a setting is stored.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    F32,
    S32,
    Bool,
    /// Four f32 in a row (red, green, blue, alpha).
    Color,
    /// Three f32 in a row (x, y, z).
    Vec3,
}

/// One number of an object: the game's name for it (a string at main + `name`) and its place in the object.
pub struct Field {
    pub name: usize,
    pub at: u64,
    pub kind: Kind,
    /// The byte (in the object) that tells the game the object has its own value, not its parent's; set when a value is changed.
    pub set: Option<u64>,
}

/// A list the object keeps, each record with its own numbers. `live` are numbers the game only counts there (shown, not
/// changed), by our own label.
pub struct Table {
    /// The game's name for the list (a string at main + `title`), if it has one the window shows.
    pub title: Option<usize>,
    /// Where the list is in the object; the count (u32) and the record array (pointer) are at `count` and `array` from there.
    pub at: u64,
    pub count: u64,
    pub array: u64,
    /// Records lie one after the other `stride` apart, or the array holds a pointer to each record.
    pub stride: u64,
    pub indirect: bool,
    /// A record's name (a pointer at `label`), else our own `row` and its number.
    pub label: Option<u64>,
    pub row: &'static str,
    pub fields: &'static [Field],
    pub live: &'static [(&'static str, u64)],
}

/// An object inside the system's object, with numbers of its own (pointed to from `at`, or lying there).
pub struct Part {
    pub title: usize,
    pub at: u64,
    pub pointer: bool,
    pub fields: &'static [Field],
}

/// Where a system's object is: the pointer reached by following `steps` (the pointer at each offset from the one before),
/// from the system's module or from the static at main + `global`.
pub enum Object {
    Module(&'static [u64]),
    Static { global: usize, steps: &'static [u64] },
}

impl Object {
    fn find(&self, module: u64) -> Option<u64> {
        let (mut at, steps) = match self {
            Object::Module(steps) => (module, *steps),
            Object::Static { global, steps } => (read_u64(in_main(*global))?, *steps),
        };
        for step in steps {
            at = read_u64(at.checked_add(*step)?)?;
        }
        Some(at).filter(|&o| o != 0)
    }
}

/// A system's own settings: numbers its object (at `object` in the module) took from its parameter file and goes by.
pub struct Settings {
    pub class: usize,
    pub object: Object,
    pub fields: &'static [Field],
    pub parts: &'static [Part],
    pub tables: &'static [Table],
}

pub static SETTINGS: Given<&'static [Settings]> = Given::new();

fn edit(ui: &Ui, field: &Field, base: u64, id: &str) {
    let Some(name) = crate::guest::memory::read_cstr(in_main(field.name), 64) else { return };
    edit_named(ui, field, base, id, &name);
}

fn edit_named(ui: &Ui, field: &Field, base: u64, id: &str, name: &str) {
    let at = base + field.at;
    let label = format!("{name}##{id}");
    match field.kind {
        Kind::F32 => {
            if let Some(mut v) = read_f32(at) {
                if ui.drag_float(&label, &mut v) && v.is_finite() {
                    let set = field.set.map(|f| base + f);
                    crate::profile::game_thread::post(move || {
                        write_f32(at, v);
                        if let Some(set) = set {
                            write_u8(set, 1);
                        }
                    });
                }
            }
        }
        Kind::S32 => {
            if let Some(v) = read_u32(at) {
                let mut v = v as i32;
                if ui.drag_int(&label, &mut v) {
                    let set = field.set.map(|f| base + f);
                    crate::profile::game_thread::post(move || {
                        write_u32(at, v as u32);
                        if let Some(set) = set {
                            write_u8(set, 1);
                        }
                    });
                }
            }
        }
        Kind::Color => {
            let c: Option<Vec<f32>> = (0..4).map(|i| read_f32(at + i * 4)).collect();
            if let Some(c) = c {
                let mut v = [c[0], c[1], c[2], c[3]];
                if ui.color_edit4(&label, &mut v) && v.iter().all(|x| x.is_finite()) {
                    let set = field.set.map(|f| base + f);
                    crate::profile::game_thread::post(move || {
                        for (i, x) in v.iter().enumerate() {
                            write_f32(at + i as u64 * 4, *x);
                        }
                        if let Some(set) = set {
                            write_u8(set, 1);
                        }
                    });
                }
            }
        }
        Kind::Vec3 => {
            let c: Option<Vec<f32>> = (0..3).map(|i| read_f32(at + i * 4)).collect();
            if let Some(c) = c {
                let mut v = [c[0], c[1], c[2]];
                if ui.drag_float3(&label, &mut v) && v.iter().all(|x| x.is_finite()) {
                    let set = field.set.map(|f| base + f);
                    crate::profile::game_thread::post(move || {
                        for (i, x) in v.iter().enumerate() {
                            write_f32(at + i as u64 * 4, *x);
                        }
                        if let Some(set) = set {
                            write_u8(set, 1);
                        }
                    });
                }
            }
        }
        Kind::Bool => {
            if let Some(v) = read_u8(at) {
                let mut on = v != 0;
                if ui.checkbox(&label, &mut on) {
                    crate::profile::game_thread::post(move || {
                        write_u8(at, on as u8);
                    });
                }
            }
        }
    }
}

/// The settings of the system `s`, to change while the game runs.
fn settings(ui: &Ui, s: &System) {
    let Some(all) = SETTINGS.get() else { return };
    let mut first = true;
    for (n, of) in all.iter().filter(|x| x.class == s.class).enumerate() {
        let Some(object) = of.object.find(s.module) else { continue };
        if first {
            ui.separator();
            ui.text_disabled("Settings (until the game is closed)");
            first = false;
        }
        settings_of(ui, of, object, n);
    }
}

fn settings_of(ui: &Ui, of: &Settings, object: u64, n: usize) {
    for field in of.fields {
        edit(ui, field, object, &format!("f{n}"));
    }
    for (p, part) in of.parts.iter().enumerate() {
        let base = if part.pointer { read_u64(object + part.at).filter(|&b| b != 0) } else { Some(object + part.at) };
        let (Some(base), Some(title)) = (base, crate::guest::memory::read_cstr(in_main(part.title), 64)) else { continue };
        if ui.collapsing_header(format!("{title}##s{n}p{p}"), dear_imgui_rs::TreeNodeFlags::empty()) {
            for field in part.fields {
                edit(ui, field, base, &format!("s{n}p{p}"));
            }
        }
    }
    for (t, table) in of.tables.iter().enumerate() {
        let list = object + table.at;
        let (Some(count), Some(array)) = (read_u32(list + table.count), read_u64(list + table.array)) else { continue };
        if array == 0 {
            continue;
        }
        let title = table.title.and_then(|t| crate::guest::memory::read_cstr(in_main(t), 64));
        if let Some(title) = &title {
            ui.text_disabled(title);
        }
        for i in 0..count as u64 {
            let record = if table.indirect {
                match read_u64(array + i * 8).filter(|&r| r != 0) {
                    Some(r) => r,
                    None => continue,
                }
            } else {
                array + i * table.stride
            };
            let name = table
                .label
                .and_then(|l| read_u64(record + l))
                .and_then(|p| crate::guest::memory::read_cstr(p, 96))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("{} {}", table.row, i + 1));
            let id = format!("s{n}t{t}r{i}");
            if let [only] = table.fields {
                if only.kind == Kind::Color {
                    let one = Field { name: only.name, at: only.at, kind: only.kind, set: only.set };
                    edit_named(ui, &one, record, &id, &name);
                    continue;
                }
            }
            if ui.collapsing_header(format!("{name}##{id}"), dear_imgui_rs::TreeNodeFlags::empty()) {
                for field in table.fields {
                    edit(ui, field, record, &id);
                }
                for &(label, at) in table.live {
                    if let Some(v) = read_u32(record + at) {
                        ui.text_disabled(format!("{label}: {v}"));
                    }
                }
            }
        }
    }
}

/// What the window has stopped.
static STOPPED: Mutex<BTreeSet<&'static CStr>> = Mutex::new(BTreeSet::new());

/// Has the game's pause manager stop `thing` alone, or lets it go on: a pause type of that name, which the game has none
/// of. On the game's main thread.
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

/// The English name of the class `class`, where its own is not.
pub fn english(class: usize) -> Option<&'static str> {
    ENGLISH.get()?.iter().find(|e| e.0 == class).map(|e| e.1)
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
}

impl Default for Panel {
    fn default() -> Self {
        Self { filter: String::new(), selected: None, width: LIST_WIDTH }
    }
}

impl Panel {
    pub fn draw(&mut self, ui: &Ui) {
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
                if !super::tool_icon::draw(ui, &s.icon) {
                    super::ui::widgets::swatch(ui, s.color.unwrap_or([0.75, 0.75, 0.75, 1.0]));
                }
                if ui.selectable_config(format!("{label}##system{:x}", s.module)).selected(self.selected == Some(s.module)).build() {
                    self.selected = Some(s.module);
                }
            }
        });
        if !below {
            browse::splitter(ui, &mut self.width, height);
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
                    crate::profile::game_thread::post(move || stop(thing, on));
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
            settings(ui, s);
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
