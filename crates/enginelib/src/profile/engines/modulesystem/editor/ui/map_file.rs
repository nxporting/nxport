// The Outliner's Banc tab: the entries of a map file, loaded or not. One chosen is selected as in the world, in the document.

use super::*;

/// The map file shown (a RomFS path), and its entries' names as of a version of the document.
#[derive(Default)]
pub(super) struct Shown {
    file: String,
    rows: Vec<(u64, String)>,
    version: Option<u64>,
}

pub(super) fn map_file(ui: &Ui, st: &mut State) {
    ui.input_text("Banc", &mut st.path).build();
    if ui.button("Load") {
        st.load();
    }
    if st.banc.file.is_empty() {
        return;
    }
    if st.banc.version != Some(st.document.version()) {
        st.banc.version = Some(st.document.version());
        st.banc.rows = st.document.entries(&st.banc.file);
    }
    ui.same_line();
    match st.document.map_file(&st.banc.file) {
        Ok(_) => ui.text_disabled(format!("{} actors", st.banc.rows.len())),
        Err(why) => ui.text_disabled(why),
    }
    ui.separator();
    ui.input_text("Filter", &mut st.filter).hint("name…").build();
    let needle = st.filter.to_ascii_lowercase();
    let selected = st.document.selected().map(|(hash, _)| hash);
    let mut picked = None;
    let rows: Vec<&(u64, String)> = st.banc.rows.iter().filter(|(_, name)| needle.is_empty() || name.to_ascii_lowercase().contains(&needle)).collect();
    let clipper = ListClipper::new(rows.len()).begin(ui);
    for row in clipper.iter() {
        let (hash, name) = rows[row];
        if ui.selectable_config(format!("{name}##{hash}")).selected(selected == Some(*hash)).build() {
            picked = Some(*hash);
        }
    }
    if let Some(hash) = picked {
        st.insp_sel = st.document.select_in_file(&st.banc.file, hash, &Project::current(&st.mod_name));
        show_details(st, Details::Selection);
    }
}

impl State {
    /// Shows the map file at the path typed; the game reads it.
    pub(super) fn load(&mut self) {
        let path = mod_writer::game_path(&self.path);
        let file = path.strip_suffix(".zs").unwrap_or(path).to_string();
        self.document.open(&file, &Project::current(&self.mod_name));
        self.banc = Shown { file, ..Default::default() };
    }
}
