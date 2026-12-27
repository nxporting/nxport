// The Systems window: the game's systems (the modules of its ModuleSystem), each by the name, the colour and the order it
// gives the developers' tools itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use super::browse;
use crate::profile::engines::modulesystem::engine::module::module_system::{Module, ModuleSystem};
use crate::profile::given::Given;

/// English names of systems and components whose own are not, by class (main + the place of its method table).
pub static ENGLISH: Given<&'static [(usize, &'static str)]> = Given::new();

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
    // Those with an order first, the highest at the top; the others stay as the game runs them.
    systems.sort_by_key(|s| std::cmp::Reverse(s.order.unwrap_or(i32::MIN)));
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
        let height = ui.content_region_avail()[1];
        ui.child_window("##systems_list").size([self.width, height]).build(ui, || {
            ui.set_next_item_width(-1.0);
            ui.input_text("##systems_filter", &mut self.filter).hint("Filter").build();
            let filter = self.filter.to_lowercase();
            for s in &systems {
                let label = s.label();
                if !filter.is_empty() && !label.to_lowercase().contains(&filter) {
                    continue;
                }
                super::ui::swatch(ui, s.color.unwrap_or([0.75, 0.75, 0.75, 1.0]));
                if ui.selectable_config(format!("{label}##system{:x}", s.module)).selected(self.selected == Some(s.module)).build() {
                    self.selected = Some(s.module);
                }
            }
        });
        browse::splitter(ui, &mut self.width, height);
        ui.child_window("##systems_one").size([0.0, height]).build(ui, || {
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
