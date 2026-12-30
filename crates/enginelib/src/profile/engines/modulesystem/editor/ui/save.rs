// What the game does for the editor on its own thread: saving, taking changes out of the mod, testing.

use super::*;

/// What the game did for the editor.
pub(super) enum Done {
    /// What was saved (the document as written), what was written, and those the running game could not be given.
    Saved(Result<(Document, ModBuilder, Vec<String>), String>),
    /// A stage saved under a new name (its name).
    StageSaved(Result<String, String>),
    /// A change taken out of the mod: what is to be saved now.
    TakenOut(Result<ModBuilder, String>),
}

impl State {
    /// Has `revert` take something out of the mod, on the game's thread; saved with the rest. It gets what is to be saved and
    /// where an entry's map file is placed, by the entry's hash.
    pub(super) fn take_out(&mut self, revert: impl FnOnce(&Project, &mut ModBuilder, &dyn Fn(u64) -> Option<[f32; 12]>) -> Result<(), String> + Send + 'static) {
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let (mut out, project) = (self.out.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let placed = |hash| crate::profile::engines::modulesystem::engine::banc::banc_module::map_entry(hash).map(|e| e.placed);
            let _ = done.send(Done::TakenOut(revert(&project, &mut out, &placed).map(|()| out)));
        });
        self.pending = Some(answer);
    }

    /// Takes in what the game has done.
    pub(super) fn take_done(&mut self) {
        let Some(done) = self.pending.as_ref().and_then(|p| p.try_recv().ok()) else { return };
        self.pending = None;
        match done {
            Done::Saved(Ok((written, out, missing))) => {
                if std::mem::take(&mut self.test_when_saved) {
                    self.start_test();
                }
                // Changes made while the game was saving stay to be saved.
                self.out.remove_saved(&self.saving.take().unwrap_or_default());
                self.document.saved_as(&written);
                self.document.read_again(&|file| out.changes(file), &Project::current(&self.mod_name));
                self.documents.saved(std::mem::take(&mut self.saving_documents));
                crate::profile::engines::modulesystem::terrain::sculpt::mark_saved();
                self.changes.read_again();
                self.status = if missing.is_empty() {
                    "Saved.".to_string()
                } else {
                    format!("Saved, but the running game was not given {}.", missing.join(", "))
                };
            }
            Done::TakenOut(Ok(out)) => {
                let was = std::mem::replace(&mut self.out, out);
                let other = |file: &str| was.source(file) != self.out.source(file) || was.changes(file) != self.out.changes(file);
                self.documents.close_unchanged(|key| other(key.archive.as_deref().unwrap_or(&key.path)));
                self.params.read_again(&self.out, Project::current(&self.mod_name));
                self.systems.read_again();
                self.changes.read_again();
            }
            Done::TakenOut(Err(e)) => self.status = format!("Not reverted: {e}"),
            Done::StageSaved(Ok(name)) => {
                self.changes.read_again();
                self.status = format!("Saved the stage {name}; it is in the game from the next start.");
            }
            Done::StageSaved(Err(e)) => self.status = format!("Stage not saved: {e}"),
            Done::Saved(Err(e)) => {
                self.saving = None;
                self.test_when_saved = false;
                self.status = format!("Not saved: {e}");
            }
        }
    }

    /// How much there is to save: changed map entries, terrain, documents and files to write.
    pub(super) fn unsaved(&self) -> usize {
        self.document.unsaved() + crate::profile::engines::modulesystem::terrain::sculpt::unsaved() as usize + self.out.len() + taken_out(&self.out).count() + self.documents.open.iter().filter(|d| d.changed()).count()
    }

    /// Has the game write the stage the editor shows into the mod under the name in the File menu, with the changes made
    /// to it; the stage itself stays as it was in the mod, its changes unsaved.
    pub(super) fn save_as_new_stage(&mut self) {
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let Some(scene) = super::super::new_stage::scene_of_files(self.document.map_files()) else {
            self.status = "Not saved: the editor shows no single stage".to_string();
            return;
        };
        let name = self.new_stage.clone();
        let (mut edited, document, project) = (self.out.clone(), self.document.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let saved = (|| {
                // The changes in a copy of what is to be saved: the stage's own files stay as they are.
                document.stage(&mut edited, &project)?;
                let mut out = ModBuilder::default();
                super::super::new_stage::stage(&mut out, &edited, &project, &scene, &name)?;
                project.save(&out)?;
                Ok(name)
            })();
            let _ = done.send(Done::StageSaved(saved));
        });
        self.pending = Some(answer);
    }

    /// Saves what is unsaved, then starts the game again to go back to where the editor is.
    pub(super) fn test(&mut self) {
        if self.unsaved() > 0 {
            self.save();
            self.test_when_saved = self.pending.is_some();
        } else {
            self.start_test();
        }
    }

    pub(super) fn start_test(&self) {
        let stage = super::super::new_stage::scene_of_files(self.document.map_files());
        crate::profile::game_thread::post_between_frames(|| {
            if let Err(e) = super::super::test_run::start(super::super::test_run::here(stage)) {
                println!("[!] Editor: not tested: {e}");
            }
        });
    }

    /// Has the game write everything changed into the mod.
    pub(super) fn save(&mut self) {
        if self.unsaved() == 0 {
            self.status = "Not saved: nothing was changed".to_string();
            return;
        }
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let documents = self.documents.changes();
        self.saving_documents = self.documents.changes();
        self.saving = Some(self.out.clone());
        let (mut out, document, project) = (self.out.clone(), self.document.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let saved = (|| {
                for change in &documents {
                    crate::profile::engines::modulesystem::editor::files::documents::stage(&mut out, &project, change)?;
                }
                document.stage(&mut out, &project)?;
                project.save(&out)?;
                let missing = bcett::show(&project, &out, &|file, size| {
                    crate::profile::engines::modulesystem::ares::SizeTable::instance().is_some_and(|t| t.allow(file, size))
                });
                crate::profile::engines::modulesystem::engine::banc::live_edits::saved(document.moved(), &missing);
                Ok((document, out, missing))
            })();
            let _ = done.send(Done::Saved(saved));
        });
        self.pending = Some(answer);
    }
}
