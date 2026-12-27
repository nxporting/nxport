// The New actor window: every actor type of the game's actor table, searched by name, each with the game's icon for it where
// the UI has one, under collapsible headers by the game's own category of each. Dragging one over the Game window shows where it would go (where the game's ray cast from the cursor
// through the view meets the world); letting go adds an entry of it there, in the Dynamic map file of the area, and selects
// it. The button places it where the ray through the centre of the view meets the world.

use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use super::actor_types::Type;
use super::document::Document;
use super::objects::{MapEntry, Transform, View};
use crate::horizon::fs::mod_writer::Project;
use crate::host::workspace::Game;
use crate::host::workspace::DRAG_PAYLOAD;
use dear_imgui_rs::{ListClipper, Ui};

#[derive(Default)]
pub struct Panel {
    filter: String,
    selected: Option<String>,
    /// The type being placed, and the place and map file the game is looking for.
    asked: Option<(String, Receiver<Result<([f32; 3], MapEntry), String>>)>,
    message: String,
    /// The type being dragged.
    dragging: Option<String>,
    /// The groups unfolded (all start folded).
    open: HashSet<String>,
}

/// A line of the list: a group's header, or one of its types.
enum Row<'a> {
    Header(&'a str, usize, bool),
    Type(&'a str),
}

/// The marker's colour (Blender's gizmo orange-yellow).
const GHOST: [f32; 3] = [1.0, 0.7, 0.2];

/// Side of the icon in a row, in points.
const ICON: f32 = 28.0;

impl Panel {
    pub fn draw(&mut self, ui: &Ui, document: &mut Document, project: &Project, game: &Game) {
        self.take_answer(document, project);
        let Some(types) = super::actor_types::get() else {
            ui.text_disabled("Reading the actor table...");
            return;
        };
        ui.set_next_item_width(-1.0);
        ui.input_text("##palette_filter", &mut self.filter).hint("search actor types").build();
        let needle = self.filter.to_lowercase();
        let searching = !needle.is_empty();
        let shown: Vec<&Type> = types.iter().filter(|t| !searching || t.name.to_lowercase().contains(&needle)).collect();
        // Groups in name order, each with its types; a search opens every group that has a match.
        let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for t in &shown {
            groups.entry(&t.group).or_default().push(&t.name);
        }
        let mut rows = Vec::new();
        for (group, names) in &groups {
            let open = searching || self.open.contains(*group);
            rows.push(Row::Header(group, names.len(), open));
            if open {
                rows.extend(names.iter().map(|n| Row::Type(n)));
            }
        }
        let footer = ui.frame_height_with_spacing() * 2.0;
        let mut place = None;
        let mut dropped = None;
        ui.child_window("##palette_list").size([0.0, -footer]).build(ui, || {
            let clipper = ListClipper::new(rows.len()).items_height(ICON + ui.text_line_height_with_spacing() - ui.text_line_height()).begin(ui);
            for i in clipper.iter() {
                let name = match rows[i] {
                    Row::Header(group, count, open) => {
                        let label = format!("{} {group} ({count})##palette_group_{group}", if open { "v" } else { ">" });
                        if ui.selectable_config(label).size([0.0, ICON]).build() && !searching {
                            if !self.open.remove(group) {
                                self.open.insert(group.to_string());
                            }
                        }
                        continue;
                    }
                    Row::Type(name) => name.to_string(),
                };
                let name = &name;
                let on = self.selected.as_ref() == Some(name);
                let at = ui.cursor_screen_pos();
                if ui.selectable_config(format!("##palette{i}")).selected(on).size([0.0, ICON]).build() {
                    self.selected = Some(name.clone());
                }
                if ui.is_item_hovered() && ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) {
                    place = Some(name.clone());
                }
                if let Some(tip) = ui.drag_drop_source_config(DRAG_PAYLOAD).begin() {
                    self.dragging = Some(name.clone());
                    ui.text(name);
                    tip.end();
                }
                let draw = ui.get_window_draw_list();
                if let Some(icon) = super::actor_icon::get(name) {
                    draw.add_image(icon, at, [at[0] + ICON, at[1] + ICON], [0.0, 0.0], [1.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
                }
                let line = ui.text_line_height();
                draw.add_text([at[0] + ICON + 6.0, at[1] + (ICON - line) / 2.0], [0.92, 0.92, 0.92, 1.0], name);
            }
        });
        if game.dropped {
            dropped = self.dragging.take();
        }
        if !ui.is_mouse_down(dear_imgui_rs::MouseButton::Left) {
            self.dragging = None;
            super::world_ray::forget_probe();
        }
        if let Some(name) = self.dragging.clone().filter(|_| game.drag_over) {
            self.ghost(ui, game, &name);
        }
        ui.text_disabled(format!("{} of {} types in {} groups", shown.len(), types.len(), groups.len()));
        let busy = self.asked.is_some();
        if ui.button("Place at the centre of the view") {
            place = self.selected.clone();
        }
        if !self.message.is_empty() {
            ui.same_line();
            ui.text_wrapped(&self.message);
        }
        if let Some(name) = place.filter(|_| !busy) {
            self.place(name, None);
        }
        if let Some(name) = dropped.filter(|_| !busy) {
            let ray = self.ray_under_cursor(ui, game);
            self.place(name, ray);
        }
    }

    /// The view the picture shows and the way from its eye through the cursor.
    fn ray_under_cursor(&self, ui: &Ui, game: &Game) -> Option<(View, [f32; 3])> {
        let [x, y, w, h] = crate::host::workspace::picture_rect(game.area);
        let view = super::with(|b| b.view()).flatten()?;
        let mouse = ui.io().mouse_pos();
        Some((view, super::world_ray::through_point(&view, [mouse[0] - x, mouse[1] - y], [w, h])))
    }

    /// Marks where the dragged type would go: the world point under the cursor, asked of the game every frame.
    fn ghost(&self, ui: &Ui, game: &Game, name: &str) {
        let Some((view, way)) = self.ray_under_cursor(ui, game) else { return };
        super::world_ray::probe(view, way);
        let Some(hit) = super::world_ray::probed() else { return };
        let [x, y, w, h] = crate::host::workspace::picture_rect(game.area);
        let Some(p) = view.project(hit, [w, h]).map(|p| [p[0] + x, p[1] + y]) else { return };
        let draw = ui.get_foreground_draw_list();
        let [r, g, b] = GHOST;
        draw.add_circle(p, 9.0, [r, g, b, 0.9]).thickness(2.0).build();
        draw.add_line(p, [p[0], p[1] - 26.0], [r, g, b, 0.9]).thickness(2.0).build();
        draw.add_circle(p, 3.0, [r, g, b, 0.9]).filled(true).build();
        draw.add_text([p[0] + 12.0, p[1] - 34.0], [1.0, 1.0, 1.0, 0.95], name);
    }

    /// Asks the game where the ray through the centre of the view meets the world, and for the map file of the place.
    fn place(&mut self, name: String, ray: Option<(View, [f32; 3])>) {
        let (reply, answer) = channel();
        if super::with(|b| b.map_file_on_ray(ray, reply)).is_none() {
            self.message = "The game has no map editor.".to_string();
            return;
        }
        self.message.clear();
        self.asked = Some((name, answer));
    }

    fn take_answer(&mut self, document: &mut Document, project: &Project) {
        let Some((name, answer)) = &self.asked else { return };
        match answer.try_recv() {
            Ok(Ok((position, file))) => {
                let at = Transform { position, rotation: [0.0; 3], scale: [1.0; 3] };
                self.message = match document.new_actor(name, at, file, project) {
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
