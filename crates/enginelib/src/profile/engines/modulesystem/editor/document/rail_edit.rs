// The rails of the map files the editor has read: the selected rail, its points and their handles, and changes to them.

use super::*;

/// A map file's Rails section the editor changed: as the mod has it, and as it is now.
#[derive(Clone)]
pub(super) struct RailsItem {
    pub(super) saved: Vec<Byml>,
    pub(super) now: Vec<Byml>,
}

/// An end of a rail point's handle: its outgoing one (Control1), or the incoming one (Control1 mirrored through the point).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandleEnd {
    Out,
    Back,
}

/// A rail: its map file and hash, and the point selected on it.
#[derive(Clone, PartialEq, Debug)]
pub struct RailSelection {
    pub file: String,
    pub hash: u64,
    pub point: Option<usize>,
}

impl Document {
    /// The rails the entry `hash` names, as it does now: records of its Rails field.
    pub fn rail_records(&self, hash: u64) -> Option<Vec<Byml>> {
        self.records(hash, rails::FIELD)
    }

    /// Has the entry `hash` name these rails; with none, it has no Rails field, as the game's files have it.
    pub fn set_rail_records(&mut self, hash: u64, to: Vec<Byml>) {
        self.set_field(hash, rails::FIELD, (!to.is_empty()).then_some(Byml::Array(to)));
    }

    /// The kinds of reference to a rail in the map files read, and in the entries as they are now.
    pub fn rail_kinds(&self) -> Vec<Kind> {
        let mut kinds = std::collections::BTreeSet::new();
        for area in self.areas.values() {
            if let AreaRead::Read(a) = area {
                kinds.extend(a.rail_kinds());
            }
        }
        for hash in self.items.keys() {
            kinds.extend(self.rail_records(*hash).unwrap_or_default().iter().map(links::kind));
        }
        kinds.into_iter().collect()
    }

    /// The rails of the map file `file` as they are now, once it is read.
    pub fn rails(&self, file: &str) -> Option<&[Byml]> {
        match self.rails.get(file) {
            Some(r) => Some(&r.now),
            None => self.area(file).ok().map(|a| a.rails.as_slice()),
        }
    }

    pub fn rail(&self, file: &str, hash: u64) -> Option<&Byml> {
        self.rails(file)?.iter().find(|r| rails::hash(r) == Some(hash))
    }

    /// The map files read whose rails can be shown, with where each is placed.
    pub fn rail_files(&self) -> Vec<(String, [f32; 12])> {
        self.areas.keys().chain(self.rails.keys()).map(|f| (f.clone(), self.placement(f))).collect::<BTreeMap<_, _>>().into_iter().collect()
    }

    /// Where the map file `file` is placed.
    pub fn placement(&self, file: &str) -> [f32; 12] {
        self.placements.get(file).copied().unwrap_or(transform::IDENTITY)
    }

    pub fn selected_rail(&self) -> Option<&RailSelection> {
        self.rail.as_ref()
    }

    /// Selects the rail `hash` of the map file `file`, and its point `point`.
    pub fn select_rail(&mut self, file: &str, hash: u64, point: Option<usize>) {
        self.finish_drag();
        self.rail_handle = None;
        self.rail = Some(RailSelection { file: file.to_string(), hash, point });
        self.selected = None;
        self.runtime = None;
    }

    /// Where the selected point is in the world, or its handle while the handle is what is moved.
    pub fn selected_point(&self) -> Option<[f32; 3]> {
        let RailSelection { file, hash, point } = self.rail.as_ref()?;
        let p = rails::points(self.rail(file, *hash)?).get((*point)?)?;
        let at = rails::position(p)?;
        let at = match self.rail_handle {
            None => at,
            Some(HandleEnd::Out) => rails::handle(p)?,
            Some(HandleEnd::Back) => {
                let out = rails::handle(p)?;
                std::array::from_fn(|k| 2.0 * at[k] - out[k])
            }
        };
        Some(transform::placed_at(&self.placement(file), at))
    }

    pub fn rail_handle(&self) -> Option<HandleEnd> {
        self.rail_handle
    }

    /// Makes an end of the selected point's handle what is moved, or the point (None).
    pub fn set_rail_handle(&mut self, end: Option<HandleEnd>) {
        self.finish_drag();
        self.rail_handle = end;
    }

