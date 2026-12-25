// The New actor window: every actor type of the game's actor table, searched by name; placing one adds an entry of it in
// front of the camera, in the Dynamic map file loaded nearest there, and selects it.

use std::sync::mpsc::{channel, Receiver, TryRecvError};

use super::document::Document;
use super::objects::{MapEntry, Transform};
use crate::horizon::fs::mod_writer::Project;
use dear_imgui_rs::{ListClipper, Ui};

/// How far ahead of the camera an entry is placed (metres).
const AHEAD: f32 = 8.0;

#[derive(Default)]
pub struct Panel {
    filter: String,
    selected: Option<String>,
    /// The type being placed, where, and the map file the game is looking for.
    asked: Option<(String, Transform, Receiver<Result<MapEntry, String>>)>,
    message: String,
}

impl Panel {
    pub fn draw(&mut self, ui: &Ui, document: &mut Document, project: &Project) {
        self.take_answer(document, project);
        let Some(types) = super::actor_types::get() else {
            ui.text_disabled("Reading the actor table...");
            return;
        };
        ui.set_next_item_width(-1.0);
        ui.input_text("##palette_filter", &mut self.filter).hint("search actor types").build();
        let needle = self.filter.to_lowercase();
        let shown: Vec<&String> = types.iter().filter(|t| needle.is_empty() || t.to_lowercase().contains(&needle)).collect();
        let footer = ui.frame_height_with_spacing() * 2.0;
        let mut place = None;
        ui.child_window("##palette_list").size([0.0, -footer]).build(ui, || {
            let clipper = ListClipper::new(shown.len()).items_height(ui.text_line_height_with_spacing()).begin(ui);
            for i in clipper.iter() {
                let name = shown[i];
                let on = self.selected.as_ref() == Some(name);
                if ui.selectable_config(format!("{name}##palette{i}")).selected(on).build() {
                    self.selected = Some(name.clone());
                }
                if ui.is_item_hovered() && ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) {
                    place = Some(name.clone());
                }
            }
        });
        ui.text_disabled(format!("{} of {} types", shown.len(), types.len()));
        let busy = self.asked.is_some();
        if ui.button("Place in front of the camera") {
            place = self.selected.clone();
        }
        if !self.message.is_empty() {
            ui.same_line();
            ui.text_wrapped(&self.message);
        }
        if let Some(name) = place.filter(|_| !busy) {
            self.place(name);
        }
    }

    /// Asks the game for the map file of the place in front of the camera.
    fn place(&mut self, name: String) {
        let Some(view) = super::with(|b| b.view()).flatten() else {
            self.message = "The camera's view is not known yet.".to_string();
            return;
        };
        let ahead = view.ahead();
        let position = [0, 1, 2].map(|k| view.eye[k] + ahead[k] * AHEAD);
        let at = Transform { position, rotation: [0.0; 3], scale: [1.0; 3] };
        let (reply, answer) = channel();
        if super::with(|b| b.map_file_near(position, reply)).is_none() {
            self.message = "The game has no map editor.".to_string();
            return;
        }
        self.message.clear();
        self.asked = Some((name, at, answer));
    }

    fn take_answer(&mut self, document: &mut Document, project: &Project) {
        let Some((name, at, answer)) = &self.asked else { return };
        match answer.try_recv() {
            Ok(Ok(file)) => {
                self.message = match document.new_actor(name, *at, file, project) {
                    Some(_) => format!("Added {name}."),
                    None => format!("Could not add {name}."),
                };
            }
            Ok(Err(e)) => self.message = e,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => self.message = "The game did not answer.".to_string(),
        }
        self.asked = None;
    }
}
