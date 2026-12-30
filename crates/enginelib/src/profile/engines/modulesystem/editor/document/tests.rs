use super::*;
use super::map_file::{add_copy, add_new, apply, find, set_rails_section};

fn at(x: f32) -> Transform {
    Transform { position: [x, 0.0, 0.0], rotation: [0.0; 3], scale: [1.0; 3] }
}

fn item(x: f32) -> Item {
    Item {
        id: 0,
        label: String::new(),
        entry: None,
        original: at(x),
        saved: at(x),
        now: at(x),
        parameters: Parameters::Unknown(String::new()),
        exists_saved: true,
        exists_now: true,
        made: None,
        in_file: false,
    }
}

fn document() -> Document {
    Document { items: BTreeMap::from([(7, item(1.0)), (8, item(2.0))]), ..Default::default() }
}

fn x(d: &Document, hash: u64) -> f32 {
    d.items[&hash].now.position[0]
}

/// A reset after a save is a change to save: the entry goes back.
#[test]
fn a_reset_is_saved_too() {
    let mut entry = BTreeMap::new();
    entry.insert("Hash".to_string(), Byml::U64(7));
    let mut root = BTreeMap::new();
    root.insert("Actors".to_string(), Byml::Array(vec![Byml::Dict(entry)]));
    let mut doc = Byml::Dict(root);
    let read = |doc: &Byml| doc.get("Actors").unwrap().as_array().unwrap()[0].get("Translate").unwrap().as_array().unwrap()[0].as_f32();
    let mut edit = Item { now: at(5.0), ..item(1.0) };
    apply(&mut doc, 7, &edit).unwrap();
    assert_eq!(read(&doc), Some(5.0));
    (edit.saved, edit.now) = (edit.now, edit.original);
    apply(&mut doc, 7, &edit).unwrap();
    assert_eq!(read(&doc), Some(1.0));
    assert!(doc.get("Actors").unwrap().as_array().unwrap()[0].get("Scale").is_none(), "what did not change is left alone");
}

/// What was not saved comes through a file whole.
#[test]
fn unsaved_changes_are_taken_in_again() {
    let dynamic = |v| Fields::from([("Drop".to_string(), Byml::I32(v)), ("Id".to_string(), Byml::U64(1 << 60))]);
    let mut d = document();
    d.items.get_mut(&7).unwrap().parameters = Parameters::Read { saved: dynamic(1), now: dynamic(1) };
    d.items.get_mut(&7).unwrap().entry = Some(PlacedFile { file: "Banc/A-1_Static.bcett.byml".into(), placed: transform::IDENTITY });
    assert!(!d.take_touched());
    d.set(7, at(5.0), true);
    assert!(!d.take_touched(), "not in the middle of a drag");
    d.set_parameter(7, "Drop", Byml::I32(2));
    let copy = d.duplicate(7).unwrap();
    d.set(copy, at(9.0), false);
    d.remove(8);
    assert!(d.take_touched() && !d.take_touched());

    let file = crate::profile::libs::byaml::byml::write(&d.pack());
    let packed = crate::profile::libs::byaml::byml::parse(&file).unwrap();
    let project = Project { romfs: Default::default(), dir: None };
    let mut again = Document::default();
    assert_eq!(again.unpack(&packed, &project), 3);
    assert_eq!(again.unsaved(), d.unsaved());
    for (hash, item) in &d.items {
        let other = &again.items[hash];
        assert_eq!((other.now, other.saved, other.original), (item.now, item.saved, item.original));
        assert_eq!((other.exists_now, other.exists_saved, &other.made), (item.exists_now, item.exists_saved, &item.made));
    }
    assert!(matches!(&again.items[&7].parameters, Parameters::Read { saved, now } if *saved == dynamic(1) && *now == dynamic(2)));
    assert_eq!(again.unpack(&packed, &project), 0, "what is there already stays");
}

