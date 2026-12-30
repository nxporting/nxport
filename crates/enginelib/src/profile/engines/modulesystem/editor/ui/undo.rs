// Undo and redo: the history says what the last change was of, and what keeps it takes it back.

use super::super::undo::{Param, Step};
use super::*;
use crate::profile::engines::modulesystem::terrain::sculpt;

impl State {
    /// Takes in the changes made since the last frame, once no widget is held.
    pub(super) fn gather_changes(&mut self) {
        self.history.let_go();
        let strokes = sculpt::take_made();
        let files = self.documents.end_changes();
        if strokes + files.len() > 0 {
            self.document.close_change();
        }
        for _ in 0..self.document.take_made() {
            self.made(Step::Map);
        }
        (0..strokes).for_each(|_| self.made(Step::Terrain));
        files.into_iter().for_each(|key| self.made(Step::File(key)));
    }

    fn made(&mut self, step: Step) {
        if self.history.push(step) {
            self.document.forget_undone();
            self.documents.forget_undone();
            sculpt::ask(sculpt::Ask::ForgetUndone);
        }
    }

    /// Sets a parameter of a running object.
    pub(super) fn set_param(&mut self, change: Param) {
        super::super::with(|b| b.set_param(change.object, change.hash, change.after.clone()));
        self.document.close_change();
        self.made(Step::Param(change));
    }

    pub(super) fn undo(&mut self) {
        self.gather_changes();
        while let Some(step) = self.history.back() {
            if self.step(&step, false) {
                break;
            }
        }
    }

    pub(super) fn redo(&mut self) {
        self.gather_changes();
        while let Some(step) = self.history.forward() {
            if self.step(&step, true) {
                break;
            }
        }
    }

    /// Takes a change back, or makes it again. Whether it could be: a file may have been closed since.
    fn step(&mut self, step: &Step, again: bool) -> bool {
        match step {
            Step::Map if again => self.document.redo(),
            Step::Map => self.document.undo(),
            Step::Terrain => sculpt::ask(if again { sculpt::Ask::Redo } else { sculpt::Ask::Undo }),
            Step::File(key) => return self.documents.step(key, again),
            Step::Param(p) => {
                let to = if again { p.after.clone() } else { p.before.clone() };
                super::super::with(|b| b.set_param(p.object, p.hash, to));
            }
        }
        true
    }
}
