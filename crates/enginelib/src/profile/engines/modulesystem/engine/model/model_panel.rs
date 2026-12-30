// The model of the selected actor in the Selected window: its units' bones as a tree (a selected bone is drawn, and posed
// by its local rotation and place), and their materials with the parameters' values.

use crate::profile::libs::sead::math::transform::{matrix_of, transform_of};
use dear_imgui_rs::Ui;

use crate::profile::engines::modulesystem::engine::model::model_view::{self, Model};
use crate::profile::engines::modulesystem::engine::model::unit::{self as model_unit, Bone, Unit};
use crate::profile::engines::modulesystem::engine::actor::actor::Actor;

/// The model section for a live actor: its own units, then the gear it wears (the actors its components hold).
pub fn section(ui: &Ui, actor: u64) {
    let gear: Vec<u64> = crate::profile::engines::modulesystem::engine::component::component_view::views(actor).into_iter().flat_map(|v| v.holds).filter(|&g| g != actor).collect();
    model_view::want(actor);
    let own = model_view::model(actor).filter(|m| !m.units.is_empty());
    for &g in &gear {
        model_view::want(g);
    }
    let worn: Vec<(u64, Model)> = gear.iter().filter_map(|&g| Some((g, model_view::model(g).filter(|m| !m.units.is_empty())?))).collect();
    if own.is_none() && worn.is_empty() {
        return;
    }
    ui.separator();
    ui.text("Model");
    if let Some(model) = own {
        units(ui, actor, &model);
    }
    if !worn.is_empty() {
        let _id = ui.push_id("gear");
        if let Some(_node) = ui.tree_node(format!("Gear ({})###gear", worn.len())) {
            for (i, (g, model)) in worn.iter().enumerate() {
                let _id = ui.push_id(i as i32);
                let name = Actor(*g).name().unwrap_or_else(|| format!("{g:#x}"));
                if let Some(_node) = ui.tree_node(format!("{name}###gear_actor")) {
                    units(ui, *g, model);
                }
            }
        }
    }
}

fn units(ui: &Ui, actor: u64, model: &Model) {
    for (k, unit) in model.units.iter().enumerate() {
        let _id = ui.push_id(k as i32);
        if let Some(_node) = ui.tree_node(format!("Unit {k}: {} bones, {} materials###unit", unit.bones.len(), unit.materials.len())) {
            if let Some(_bones) = ui.tree_node("Bones###bones") {
                let roots = unit.bones.iter().enumerate().filter(|(_, b)| b.parent.is_none()).map(|(i, _)| i);
                for root in roots {
                    bone_tree(ui, actor, unit, root);
                }
            }
            if let Some(_materials) = ui.tree_node("Materials###materials") {
                materials(ui, unit);
            }
        }
    }
}

fn bone_tree(ui: &Ui, actor: u64, unit: &Unit, bone: usize) {
    let b = &unit.bones[bone];
    let children: Vec<usize> = unit.bones.iter().enumerate().filter(|(_, c)| c.parent == Some(bone)).map(|(i, _)| i).collect();
    let selected = model_view::selected() == Some((unit.unit, bone));
    let posed = model_unit::posed(actor).contains(&(unit.unit, bone));
    let label = format!("{}{}###b{bone}", b.name, if posed { " *" } else { "" });
    if children.is_empty() {
        if ui.selectable_config(&label).selected(selected).build() {
            model_view::select(Some((unit.unit, bone)));
        }
    } else {
        let node = ui.tree_node_config(&label).open_on_arrow(true).span_avail_width(true).selected(selected).push();
        if ui.is_item_clicked() {
            model_view::select(Some((unit.unit, bone)));
        }
        if node.is_some() {
            for c in children {
                bone_tree(ui, actor, unit, c);
            }
        }
    }
    if selected {
        pose(ui, actor, unit.unit, bone, b);
    }
}

/// The selected bone's local place and rotation.
fn pose(ui: &Ui, actor: u64, unit: u64, bone: usize, b: &Bone) {
    let _width = ui.push_item_width(-90.0);
    // A posed bone shows the values the pose holds, not the animation's.
    let (local, scale) = model_unit::held(actor, unit, bone).unwrap_or((b.local, b.scale));
    let mut place = transform_of(&local);
    let mut degrees = place.rotation.map(f32::to_degrees);
    let mut changed = ui.drag_config("Local translation").speed(0.005).build_array(ui, &mut place.position);
    changed |= ui.drag_config("Local rotation").speed(0.5).build_array(ui, &mut degrees);
    if changed {
        place.rotation = degrees.map(f32::to_radians);
        model_unit::pose(actor, unit, bone, matrix_of(&place), scale);
    }
    if model_unit::posed(actor).contains(&(unit, bone)) && ui.button("Release") {
        model_unit::unpose(actor, unit, bone);
    }
    let w = &b.world;
    ui.text_disabled(format!("World  {:.2}, {:.2}, {:.2}", w[3], w[7], w[11]));
}

fn materials(ui: &Ui, unit: &Unit) {
    for (m, material) in unit.materials.iter().enumerate() {
        if let Some(_node) = ui.tree_node(format!("{}###m{m}", material.name)) {
            for (p, param) in material.params.iter().enumerate() {
                let [a, b, c, d] = param.value;
                if param.floats == 0 {
                    ui.text_disabled(format!("{}  {a:.3}, {b:.3}, {c:.3}, {d:.3}", param.name));
                    continue;
                }
                let _id = ui.push_id(p as i32);
                let mut value = param.value;
                let changed = ui.drag_config(&param.name).speed(0.01).build_array(ui, &mut value[..param.floats]);
                if changed {
                    model_unit::set_param(unit.unit, m as u64, p as u64, param.floats, value);
                }
            }
        }
    }
}
