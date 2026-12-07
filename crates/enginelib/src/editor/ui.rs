// The editor's Dear ImGui side: the panels (drawn into the overlay's context on the Presentation Thread), the queued
// input applied to that context, and the game-agnostic modes. See mod.rs for the portable core.

use std::sync::{Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::{Io, Key, MouseButton, Ui};

use super::backend::{self, FieldValue};
use super::bcett;
use super::formats::byml::Byml;
use super::output::ModBuilder;
use super::InputEvent;

/// One editor mode: a way of editing the game. Its ui() draws into the editor window and stages edits into the shared
/// output mod. Game-agnostic modes live here; game-specific ones layer on under profile/<game>/editor.
pub trait Mode: Send {
    fn name(&self) -> &str;
    fn ui(&mut self, ui: &Ui, cx: &mut EditorCx);
}

/// What a mode's ui() is given: the output mod it stages edits into, and a status line it can set.
pub struct EditorCx<'a> {
    pub out: &'a mut ModBuilder,
    pub status: &'a mut String,
}

struct Inner {
    modes: Vec<Box<dyn Mode>>,
    active: usize,
    out: ModBuilder,
    status: String,
    mod_name: String,
}

fn inner() -> &'static Mutex<Inner> {
    static INNER: OnceLock<Mutex<Inner>> = OnceLock::new();
    INNER.get_or_init(|| {
        Mutex::new(Inner {
            modes: default_modes(),
            active: 0,
            out: ModBuilder::default(),
            status: String::new(),
            mod_name: "nxport-editor".to_string(),
        })
    })
}

fn default_modes() -> Vec<Box<dyn Mode>> {
    vec![
        Box::new(Inspector::default()),
        Box::new(BancEdit {
            path: "Banc/MainField/A-1_Static.bcett.byml.zs".to_string(),
            ..Default::default()
        }),
        Box::new(FileOverride::default()),
    ]
}

/// Read a RomFS file's raw bytes (the base game file), by its RomFS-relative path.
fn read_romfs(rel: &str) -> Option<Vec<u8>> {
    std::fs::read(crate::game::romfs().join(rel.trim_start_matches('/'))).ok()
}

/// The game's RESTBL resource path (its version varies by game build), relative to RomFS, if present.
fn find_restbl() -> Option<String> {
    let dir = crate::game::romfs().join("System/Resource");
    for e in std::fs::read_dir(&dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".rsizetable.zs") {
            return Some(format!("System/Resource/{name}"));
        }
    }
    None
}

/// Apply the queued input events to the editor's Dear ImGui io, on the Presentation Thread before the frame begins.
pub fn apply_input(io: &mut Io) {
    for ev in super::drain_input() {
        match ev {
            // MousePos is a 0..1 fraction of the rendered picture; scale by the display size (set to the overlay's
            // render target just before this) so the cursor lands where the panels are drawn, at any window size / scale.
            InputEvent::MousePos(x, y) => {
                let [w, h] = io.display_size();
                io.add_mouse_pos_event([x * w, y * h]);
            }
            InputEvent::MouseButton(b, down) => {
                let btn = match b {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    _ => MouseButton::Middle,
                };
                io.add_mouse_button_event(btn, down);
            }
            InputEvent::MouseWheel(x, y) => io.add_mouse_wheel_event([x, y]),
            InputEvent::Key(code, down) => {
                if let Some(k) = key_for(code) {
                    io.add_key_event(k, down);
                }
            }
            InputEvent::Char(c) => {
                if let Some(c) = char::from_u32(c) {
                    io.add_input_character(c);
                }
            }
            InputEvent::Mods { shift, ctrl, alt, sup } => {
                io.add_key_event(Key::ModShift, shift);
                io.add_key_event(Key::ModCtrl, ctrl);
                io.add_key_event(Key::ModAlt, alt);
                io.add_key_event(Key::ModSuper, sup);
            }
        }
    }
}

