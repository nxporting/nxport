// The model of the selected actor in the Selected window: its units' bones as a tree (a selected bone is drawn, and posed
// by its local rotation and place), and their materials with the parameters' values.

use dear_imgui_rs::Ui;

use super::model_view::{self, Bone, Unit};

/// The model section for a live actor.
pub fn section(ui: &Ui, actor: u64) {
    model_view::want(actor);
    let Some(model) = model_view::model(actor).filter(|m| !m.units.is_empty()) else { return };
    ui.separator();
    ui.text("Model");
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
                materials(ui, actor, unit);
            }
        }
    }
}

fn bone_tree(ui: &Ui, actor: u64, unit: &Unit, bone: usize) {
    let b = &unit.bones[bone];
    let children: Vec<usize> = unit.bones.iter().enumerate().filter(|(_, c)| c.parent == Some(bone)).map(|(i, _)| i).collect();
    let selected = model_view::selected() == Some((unit.unit, bone));
    let posed = model_view::posed(actor).contains(&(unit.unit, bone));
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
    let mut translation = [b.local[3], b.local[7], b.local[11]];
    let mut degrees = model_view::euler(&b.local).map(f32::to_degrees);
    let mut changed = ui.drag_config("Local place").speed(0.005).build_array(ui, &mut translation);
    changed |= ui.drag_config("Local rotate").speed(0.5).build_array(ui, &mut degrees);
    if changed {
        model_view::pose(actor, unit, bone, model_view::from_euler(degrees.map(f32::to_radians), translation), b.scale);
    }
    if model_view::posed(actor).contains(&(unit, bone)) && ui.button("Release") {
        model_view::unpose(actor, unit, bone);
    }
    let w = &b.world;
    ui.text_disabled(format!("World  {:.2}, {:.2}, {:.2}", w[3], w[7], w[11]));
}

fn materials(ui: &Ui, actor: u64, unit: &Unit) {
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
                    model_view::set_param(actor, unit.unit, m as u64, p as u64, param.floats, value);
                }
            }
        }
    }
}