#[test]
fn a_drag_is_one_change() {
    let mut d = document();
    for v in [1.1, 1.2, 1.3] {
        d.set(7, at(v), true);
    }
    d.finish_drag();
    d.set(7, at(4.0), true);
    d.undo();
    assert_eq!(x(&d, 7), 1.3);
    d.undo();
    assert_eq!(x(&d, 7), 1.0);
    assert!(!d.can_undo());
    d.redo();
    assert_eq!(x(&d, 7), 1.3);
}

#[test]
fn changes_of_several_entries_undo_in_order() {
    let mut d = document();
    d.set(7, at(5.0), true);
    d.set(8, at(6.0), true);
    d.undo();
    assert_eq!((x(&d, 7), x(&d, 8)), (5.0, 2.0));
    d.undo();
    assert_eq!((x(&d, 7), x(&d, 8)), (1.0, 2.0));
    assert_eq!(d.unsaved(), 0);
}

#[test]
fn a_new_change_drops_what_was_undone() {
    let mut d = document();
    d.set(7, at(5.0), false);
    d.undo();
    d.set(8, at(9.0), false);
    assert!(!d.can_redo());
    d.undo();
    assert_eq!((x(&d, 7), x(&d, 8)), (1.0, 2.0));
}

#[test]
fn parameters_undo_and_save() {
    let dynamic = |v| Byml::Dict(BTreeMap::from([("Drop".to_string(), Byml::I32(v)), ("Other".to_string(), Byml::Bool(true))]));
    let fields = |v| Fields::from([("Dynamic".to_string(), dynamic(v)), ("IsForceActive".to_string(), Byml::Bool(false))]);
    let mut d = document();
    d.items.get_mut(&7).unwrap().parameters = Parameters::Read { saved: fields(1), now: fields(1) };
    let drop = |d: &Document| match &d.items[&7].parameters {
        Parameters::Read { now, .. } => now["Dynamic"].clone(),
        _ => panic!(),
    };
    d.set(7, at(5.0), true);
    d.set_parameter(7, "Dynamic", dynamic(2));
    d.set_parameter(7, "Dynamic", dynamic(23));
    assert_eq!(d.unsaved(), 1);
    d.undo();
    assert_eq!((drop(&d), x(&d, 7)), (dynamic(1), 5.0));
    d.redo();
    assert_eq!(drop(&d), dynamic(23));

    let entry = BTreeMap::from([("Hash".to_string(), Byml::U64(7)), ("Dynamic".to_string(), dynamic(1))]);
    let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![Byml::Dict(entry)]))]));
    apply(&mut doc, 7, &d.items[&7]).unwrap();
    assert!(find(&mut doc, 7).unwrap().get("Dynamic") == Some(&dynamic(23)));
    assert!(find(&mut doc, 7).unwrap().get("IsForceActive").is_none(), "unchanged fields stay as the file has them");
    d.saved();
    assert_eq!(d.unsaved(), 0);
}

#[test]
fn a_drag_back_to_its_start_is_no_change() {
    let mut d = document();
    d.set(7, at(5.0), true);
    d.set(7, at(1.0), true);
    d.finish_drag();
    assert!(!d.can_undo());
    d.set(7, at(1.0), false);
    assert!(!d.can_undo());
}

#[test]
fn a_new_actor_is_added_to_its_map_file_with_its_own_hash() {
    let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(Vec::new()))]));
    let placement = Byml::Dict(BTreeMap::from([("ID".to_string(), Byml::U64(9))]));
    let phive = Byml::Dict(BTreeMap::from([("Placement".to_string(), placement)]));
    let mut it = item(0.0);
    it.now = at(4.0);
    it.exists_saved = false;
    it.made = Some(Made::New("Test_Actor".to_string()));
    it.parameters = Parameters::Read { saved: Fields::new(), now: Fields::from([("Phive".to_string(), phive)]) };
    add_new(&mut doc, 9, "Test_Actor", &it).unwrap();
    assert_eq!(add_new(&mut doc, 9, "Test_Actor", &it), Err("has a hash already in"));
    let entry = find(&mut doc, 9).unwrap();
    assert_eq!(entry.get("Gyaml"), Some(&Byml::String("Test_Actor".to_string())));
    assert_eq!(entry.get("Translate"), Some(&Byml::Array(vec![Byml::F32(4.0), Byml::F32(0.0), Byml::F32(0.0)])));
    assert!(entry.contains_key("Phive") && !entry.contains_key("Scale"));
}