/// Draw the editor window. Called from the overlay while the editor has focus.
pub fn render(ui: &Ui, _w: f32, _h: f32) {
    let mut guard = inner().lock().unwrap();
    let st = &mut *guard;

    unsafe {
        imgui::sys::igSetNextWindowPos(
            imgui::sys::ImVec2 { x: 24.0, y: 24.0 },
            imgui::Condition::FirstUseEver as i32,
            imgui::sys::ImVec2 { x: 0.0, y: 0.0 },
        );
        imgui::sys::igSetNextWindowSize(
            imgui::sys::ImVec2 { x: 400.0, y: 480.0 },
            imgui::Condition::FirstUseEver as i32,
        );
    }

    ui.window("Editor##nxport")
        .flags(imgui::WindowFlags::NO_SAVED_SETTINGS)
        .build(|| {
            if st.modes.is_empty() {
                ui.text_disabled("No editor modes available.");
                return;
            }
            if st.active >= st.modes.len() {
                st.active = 0;
            }

            let names: Vec<&str> = st.modes.iter().map(|m| m.name()).collect();
            ui.combo_simple_string("Mode", &mut st.active, &names);
            ui.separator();

            {
                let mut cx = EditorCx { out: &mut st.out, status: &mut st.status };
                st.modes[st.active].ui(ui, &mut cx);
            }

            ui.separator();
            ui.text_disabled(format!("Output mod — {} file(s) staged", st.out.len()));
            for path in st.out.paths() {
                ui.bullet_text(path);
            }
            ui.input_text("Name", &mut st.mod_name).build();
            let can_write = !st.out.is_empty();
            if can_write {
                if ui.button("Write mod") {
                    let name = st.mod_name.clone();
                    st.status = match st.out.write(&name) {
                        Ok(dir) => format!("Wrote {} — loads on the next launch", dir.display()),
                        Err(e) => format!("Write failed: {e}"),
                    };
                }
                ui.same_line();
                if ui.button("Clear staged") {
                    st.out.clear();
                    st.status = "Cleared staged files".to_string();
                }
            } else {
                ui.text_disabled("Stage an edit above to write a mod.");
            }

            if !st.status.is_empty() {
                ui.separator();
                ui.text_wrapped(&st.status);
            }
        });
}

// ---------------------------------------------------------------------------
// Game-agnostic modes
// ---------------------------------------------------------------------------

/// A read-only view of the running game's live editable objects, through the active game's backend (the re-added
/// editor's object tree). Enumeration grows as the backend's object RE lands.
#[derive(Default)]
struct Inspector {
    objects: Vec<backend::EditorObject>,
    selected: usize,
}

impl Mode for Inspector {
    fn name(&self) -> &str {
        "Inspector"
    }

