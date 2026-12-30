// The fields of a BYML value, to be edited.

use dear_imgui_rs::{ColorEditFlags, Ui};

use super::byml::Byml;

/// An editable widget for one value of a document: a branch for a dictionary or a list (other than a vector or a colour),
/// holding a widget for each of its values; returns the field's new value iff the user changed something in it.
pub fn field_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    if numbers(val).is_some() {
        return dynamic_widget(ui, key, val);
    }
    match val {
        Byml::Dict(d) => {
            let _id = ui.push_id(key);
            let _open = ui.tree_node(format!("{key} ({})", d.len()))?;
            let mut out = None;
            for (k, v) in d {
                if let Some(to) = field_widget(ui, k, v) {
                    let mut d = d.clone();
                    d.insert(k.clone(), to);
                    out = Some(Byml::Dict(d));
                }
            }
            out
        }
        Byml::Array(a) => {
            let _id = ui.push_id(key);
            let _open = ui.tree_node(format!("{key} [{}]", a.len()))?;
            let mut out = None;
            for (i, v) in a.iter().enumerate() {
                let _id = ui.push_id(i as i32);
                if let Some(to) = field_widget(ui, &i.to_string(), v) {
                    let mut a = a.to_vec();
                    a[i] = to;
                    out = Some(Byml::Array(a));
                }
            }
            out
        }
        _ => dynamic_widget(ui, key, val),
    }
}

/// The numbers of a vector or a colour, which one widget shows: three floats in a list, or by the names X Y Z or R G B A.
pub fn numbers(val: &Byml) -> Option<Vec<f32>> {
    match val {
        Byml::Array(a) if a.len() == 3 => a.iter().map(Byml::as_f32).collect(),
        Byml::Dict(d) => {
            let names: &[&str] = if d.len() == 3 { &["X", "Y", "Z"] } else { &["R", "G", "B", "A"] };
            (d.len() == names.len()).then(|| names.iter().map(|&n| d.get(n)?.as_f32()).collect())?
        }
        _ => None,
    }
}

/// An editable widget for one value, by its BYML type; returns the new value iff the user changed it. Widget ids are
/// namespaced with `##dyn`, so the visible label stays the key; binary data and null are shown, not edited.
pub fn dynamic_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let id = |k: &str| format!("{k}##dyn");
    match val {
        Byml::Bool(b) => {
            let mut v = *b;
            ui.checkbox(id(key), &mut v).then(|| Byml::Bool(v))
        }
        Byml::F32(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F32(v))
        }
        Byml::F64(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F64(v))
        }
        Byml::I32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I32(v))
        }
        Byml::U32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U32(v))
        }
        Byml::I64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I64(v))
        }
        Byml::U64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U64(v))
        }
        Byml::String(s) => {
            let mut v = s.clone();
            ui.input_text(id(key), &mut v).build().then(|| Byml::String(v))
        }
        // The label is the bare key: a vector's or a colour's name is its own.
        Byml::Array(_) | Byml::Dict(_) if numbers(val).is_some() => {
            let mut v = numbers(val)?;
            let changed = match v.as_mut_slice() {
                [x, y, z] => {
                    let mut to = [*x, *y, *z];
                    let changed = ui.drag_float3(key, &mut to);
                    [*x, *y, *z] = to;
                    changed
                }
                [r, g, b, a] => {
                    let mut to = [*r, *g, *b, *a];
                    let changed = ui.color_edit4_config(key, &mut to).flags(ColorEditFlags::HDR).build();
                    [*r, *g, *b, *a] = to;
                    changed
                }
                _ => false,
            };
            changed.then(|| match val {
                Byml::Dict(d) => {
                    let names: &[&str] = if d.len() == 3 { &["X", "Y", "Z"] } else { &["R", "G", "B", "A"] };
                    Byml::Dict(names.iter().zip(v).map(|(n, v)| (n.to_string(), Byml::F32(v))).collect())
                }
                _ => Byml::Array(v.into_iter().map(Byml::F32).collect()),
            })
        }
        other => {
            ui.bullet_text(format!("{key} = {}", fmt_scalar(other)));
            None
        }
    }
}

/// A short one-line display of a BYML value shown read-only (binary data, null).
fn fmt_scalar(b: &Byml) -> String {
    match b {
        Byml::Null => "null".to_string(),
        Byml::Bool(v) => v.to_string(),
        Byml::I32(v) => v.to_string(),
        Byml::U32(v) => v.to_string(),
        Byml::I64(v) => v.to_string(),
        Byml::U64(v) => format!("{v:#x}"),
        Byml::F32(v) => format!("{v}"),
        Byml::F64(v) => format!("{v}"),
        Byml::String(s) => s.clone(),
        Byml::Binary(b) => format!("<{} bytes>", b.len()),
        Byml::Array(a) => format!("[{} items]", a.len()),
        Byml::Dict(m) => format!("{{{} fields}}", m.len()),
    }
}
