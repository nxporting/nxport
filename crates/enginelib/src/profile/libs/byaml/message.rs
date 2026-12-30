// The fields of a BYML value, to be edited.

use dear_imgui_rs::Ui;

use super::byml::Byml;

/// An editable widget for one value of a document: a branch for a dictionary or a list (other than a 3-float vector),
/// holding a widget for each of its values; returns the field's new value iff the user changed something in it.
pub fn field_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let vector = |a: &[Byml]| a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_)));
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
        Byml::Array(a) if !vector(a) => {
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
        // A 3-float array (an offset / colour / euler triple): a three-number input. It shows the label verbatim, so pass the
        // bare key (collisions with the SRT inputs above would need a Dynamic param literally named Translate/Rotate/Scale).
        Byml::Array(a) if a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_))) => {
            let mut v = [a[0].as_f32()?, a[1].as_f32()?, a[2].as_f32()?];
            ui.drag_float3(key, &mut v)
                .then(|| Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]))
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
