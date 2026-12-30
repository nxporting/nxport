// The Add actor window: every actor type of the game's actor table, searched by name, as a grid of cards with the game's
// icon for each where the UI has one, beside a list of the game's own categories. Dragging one over the Game window shows where it would go (where the game's ray cast from the cursor
// through the view meets the world); letting go adds an entry of it there, in the Dynamic map file of the area, and selects
// it. The button places it where the ray through the centre of the view meets the world.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use crate::profile::engines::modulesystem::engine::actor::actor_types::Type;
use crate::host::ui::cards;
use super::document::Document;
use crate::profile::libs::sead::gfx::camera::View;
use crate::profile::engines::modulesystem::engine::banc::banc_module::PlacedFile;
use crate::profile::libs::sead::math::transform::Transform;
use crate::horizon::fs::mod_writer::Project;
use crate::host::workspace::Game;
use crate::host::workspace::DRAG_PAYLOAD;
use dear_imgui_rs::Ui;

pub struct Panel {
    filter: String,
    selected: Option<String>,
    /// The type being placed, and the place and map file the game is looking for.
    asked: Option<(String, Receiver<Result<([f32; 3], PlacedFile), String>>)>,
    message: String,
    /// The type being dragged.
    dragging: Option<String>,
    /// The group shown ("" every type).
    group: String,
    /// Side of a card (the smallest makes a list), and the width of the group list.
    icon: f32,
    side: f32,
}

impl Default for Panel {
    fn default() -> Self {
        Panel {
            filter: String::new(),
            selected: None,
            asked: None,
            message: String::new(),
            dragging: None,
            group: String::new(),
            icon: cards::DEFAULT_ICON,
            side: 150.0,
        }
    }
}

/// The marker's colour (Blender's gizmo orange-yellow).
const GHOST: [f32; 3] = [1.0, 0.7, 0.2];

