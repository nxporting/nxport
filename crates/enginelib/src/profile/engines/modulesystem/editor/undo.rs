// The changes made in the editor, in order, whatever they are of: undo takes the last back, redo makes it again. Each kind is
// kept, and taken back, by what it is a change of; here is which came when.

use crate::profile::engines::modulesystem::editor::files::documents::Key;
use crate::profile::libs::agl::utility::parameter::ParamValue;

/// A value of a running object set by hand: the object, the parameter's hash, and the value before and after.
#[derive(Clone, PartialEq, Debug)]
pub struct Param {
    pub object: u64,
    pub hash: u32,
    pub before: ParamValue,
    pub after: ParamValue,
}

/// One change, by what keeps it.
#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    /// Of a map file: the map's document.
    Map,
    /// A stroke of the terrain brush.
    Terrain,
    /// Of a file open in the Documents or Actor window.
    File(Key),
    /// Of a running object: kept here.
    Param(Param),
}

#[derive(Default)]
pub struct History {
    /// Oldest first; those from `done` on are undone.
    steps: Vec<Step>,
    done: usize,
    /// The last step is a value being set by a widget still held: more of it is the same change.
    held: bool,
}

impl History {
    /// A change was made. Those undone before it are gone: whether there were any.
    pub fn push(&mut self, step: Step) -> bool {
        if let (true, Step::Param(new), Some(Step::Param(last))) = (self.held && self.done == self.steps.len(), &step, self.steps.last_mut()) {
            if (last.object, last.hash) == (new.object, new.hash) {
                last.after = new.after.clone();
                return false;
            }
        }
        let gone = self.can_redo();
        self.steps.truncate(self.done);
        self.held = matches!(step, Step::Param(_));
        self.steps.push(step);
        self.done += 1;
        gone
    }

    /// No widget is held: what changes next is a change of its own.
    pub fn let_go(&mut self) {
        self.held = false;
    }

    pub fn can_undo(&self) -> bool {
        self.done > 0
    }

    pub fn can_redo(&self) -> bool {
        self.done < self.steps.len()
    }

    /// The change to take back, taken as undone.
    pub fn back(&mut self) -> Option<Step> {
        self.held = false;
        self.done = self.done.checked_sub(1)?;
        Some(self.steps[self.done].clone())
    }

    /// The change to make again, taken as made.
    pub fn forward(&mut self) -> Option<Step> {
        let step = self.steps.get(self.done)?.clone();
        self.done += 1;
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(before: i32, after: i32) -> Step {
        Step::Param(Param { object: 1, hash: 2, before: ParamValue::Int(before), after: ParamValue::Int(after) })
    }

    #[test]
    fn changes_of_all_kinds_go_back_in_order() {
        let mut h = History::default();
        assert!([Step::Map, Step::Terrain, Step::Map].into_iter().all(|s| !h.push(s)));
        assert_eq!((h.back(), h.back()), (Some(Step::Map), Some(Step::Terrain)));
        assert_eq!(h.forward(), Some(Step::Terrain));
        assert!(h.push(param(1, 2)) && !h.can_redo(), "what was undone is gone once something else changes");
        assert_eq!((h.back(), h.back(), h.back(), h.back()), (Some(param(1, 2)), Some(Step::Terrain), Some(Step::Map), None));
    }

    #[test]
    fn a_value_dragged_is_one_change() {
        let mut h = History::default();
        assert!([param(1, 2), param(2, 3), param(3, 4)].into_iter().all(|s| !h.push(s)));
        h.let_go();
        h.push(param(4, 5));
        assert_eq!((h.back(), h.back(), h.back()), (Some(param(4, 5)), Some(param(1, 4)), None));
    }
}