#[test]
fn copies_and_removals_undo_and_save() {
    let mut d = document();
    let copy = d.duplicate(7).unwrap();
    assert_eq!((d.selected().map(|s| s.0), x(&d, copy), d.unsaved()), (Some(copy), 1.0, 1));
    d.remove(8);
    assert_eq!(d.unsaved(), 2);
    d.undo();
    d.undo();
    assert_eq!(d.unsaved(), 0, "a copy taken back is nothing to save");
    d.redo();
    assert!(d.items[&copy].exists_now);
    d.remove(copy);
    assert_eq!(d.unsaved(), 0);
    d.saved();
    assert!(!d.items.contains_key(&copy), "a copy removed before it was saved is forgotten");
    let copy = d.duplicate(7).unwrap();
    let second = d.duplicate(copy).unwrap();
    assert_eq!(d.items[&second].copy_of(), Some(7), "a copy of an unsaved copy is made from the saved entry");
    d.saved();
    assert_eq!((d.items[&copy].exists_saved, d.unsaved()), (true, 0));
}

/// Its map file does not have what an unsaved new entry's copy would be a copy of.
#[test]
fn a_copy_of_an_unsaved_new_entry_is_a_new_entry() {
    let mut d = document();
    let named = Fields::from([("Name".to_string(), Byml::String("Door".to_string())), ("ID".to_string(), Byml::U64(7))]);
    let it = d.items.get_mut(&7).unwrap();
    (it.exists_saved, it.made) = (false, Some(Made::New("Test_Actor".to_string())));
    it.parameters = Parameters::Read { saved: Fields::new(), now: named };
    let copy = d.duplicate(7).unwrap();
    assert_eq!(d.items[&copy].new_type(), Some("Test_Actor"));
    let Parameters::Read { now, .. } = &d.items[&copy].parameters else { panic!() };
    assert_eq!(*now, Fields::from([("ID".to_string(), Byml::U64(copy))]));
}

/// Links are added to an entry that had none, changed, taken out, undone, and saved: the field goes when the last
/// link does, as the game's files leave it out.
#[test]
fn links_edit_and_save() {
    let reference = (Some("Reference".to_string()), Some("Reference".to_string()));
    let ride = (Some("Reference".to_string()), Some("Ride".to_string()));
    let mut d = document();
    d.items.get_mut(&7).unwrap().parameters = Parameters::Read { saved: Fields::new(), now: Fields::new() };
    d.items.get_mut(&8).unwrap().parameters = Parameters::Read { saved: Fields::new(), now: Fields::new() };
    let file = "Banc/A-1_Static.bcett.byml".to_string();
    for h in [7, 8] {
        d.items.get_mut(&h).unwrap().entry = Some(PlacedFile { file: file.clone(), placed: transform::IDENTITY });
    }
    d.set_links(7, vec![links::record(7, 8, &reference)]);
    assert_eq!(d.links(7).unwrap().len(), 1);
    assert_eq!(d.incoming(8).iter().map(|l| l.0).collect::<Vec<_>>(), [7]);
    assert_eq!(d.link_kinds(), [reference.clone()]);
    let link = d.links(7).unwrap()[0].clone();
    d.set_links(7, vec![links::with_kind(&link, &ride)]);
    assert_eq!(links::kind(&d.links(7).unwrap()[0]), ride);

    let entry = |h: u64| Byml::Dict(BTreeMap::from([("Hash".to_string(), Byml::U64(h))]));
    let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![entry(7), entry(8)]))]));
    apply(&mut doc, 7, &d.items[&7]).unwrap();
    let written = find(&mut doc, 7).unwrap().get(links::FIELD).cloned().unwrap();
    assert_eq!(written, Byml::Array(vec![links::record(7, 8, &ride)]));
    d.saved();

    // A copy links to what the original links to, from itself.
    let copy = d.duplicate(7).unwrap();
    add_copy(&mut doc, copy, &d.items[&copy]).unwrap();
    let copied = find(&mut doc, copy).unwrap().get(links::FIELD).cloned().unwrap();
    assert_eq!(copied, Byml::Array(vec![links::record(copy, 8, &ride)]));
    d.undo();

    d.set_links(7, Vec::new());
    assert!(d.links(7).unwrap().is_empty() && d.incoming(8).is_empty());
    apply(&mut doc, 7, &d.items[&7]).unwrap();
    assert!(find(&mut doc, 7).unwrap().get(links::FIELD).is_none(), "no links, no field");
    d.undo();
    assert_eq!(d.links(7).unwrap(), [links::record(7, 8, &ride)]);
    assert_eq!(d.unsaved(), 0);
}