    /// Gives the selected point a handle (Some) or takes it away (None, then the point is what is moved).
    pub fn set_point_handle(&mut self, add: bool) {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return };
        let Some(now) = self.rails(&file) else { return };
        let to = now.iter().map(|r| match rails::hash(r) == Some(hash) {
            true => rails::with_handle_at(r, i, if add { rails::new_handle(r, i) } else { None }),
            false => r.clone(),
        }).collect();
        self.set_rails(&file, hash, to, false);
        self.rail_handle = None;
    }

    /// The selected point and its handle's two ends (the incoming one mirrored), in the world, where it has a handle.
    pub fn selected_handle(&self) -> Option<[[f32; 3]; 3]> {
        let RailSelection { file, hash, point } = self.rail.as_ref()?;
        let p = rails::points(self.rail(file, *hash)?).get((*point)?)?;
        let (at, out) = (rails::position(p)?, rails::handle(p)?);
        let back: [f32; 3] = std::array::from_fn(|k| 2.0 * at[k] - out[k]);
        let placed = self.placement(file);
        Some([at, back, out].map(|v| transform::placed_at(&placed, v)))
    }

    /// Moves the selected point to `to` (in the world). With `drag`, calls until finish_drag are one change.
    pub fn move_point(&mut self, to: [f32; 3], drag: bool) {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return };
        let place = Transform { position: to, rotation: [0.0; 3], scale: [1.0; 3] };
        let Some(at) = place.relative_to(&self.placement(&file)) else { return };
        let Some(now) = self.rails(&file) else { return };
        let handle = self.rail_handle;
        let to = now.iter().map(|r| match (rails::hash(r) == Some(hash), handle) {
            (false, _) => r.clone(),
            (true, None) => rails::with_point_at(r, i, at.position),
            (true, Some(HandleEnd::Out)) => rails::with_handle_at(r, i, Some(at.position)),
            // The incoming end moved: the outgoing one is its mirror.
            (true, Some(HandleEnd::Back)) => match rails::points(r).get(i).and_then(rails::position) {
                Some(p) => rails::with_handle_at(r, i, Some(std::array::from_fn(|k| 2.0 * p[k] - at.position[k]))),
                None => r.clone(),
            },
        }).collect();
        self.set_rails(&file, hash, to, drag);
    }

    /// Adds a copy of the selected point right after it, at the same place, and selects it.
    pub fn add_point(&mut self) -> bool {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return false };
        let Some(now) = self.rails(&file) else { return false };
        // Point hashes are 64 random bits, as entries' are.
        let taken = |h: u64| now.iter().any(|r| rails::hash(r) == Some(h) || rails::points(r).iter().any(|p| rails::hash(p) == Some(h)));
        let Some(new) = (0..).map(|n| new_hash(hash, n)).find(|h| !taken(*h)) else { return false };
        let to = rails::with_point_added(now, hash, i, new);
        self.set_rails(&file, hash, to, false);
        self.rail = Some(RailSelection { file, hash, point: Some(i + 1) });
        true
    }

    /// Takes the selected point out of its rail; the one before it is selected.
    pub fn remove_point(&mut self) {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return };
        let Some(now) = self.rails(&file) else { return };
        let to = rails::with_point_removed(now, hash, i);
        let left = to.iter().find(|r| rails::hash(r) == Some(hash)).map_or(0, |r| rails::points(r).len());
        self.set_rails(&file, hash, to, false);
        self.rail = Some(RailSelection { file, hash, point: (left > 0).then(|| i.saturating_sub(1)) });
    }

    /// Gives the map file `file` these rails, as a change of the rail `hash`. With `drag`, calls until finish_drag are one
    /// change.
    pub(super) fn set_rails(&mut self, file: &str, hash: u64, to: Vec<Byml>, drag: bool) {
        let Some(before) = self.rails(file).map(<[Byml]>::to_vec) else { return };
        let ours = |c: &Change| c.hash == hash && matches!(&c.what, What::Rails { file: f, .. } if f == file);
        let going = drag && self.dragging && self.done == self.changes.len() && self.changes.last().is_some_and(ours);
        if let Some(Change { what: What::Rails { after, .. }, .. }) = self.changes.last_mut().filter(|_| going) {
            after.clone_from(&to);
        } else {
            self.finish_drag();
            if before == to {
                return;
            }
            self.changed(hash, What::Rails { file: file.to_string(), before, after: to.clone() });
        }
        self.dragging = drag;
        self.put_rails(file, to);
    }

    pub(super) fn put_rails(&mut self, file: &str, to: Vec<Byml>) {
        self.touched = true;
        if !self.rails.contains_key(file) {
            let saved = self.rails(file).map(<[Byml]>::to_vec).unwrap_or_default();
            self.rails.insert(file.to_string(), RailsItem { saved, now: Vec::new() });
        }
        if let Some(r) = self.rails.get_mut(file) {
            // Rails whose points moved: moved in the game's loaded rails too, which their users read next.
            let mgr = crate::profile::engines::modulesystem::engine::banc::rail_mgr::RailMgr::instance();
            for rail in to.iter().filter(|t| !r.now.contains(t) && !(r.now.is_empty() && r.saved.contains(t))) {
                if let (Some(mgr), Some(hash), Some(places)) = (mgr, rails::hash(rail), rails::places(rail)) {
                    if let Err(e) = mgr.set_points(hash, &places) {
                        println!("[editor] rail {hash:#018x} not moved in the game: {e}");
                    }
                }
            }
            r.now = to;
        }
    }

    /// The map files whose rails the mod does not have as they are now.
    pub fn changed_rails(&self) -> impl Iterator<Item = &str> {
        self.rails.iter().filter(|(_, r)| r.saved != r.now).map(|(f, _)| f.as_str())
    }
}
