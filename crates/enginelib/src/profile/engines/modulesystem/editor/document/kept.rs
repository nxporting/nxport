// A document as data, to be taken in again by a later start: its unsaved changes.

use super::*;

impl Document {
    /// What the mod does not have, to be taken in again by `unpack`.
    pub fn pack(&self) -> Byml {
        let items = self.items.iter().filter(|(_, i)| i.changed()).map(|(&hash, i)| i.pack(hash));
        let rails = self.rails.iter().filter(|(_, r)| r.saved != r.now).map(|(file, r)| {
            Byml::Dict(BTreeMap::from([
                ("RailsOf".to_string(), Byml::String(file.clone())),
                ("Placed".to_string(), Byml::Array(self.placement(file).map(Byml::F32).to_vec())),
                ("Saved".to_string(), Byml::Array(r.saved.clone())),
                ("Now".to_string(), Byml::Array(r.now.clone())),
            ]))
        });
        Byml::Array(items.chain(rails).collect())
    }

    /// Takes in what `pack` gave, and has the game show it. Returns how much of it there was.
    pub fn unpack(&mut self, packed: &Byml, project: &Project) -> usize {
        self.finish_drag();
        let mut items: Vec<(u64, Item)> =
            packed.as_array().unwrap_or_default().iter().filter_map(Item::unpack).collect();
        // What others are copies of comes first.
        items.sort_by_key(|(_, i)| i.copy_of.is_some());
        items.retain(|(hash, _)| !self.items.contains_key(hash));
        let mut count = items.len();
        for packed in packed.as_array().unwrap_or_default() {
            let Some(file) = packed.get("RailsOf").and_then(Byml::as_str) else { continue };
            let list = |key| packed.get(key).and_then(Byml::as_array).map(<[Byml]>::to_vec);
            let (Some(saved), Some(now)) = (list("Saved"), list("Now")) else { continue };
            if self.rails.contains_key(file) {
                continue;
            }
            if let Some(placed) = packed.get("Placed").and_then(floats) {
                self.placements.entry(file.to_string()).or_insert(placed);
            }
            self.rails.insert(file.to_string(), RailsItem { saved, now });
            count += 1;
        }
        for (hash, item) in items {
            let fields = match &item.parameters {
                Parameters::Read { now, .. } => now.clone(),
                _ => Fields::new(),
            };
            let new = item.new_type.clone().filter(|_| !item.exists_saved);
            super::super::with(|b| match (item.exists_now, item.copy_of.filter(|_| !item.exists_saved), new) {
                (false, _, _) => b.take_out_entry(hash),
                (true, Some(from), _) => b.add_entry(from, hash, item.place()),
                (true, None, Some(name)) => b.add_new_entry(name, hash, item.now, fields),
                (true, None, None) => b.place_entry(hash, item.place()),
            });
            let file = item.entry.as_ref().filter(|_| matches!(item.parameters, Parameters::Reading)).map(|e| e.file.clone());
            self.items.insert(hash, item);
            if let Some(file) = file {
                self.open(&file, project);
                self.take_in(&file);
            }
        }
        self.touch();
        count
    }
}

impl Item {
    pub(super) fn pack(&self, hash: u64) -> Byml {
        let mut d = BTreeMap::new();
        let mut set = |key: &str, value| d.insert(key.to_string(), value);
        set("Hash", Byml::U64(hash));
        set("Label", Byml::String(self.label.clone()));
        if let Some(e) = &self.entry {
            set("File", Byml::String(e.file.clone()));
            set("Placed", Byml::Array(e.placed.map(Byml::F32).to_vec()));
        }
        for (key, t) in [("Original", &self.original), ("Saved", &self.saved), ("Now", &self.now)] {
            set(key, pack_transform(t));
        }
        set("ExistsSaved", Byml::Bool(self.exists_saved));
        set("ExistsNow", Byml::Bool(self.exists_now));
        if self.in_file {
            set("InFile", Byml::Bool(true));
        }
        if let Some(from) = self.copy_of {
            set("CopyOf", Byml::U64(from));
        }
        if let Some(name) = &self.new_type {
            set("NewType", Byml::String(name.clone()));
        }
        if let Parameters::Read { saved, now } = &self.parameters {
            set("FieldsSaved", Byml::Dict(saved.clone()));
            set("FieldsNow", Byml::Dict(now.clone()));
        }
        Byml::Dict(d)
    }

    pub(super) fn unpack(b: &Byml) -> Option<(u64, Item)> {
        let hash = |key| b.get(key).and_then(Byml::as_u64);
        let place = |key| b.get(key).and_then(unpack_transform);
        let flag = |key| b.get(key).map(|v| matches!(v, Byml::Bool(true)));
        let dict = |key| b.get(key).and_then(Byml::as_dict).cloned();
        // Older files kept only the Dynamic dictionary, as Parameters*.
        let fields = |key, older| {
            dict(key).or_else(|| dict(older).map(|d| Fields::from([("Dynamic".to_string(), Byml::Dict(d))])))
        };
        let of = hash("Hash")?;
        let entry = b.get("File").and_then(Byml::as_str).and_then(|file| {
            Some(PlacedFile { file: file.to_string(), placed: b.get("Placed").and_then(floats)? })
        });
        let new_type = b.get("NewType").and_then(Byml::as_str).map(str::to_string);
        let parameters = match (fields("FieldsSaved", "ParametersSaved"), fields("FieldsNow", "ParametersNow"), &entry) {
            (Some(saved), Some(now), _) => Parameters::Read { saved, now },
            (_, _, Some(_)) if hash("CopyOf").is_none() && new_type.is_none() => Parameters::Reading,
            _ => Parameters::Unknown("not known".to_string()),
        };
        let item = Item {
            id: 0,
            label: b.get("Label").and_then(Byml::as_str)?.to_string(),
            entry,
            original: place("Original")?,
            saved: place("Saved")?,
            now: place("Now")?,
            parameters,
            exists_saved: flag("ExistsSaved")?,
            exists_now: flag("ExistsNow")?,
            copy_of: hash("CopyOf"),
            new_type,
            in_file: flag("InFile").unwrap_or(false),
        };
        Some((of, item))
    }
}

pub(super) fn pack_transform(t: &Transform) -> Byml {
    Byml::Array([t.position, t.rotation, t.scale].concat().into_iter().map(Byml::F32).collect())
}

pub(super) fn floats<const N: usize>(b: &Byml) -> Option<[f32; N]> {
    b.as_array()?.iter().map(Byml::as_f32).collect::<Option<Vec<_>>>()?.try_into().ok()
}

pub(super) fn unpack_transform(b: &Byml) -> Option<Transform> {
    let [a, b, c, d, e, f, g, h, i] = floats(b)?;
    Some(Transform { position: [a, b, c], rotation: [d, e, f], scale: [g, h, i] })
}