/// A rail's points are moved (a drag is one change), added and removed, undone, kept by the journal and saved; the
/// entries naming the rail are found.
#[test]
fn rails_edit_and_save() {
    let file = "Banc/A-1_Static.bcett.byml";
    let point = |h: u64, x: f32| {
        Byml::Dict(BTreeMap::from([
            ("Hash".to_string(), Byml::U64(h)),
            ("Translate".to_string(), Byml::Array(vec![Byml::F32(x), Byml::F32(0.0), Byml::F32(0.0)])),
        ]))
    };
    let rail = Byml::Dict(BTreeMap::from([
        ("Hash".to_string(), Byml::U64(50)),
        ("IsClosed".to_string(), Byml::Bool(false)),
        ("Points".to_string(), Byml::Array(vec![point(51, 0.0), point(52, 1.0)])),
    ]));
    let guide = (None, Some("GuideRef".to_string()));
    let enemy = Byml::Dict(BTreeMap::from([
        ("Hash".to_string(), Byml::U64(7)),
        ("Gyaml".to_string(), Byml::String("Enemy".to_string())),
        (rails::FIELD.to_string(), Byml::Array(vec![rails::record(50, &guide)])),
    ]));
    let read = MapFile::of(Byml::Dict(BTreeMap::from([
        ("Actors".to_string(), Byml::Array(vec![enemy])),
        (rails::FIELD.to_string(), Byml::Array(vec![rail.clone()])),
    ])));
    let mut d = document();
    d.files.insert(file.to_string(), FileRead::of(read));
    // Placed a hundred metres along x.
    let mut placed = transform::IDENTITY;
    placed[3] = 100.0;
    d.placements.insert(file.to_string(), placed);
    assert_eq!(d.rail_users(file, 50).iter().map(|u| u.0).collect::<Vec<_>>(), [7]);
    assert_eq!(d.rail_kinds(), [guide]);

    d.select_rail(file, 50, Some(1));
    assert_eq!(d.selected_point(), Some([101.0, 0.0, 0.0]));
    for x in [102.0, 103.0, 104.0] {
        d.move_point([x, 0.0, 0.0], true);
    }
    d.finish_drag();
    assert_eq!((d.selected_point(), d.unsaved(), d.changes.len()), (Some([104.0, 0.0, 0.0]), 1, 1));
    assert!(d.add_point());
    assert_eq!(d.selected_rail().and_then(|r| r.point), Some(2));
    assert_eq!(rails::points(d.rail(file, 50).unwrap()).len(), 3);
    d.remove_point();
    d.select_rail(file, 50, Some(0));
    d.remove_point();
    assert_eq!(rails::points(d.rail(file, 50).unwrap()).len(), 1);
    d.undo();
    d.undo();
    assert_eq!(rails::points(d.rail(file, 50).unwrap()).len(), 3);
    assert_eq!(d.selected().map(|s| s.0), None, "undoing a rail's change selects the rail");
    assert_eq!(d.selected_rail().map(|r| r.hash), Some(50));
    d.undo();

    // Kept by the journal, and taken in again.
    let packed = crate::profile::libs::byaml::byml::parse(&crate::profile::libs::byaml::byml::write(&d.pack())).unwrap();
    let mut again = Document::default();
    assert_eq!(again.unpack(&packed, &Project { romfs: Default::default(), dir: None }), 1);
    assert_eq!(again.rails(file), d.rails(file));
    assert_eq!(again.placement(file), placed);

    // Saved: the map file's Rails section as it is now.
    let mut doc = Byml::Dict(BTreeMap::from([("Rails".to_string(), Byml::Array(vec![rail.clone()]))]));
    set_rails_section(&mut doc, d.rails(file).unwrap());
    let moved = rails::points(&doc.get("Rails").and_then(Byml::as_array).unwrap()[0])[1].clone();
    assert_eq!(rails::position(&moved), Some([4.0, 0.0, 0.0]));
    d.saved();
    assert_eq!(d.unsaved(), 0);
    d.select_rail(file, 50, Some(1));
    d.undo();
    assert_eq!((d.selected_point(), d.unsaved()), (Some([101.0, 0.0, 0.0]), 1));
    set_rails_section(&mut doc, &[]);
    assert!(doc.get("Rails").is_none(), "no rails, no section");
}