impl Panel {
    pub fn draw(&mut self, ui: &Ui, document: &mut Document, project: &Project, game: &Game) {
        self.take_answer(document, project);
        let Some(types) = crate::profile::engines::modulesystem::engine::actor::actor_types::get() else {
            ui.text_disabled("Reading the actor table...");
            return;
        };
        ui.set_next_item_width(-70.0);
        ui.input_text("##palette_filter", &mut self.filter).hint("Search").build();
        ui.same_line();
        cards::size_popup(ui, &mut self.icon);
        let needle = self.filter.to_lowercase();
        let matching: Vec<&Type> = types.iter().filter(|t| needle.is_empty() || t.name.to_lowercase().contains(&needle)).collect();
        // Groups in name order with what matches in each.
        let mut groups: BTreeMap<&str, usize> = BTreeMap::new();
        for t in &matching {
            *groups.entry(&t.group).or_default() += 1;
        }
        if !self.group.is_empty() && !groups.contains_key(self.group.as_str()) {
            self.group.clear();
        }
        let shown: Vec<&str> = matching.iter().filter(|t| self.group.is_empty() || t.group == self.group).map(|t| t.name.as_str()).collect();
        let footer = ui.frame_height_with_spacing() * 2.0;
        let height = ui.content_region_avail()[1] - footer;
        let side = self.side;
        ui.child_window("##palette_groups").size([side, height]).build(ui, || {
            let row = |ui: &Ui, label: &str, count: usize, on: bool| {
                let picked = ui.selectable_config(format!("{label}##group_{label}")).selected(on).build();
                let text = count.to_string();
                let w = ui.calc_text_size(&text)[0];
                let min = ui.item_rect_min();
                let max = ui.item_rect_max();
                ui.get_window_draw_list().add_text([max[0] - w - 6.0, min[1]], [0.62, 0.62, 0.64, 1.0], text);
                picked
            };
            if row(ui, "All", matching.len(), self.group.is_empty()) {
                self.group.clear();
            }
            for (group, count) in &groups {
                if row(ui, group, *count, self.group == *group) {
                    self.group = group.to_string();
                }
            }
        });
        cards::splitter(ui, &mut self.side, height);
        let mut place = None;
        let mut dropped = None;
        ui.child_window("##palette_grid").size([0.0, height]).build(ui, || {
            let chosen = self.selected.clone();
            let mut dragging = None;
            let click = cards::grid(
                ui,
                shown.len(),
                self.icon,
                &|i| chosen.as_deref() == Some(shown[i]),
                &mut |ui, i, card| {
                    let name = shown[i];
                    match crate::profile::engines::modulesystem::engine::actor::actor_icon::get(name) {
                        Some(icon) => {
                            let min = card.min;
                            let at = [min[0] + (card.size[0] - card.icon) / 2.0, min[1]];
                            let at = if card.list { min } else { at };
                            ui.get_window_draw_list().add_image(icon, at, [at[0] + card.icon, at[1] + card.icon], [0.0, 0.0], [1.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
                        }
                        None => blank(ui, card, name),
                    }
                    cards::name(ui, card, name, [0.92, 0.92, 0.92, 1.0]);
                },
                &mut |ui, i| {
                    if let Some(tip) = ui.drag_drop_source_config(DRAG_PAYLOAD).begin() {
                        dragging = Some(shown[i].to_string());
                        ui.text(shown[i]);
                        tip.end();
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text(shown[i]);
                    }
                },
            );
            if dragging.is_some() {
                self.dragging = dragging;
            }
            if let Some(click) = click {
                self.selected = Some(shown[click.index].to_string());
                if click.double {
                    place = self.selected.clone();
                }
            }
        });
        if game.dropped {
            dropped = self.dragging.take();
        }
        if !ui.is_mouse_down(dear_imgui_rs::MouseButton::Left) {
            self.dragging = None;
            crate::profile::engines::modulesystem::engine::physics::world_ray::forget_probe();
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
        let view = super::main_view::view()?;
        let mouse = ui.io().mouse_pos();
        Some((view, crate::profile::engines::modulesystem::engine::physics::world_ray::through_point(&view, [mouse[0] - x, mouse[1] - y], [w, h])))
    }

    /// Marks where the dragged type would go: the world point under the cursor, asked of the game every frame.
    fn ghost(&self, ui: &Ui, game: &Game, name: &str) {
        let Some((view, way)) = self.ray_under_cursor(ui, game) else { return };
        crate::profile::engines::modulesystem::engine::physics::world_ray::probe(view, way);
        let Some(hit) = crate::profile::engines::modulesystem::engine::physics::world_ray::probed() else { return };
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
        crate::profile::game_thread::post_between_frames(move || {
            let answer = (|| {
                let (view, way) = ray.or_else(|| super::main_view::view().map(|v| (v, v.ahead()))).ok_or("The camera's view is not known yet.")?;
                let at = crate::profile::engines::modulesystem::engine::physics::world_ray::along(&view, way)?.point;
                Ok((at, crate::profile::engines::modulesystem::engine::banc::banc_module::map_file_near(at)?))
            })();
            let _ = reply.send(answer);
        });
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

/// The picture of a type the UI has no icon for: a dark tile with the first letters of its name.
fn blank(ui: &Ui, card: &cards::Card, name: &str) {
    let draw = ui.get_window_draw_list();
    let at = if card.list { card.min } else { [card.min[0] + (card.size[0] - card.icon) / 2.0, card.min[1]] };
    let end = [at[0] + card.icon, at[1] + card.icon];
    draw.add_rect(at, end, [0.24, 0.25, 0.28, 1.0]).filled(true).rounding(4.0).build();
    if card.icon >= 40.0 {
        let initials: String = name.chars().filter(|c| c.is_uppercase() || c.is_ascii_digit()).take(2).collect();
        let w = ui.calc_text_size(&initials)[0];
        draw.add_text([at[0] + (card.icon - w) / 2.0, at[1] + (card.icon - ui.text_line_height()) / 2.0], [0.7, 0.72, 0.78, 1.0], initials);
    }
}