    fn ui(&mut self, ui: &Ui, _cx: &mut EditorCx) {
        if !backend::is_registered() {
            ui.text_disabled("No editor backend is registered for this game yet.");
            return;
        }
        if ui.button("Refresh") {
            self.objects = backend::with(|b| b.objects()).unwrap_or_default();
            self.selected = 0;
        }
        if self.objects.is_empty() {
            let status = backend::with(|b| b.status()).unwrap_or_default();
            ui.text_disabled(if status.is_empty() { "No objects. Press Refresh." } else { status.as_str() });
            return;
        }
        if self.selected >= self.objects.len() {
            self.selected = 0;
        }
        let labels: Vec<String> =
            self.objects.iter().map(|o| format!("{} — {}", o.kind, o.label)).collect();
        ui.combo_simple_string("Object", &mut self.selected, &labels);
        ui.separator();
        let id = self.objects[self.selected].id;
        for f in backend::with(|b| b.fields(id)).unwrap_or_default() {
            match f.value {
                FieldValue::Bool(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Int(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Float(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Vec3(v) => ui.text(format!("{}: [{}, {}, {}]", f.name, v[0], v[1], v[2])),
                FieldValue::Text(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Opaque(v) => ui.text_disabled(format!("{}: {v}", f.name)),
            }
        }
    }
}

/// Edit a stage's placement (bcett) and stage a loadable romfs mod: load a Banc/*.bcett.byml.zs, pick an actor, edit
/// its position, and stage the recompressed bcett + an updated RESTBL into the output mod (then Write mod).
#[derive(Default)]
struct BancEdit {
    path: String,
    doc: Option<Byml>,
    names: Vec<String>,
    selected: usize,
    translate: [f32; 3],
    loaded_sel: Option<usize>,
    status: String,
}

impl BancEdit {
    fn load(&mut self) {
        self.doc = None;
        self.names.clear();
        self.loaded_sel = None;
        let Some(pack) = read_romfs("Pack/ZsDic.pack.zs") else {
            self.status = "Pack/ZsDic.pack.zs not found".to_string();
            return;
        };
        let Some(file) = read_romfs(&self.path) else {
            self.status = format!("not found in RomFS: {}", self.path);
            return;
        };
        match bcett::load(&file, &pack, "bcett.byml.zsdic") {
            Ok(doc) => {
                self.names = doc
                    .get("Actors")
                    .and_then(Byml::as_array)
                    .map(|a| {
                        a.iter()
                            .enumerate()
                            .map(|(i, x)| {
                                x.get("Gyaml")
                                    .and_then(Byml::as_str)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| format!("actor {i}"))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.status = format!("loaded {} actors", self.names.len());
                self.doc = Some(doc);
                self.selected = 0;
                self.read_translate();
            }
            Err(e) => self.status = format!("load failed: {e}"),
        }
    }

    fn actor_translate(&self, i: usize) -> Option<[f32; 3]> {
        let a = self.doc.as_ref()?.get("Actors")?.as_array()?.get(i)?.get("Translate")?.as_array()?;
        Some([a.first()?.as_f32()?, a.get(1)?.as_f32()?, a.get(2)?.as_f32()?])
    }

    fn read_translate(&mut self) {
        self.translate = self.actor_translate(self.selected).unwrap_or([0.0; 3]);
        self.loaded_sel = Some(self.selected);
    }

    fn write_translate(&mut self) {
        let (sel, t) = (self.selected, self.translate);
        if let Some(Byml::Dict(root)) = self.doc.as_mut() {
            if let Some(Byml::Array(actors)) = root.get_mut("Actors") {
                if let Some(Byml::Dict(a)) = actors.get_mut(sel) {
                    a.insert(
                        "Translate".to_string(),
                        Byml::Array(vec![Byml::F32(t[0]), Byml::F32(t[1]), Byml::F32(t[2])]),
                    );
                }
            }
        }
    }

    fn export(&mut self, out: &mut ModBuilder) {
        let Some(doc) = self.doc.as_ref() else { return };
        let Some(pack) = read_romfs("Pack/ZsDic.pack.zs") else {
            self.status = "ZsDic missing".to_string();
            return;
        };
        let Some(restbl_rel) = find_restbl() else {
            self.status = "RESTBL not found".to_string();
            return;
        };
        let Some(restbl_zs) = read_romfs(&restbl_rel) else {
            self.status = "RESTBL read failed".to_string();
            return;
        };
        let resource = self.path.strip_suffix(".zs").unwrap_or(&self.path).to_string();
        match bcett::export_mod(out, doc, &self.path, &resource, &pack, &restbl_rel, &restbl_zs) {
            Ok(()) => self.status = format!("staged {} + RESTBL — press Write mod below", self.path),
            Err(e) => self.status = format!("export failed: {e}"),
        }
    }
}

impl Mode for BancEdit {
    fn name(&self) -> &str {
        "Map (bcett)"
    }

    fn ui(&mut self, ui: &Ui, cx: &mut EditorCx) {
        ui.text_disabled("Edit a stage's placement and stage a romfs mod.");
        ui.input_text("RomFS path", &mut self.path).build();
        if ui.button("Load") {
            self.load();
        }
        if self.doc.is_some() && !self.names.is_empty() {
            ui.separator();
            if self.selected >= self.names.len() {
                self.selected = 0;
            }
            ui.combo_simple_string("Actor", &mut self.selected, &self.names);
            if self.loaded_sel != Some(self.selected) {
                self.read_translate();
            }
            let mut changed = false;
            changed |= ui.input_scalar("X", &mut self.translate[0]).build();
            changed |= ui.input_scalar("Y", &mut self.translate[1]).build();
            changed |= ui.input_scalar("Z", &mut self.translate[2]).build();
            if changed {
                self.write_translate();
            }
            ui.separator();
            if ui.button("Stage mod (bcett + RESTBL)") {
                self.export(cx.out);
            }
        }
        if !self.status.is_empty() {
            ui.separator();
            ui.text_wrapped(&self.status);
        }
    }
}

/// Replace a file the game loads from RomFS with one from disk: a general drop-in file override, and the smallest
/// end-to-end proof of the editor-to-mod round trip.
#[derive(Default)]
struct FileOverride {
    target: String,
    source: String,
}

impl Mode for FileOverride {
    fn name(&self) -> &str {
        "File Override"
    }

    fn ui(&mut self, ui: &Ui, cx: &mut EditorCx) {
        ui.text_disabled("Replace a file the game loads from RomFS with one from disk.");
        ui.input_text("RomFS path", &mut self.target)
            .hint("Pack/Actor/...")
            .build();
        ui.input_text("Source file", &mut self.source)
            .hint("/absolute/path/to/replacement")
            .build();
        if ui.button("Stage override") {
            let target = self.target.trim().trim_start_matches('/');
            if target.is_empty() {
                *cx.status = "Enter a RomFS path".to_string();
                return;
            }
            match std::fs::read(self.source.trim()) {
                Ok(bytes) => {
                    let rel = format!("romfs/{target}");
                    let n = bytes.len();
                    cx.out.set(rel.clone(), bytes);
                    *cx.status = format!("Staged {rel} ({n} bytes)");
                }
                Err(e) => *cx.status = format!("Could not read '{}': {e}", self.source.trim()),
            }
        }
    }
}

/// macOS virtual key codes for the keys Dear ImGui's widgets use (mirrors host/ui/window.rs::key_for).
fn key_for(code: u16) -> Option<Key> {
    Some(match code {
        48 => Key::Tab,
        123 => Key::LeftArrow,
        124 => Key::RightArrow,
        125 => Key::DownArrow,
        126 => Key::UpArrow,
        116 => Key::PageUp,
        121 => Key::PageDown,
        115 => Key::Home,
        119 => Key::End,
        117 => Key::Delete,
        51 => Key::Backspace,
        49 => Key::Space,
        36 => Key::Enter,
        76 => Key::KeypadEnter,
        53 => Key::Escape,
        0 => Key::A,
        8 => Key::C,
        9 => Key::V,
        7 => Key::X,
        16 => Key::Y,
        6 => Key::Z,
        _ => return None,
    })
}