/// An entry of a map file the game has not loaded is edited where the file has it; once the file is loaded, it is where the
/// file is placed, and so are the changes to it.
#[test]
fn an_entry_of_a_file_not_loaded_is_edited_in_it() {
    let file = "Banc/A-1_Static.bcett.byml";
    let entry = Byml::Dict(BTreeMap::from([
        ("Hash".to_string(), Byml::U64(7)),
        ("Gyaml".to_string(), Byml::String("Obj_Tree".to_string())),
        ("Translate".to_string(), Byml::Array([1.0, 0.0, 0.0].map(Byml::F32).to_vec())),
        ("Dynamic".to_string(), Byml::Dict(BTreeMap::from([("Drop".to_string(), Byml::I32(1))]))),
    ]));
    let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![entry]))]));
    let project = Project { romfs: Default::default(), dir: None };
    let mut d = Document::default();
    d.files.insert(file.to_string(), FileRead::of(MapFile::of(doc.clone())));
    d.select_in_file(file, 7, &project);
    assert_eq!((d.selected().map(|s| s.0), x(&d, 7), d.unsaved()), (Some(7), 1.0, 0));
    assert!(d.fields_read(7));
    d.set(7, at(5.0), false);

    // Loaded, a hundred metres along x.
    let mut placed = transform::IDENTITY;
    placed[3] = 100.0;
    d.placed_at(7, PlacedFile { file: file.to_string(), placed });
    assert_eq!((x(&d, 7), d.items[&7].saved.position[0]), (105.0, 101.0));
    d.undo();
    assert_eq!((x(&d, 7), d.unsaved()), (101.0, 0));
    d.redo();
    apply(&mut doc, 7, &d.items[&7]).unwrap();
    assert_eq!(MapFile::of(doc).entries[&7].place().position, [5.0, 0.0, 0.0]);
}

/// A map file read again after a save gives its entries what it has now, but for what was changed since.
#[test]
fn a_file_read_again_keeps_what_was_changed_since() {
    let file = "Banc/A-1_Static.bcett.byml";
    let read = |v: i32| {
        let entry = |h: u64| Byml::Dict(BTreeMap::from([("Hash".to_string(), Byml::U64(h)), ("Drop".to_string(), Byml::I32(v))]));
        FileRead::of(MapFile::of(Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![entry(7), entry(8)]))]))))
    };
    let project = Project { romfs: Default::default(), dir: None };
    let mut d = Document::default();
    d.files.insert(file.to_string(), read(1));
    d.select_in_file(file, 7, &project);
    d.select_in_file(file, 8, &project);
    d.set_parameter(8, "Drop", Byml::I32(9));
    d.files.insert(file.to_string(), read(2));
    d.take_in(file);
    let now = |h: u64| match &d.items[&h].parameters {
        Parameters::Read { saved, now } => (saved["Drop"].clone(), now["Drop"].clone()),
        _ => panic!("not read"),
    };
    assert_eq!(now(7), (Byml::I32(2), Byml::I32(2)));
    assert_eq!(now(8), (Byml::I32(2), Byml::I32(9)));
}
