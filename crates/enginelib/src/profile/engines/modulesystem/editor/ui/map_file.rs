// A map file edited as a whole: its entries in the Outliner's Banc tab, and the chosen one's fields in Details.

use super::*;

pub(super) fn map_file(ui: &Ui, st: &mut State) {
    ui.input_text("Banc", &mut st.path).build();
    if ui.button("Load") {
        st.load();
    }
    ui.same_line();
    if st.doc.is_some() {
        ui.text_disabled(format!("{} actors", st.actors.len()));
    }
    ui.separator();
    ui.input_text("Filter", &mut st.filter).hint("name…").build();
    let needle = st.filter.to_ascii_lowercase();
    for (i, name) in st.actors.iter().enumerate() {
        if !needle.is_empty() && !name.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        if ui.selectable_config(format!("{name}##{i}")).selected(st.selected == Some(i)).build() {
            st.selected = Some(i);
            st.details = Details::Entry;
            crate::host::workspace::open("ed_selected");
        }
    }
}

pub(super) fn properties(ui: &Ui, st: &mut State) {
    let Some(sel) = st.selected else {
        ui.text_disabled("Select an entry in the Outliner's Banc tab.");
        return;
    };
    if st.loaded_sel != Some(sel) {
        st.read_srt(sel);
    }
    let name = st.actors.get(sel).cloned().unwrap_or_default();
    ui.text(name);
    ui.separator();
    // One item width for every field so Translate/Rotate/Scale and the Dynamic params share a column; a negative
    // width reserves label space on the right and tracks the panel width.
    let _iw = ui.push_item_width(-160.0);
    let mut changed = false;
    changed |= vec3(ui, "Translate", &mut st.srt[0]);
    changed |= vec3(ui, "Rotate", &mut st.srt[1]);
    changed |= vec3(ui, "Scale", &mut st.srt[2]);
    if changed {
        st.write_srt(sel);
    }
    // Identity (read-only).
    if let Some(actor) = st.actor_ref(sel) {
        if let Some(h) = actor.get("Hash").and_then(Byml::as_u64) {
            ui.text_disabled(format!("Hash {h:#018x}"));
        }
        if let Some(h) = actor.get("SRTHash").and_then(Byml::as_u64) {
            ui.same_line();
            ui.text_disabled(format!("SRTHash {h:#010x}"));
        }
    }
    // Per-instance parameters (Dynamic), each editable by its type, dictionaries and lists as branches.
    let params = st.dynamic_params(sel);
    if !params.is_empty() {
        ui.separator();
        ui.text_disabled(format!("Dynamic ({})", params.len()));
        for (key, val) in &params {
            if let Some(new) = field_widget(ui, key, val) {
                st.set_dynamic(sel, key, new);
            }
        }
    }
}

impl State {
    pub(super) fn load(&mut self) {
        self.read_map(self.path.clone());
    }

    /// Has the game read the map file `path`, as it is to be saved; what was changed in the one loaded before is staged
    /// first, as it is still to be saved.
    pub(super) fn read_map(&mut self, path: String) {
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let changed = self.doc.clone().filter(|_| self.doc_changed).map(|d| (self.doc_path.clone(), d));
        let (mut out, project) = (self.out.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let opened = (|| {
                if let Some((file, doc)) = &changed {
                    bcett::stage(&mut out, &project, file, doc).map_err(|e| format!("Not loaded: {e}"))?;
                }
                Ok((bcett::open(&out, &project, &path).map_err(|e| format!("load failed: {e}"))?, out))
            })();
            let _ = done.send(Done::Opened(path, opened));
        });
        self.pending = Some(answer);
    }

    pub(super) fn actor_ref(&self, sel: usize) -> Option<&Byml> {
        self.doc.as_ref()?.get("Actors")?.as_array()?.get(sel)
    }

    pub(super) fn vec3_field(&self, sel: usize, key: &str) -> [f32; 3] {
        let get = || -> Option<[f32; 3]> {
            let a = self.doc.as_ref()?.get("Actors")?.as_array()?.get(sel)?.get(key)?.as_array()?;
            Some([a.first()?.as_f32()?, a.get(1)?.as_f32()?, a.get(2)?.as_f32()?])
        };
        get().unwrap_or([0.0; 3])
    }

    pub(super) fn read_srt(&mut self, sel: usize) {
        self.srt = [
            self.vec3_field(sel, "Translate"),
            self.vec3_field(sel, "Rotate"),
            self.vec3_field(sel, "Scale"),
        ];
        self.loaded_sel = Some(sel);
    }

    pub(super) fn write_srt(&mut self, sel: usize) {
        let srt = self.srt;
        let Some(Byml::Dict(root)) = self.doc.as_mut() else { return };
        let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return };
        let Some(Byml::Dict(a)) = actors.get_mut(sel) else { return };
        for (key, v) in [("Translate", srt[0]), ("Rotate", srt[1]), ("Scale", srt[2])] {
            a.insert(key.to_string(), Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]));
        }
        self.doc_changed = true;
    }

    /// The selected actor's Dynamic parameters (key, value), cloned for the UI to edit against. Empty if the actor has
    /// no Dynamic dict. BTreeMap order (sorted by key) matches how they are written back.
    pub(super) fn dynamic_params(&self, sel: usize) -> Vec<(String, Byml)> {
        self.actor_ref(sel)
            .and_then(|a| a.get("Dynamic"))
            .and_then(Byml::as_dict)
            .map(|d| d.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    /// Write one edited Dynamic parameter back into the document (updates an existing key in place).
    pub(super) fn set_dynamic(&mut self, sel: usize, key: &str, value: Byml) {
        let Some(Byml::Dict(root)) = self.doc.as_mut() else { return };
        let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return };
        let Some(Byml::Dict(a)) = actors.get_mut(sel) else { return };
        let Some(Byml::Dict(dynamic)) = a.get_mut("Dynamic") else { return };
        dynamic.insert(key.to_string(), value);
        self.doc_changed = true;
    }
}
