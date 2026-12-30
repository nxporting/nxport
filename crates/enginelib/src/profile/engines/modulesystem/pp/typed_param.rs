// The object a parameter file is read into (ppTypedParam.cpp), and those inside it. Its class shows a visitor each field: the
// name, where the value and the class's own value for it are, and whether the file sets it.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::guest::memory::{read_cstr, read_f32, read_u32, read_u64, read_u8};
use crate::profile::given::{in_main, Given};
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::libs::byaml::iter::ByamlIter;

#[derive(Clone, Copy, PartialEq)]
pub struct TypedParam(pub u64);

/// The fields a parameter object's class has, those of the objects in it and of the entries of its lists. A field's value is
/// what it is where the file does not set it: its parent's, else the class's.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Fields {
    pub plain: Vec<(String, Byml)>,
    pub inner: Vec<(String, Fields)>,
    pub entries: Vec<Fields>,
    /// The values as they are: what a file with this one as its parent gets.
    pub now: Vec<Byml>,
}

impl Fields {
    /// Those inside, under `key`: an object's, or a list's entry's.
    pub fn under(&self, key: &str) -> Option<&Fields> {
        self.inner.iter().find(|(name, _)| name == key).map(|(_, f)| f)
    }

    fn now(&self, key: &str) -> Option<&Byml> {
        self.plain.iter().position(|(name, _)| name == key).map(|i| &self.now[i])
    }
}

/// The type of a plain field.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Bool,
    S32,
    F32,
    String,
    Vec3,
    Color,
}

impl Kind {
    /// The value at `at`, as a file has it.
    fn read(self, at: u64) -> Option<Byml> {
        let floats = |names: &[&str]| -> Option<Byml> {
            let value = |(i, n): (usize, &&str)| Some((n.to_string(), Byml::F32(read_f32(at + 4 * i as u64)?)));
            names.iter().enumerate().map(value).collect::<Option<_>>().map(Byml::Dict)
        };
        Some(match self {
            Kind::Bool => Byml::Bool(read_u8(at)? != 0),
            Kind::S32 => Byml::I32(read_u32(at)? as i32),
            Kind::F32 => Byml::F32(read_f32(at)?),
            Kind::String => Byml::String(read_cstr(read_u64(at)?, 0x100)?),
            Kind::Vec3 => floats(&["X", "Y", "Z"])?,
            Kind::Color => floats(&["R", "G", "B", "A"])?,
        })
    }
}

/// The game's reader of an object's plain fields, as its read of a file lays it out: its class, the document's node and
/// the file it names in its warnings. The game's visitors of inner objects are this shape too; ours adds the document and
/// whether all of it was taken.
#[repr(C)]
struct Reader<'a> {
    vtable: u64,
    node: *const Node,
    file: *const u64,
    document: &'a [u8],
    whole: &'a Cell<bool>,
}

/// A place in a document as the game's iterator holds it: the document, and the node's offset with its type above it.
#[repr(C)]
struct Node {
    document: u64,
    node: u64,
}

impl Node {
    fn new(document: &[u8], iter: &ByamlIter) -> Option<Node> {
        Some(Node { document: document.as_ptr() as u64, node: iter.node() as u64 | (iter.get_type().ok()? as u64) << 32 })
    }
}

/// Our visitor that lists the fields.
#[repr(C)]
struct Lister<'a> {
    vtable: u64,
    fields: *mut Fields,
    parent: Option<&'a Fields>,
}

/// Our visitors' classes: the only method the game calls is `inner`, `list_plain`, `list_inner`.
static INNER: AtomicUsize = AtomicUsize::new(0);
static LIST_PLAIN: AtomicUsize = AtomicUsize::new(0);
static LIST_INNER: AtomicUsize = AtomicUsize::new(0);

/// Sets visiting up, before the game's code runs.
pub fn install(mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    let mut class = |of: &AtomicUsize, method: usize| of.store(Box::leak(Box::new([method])).as_ptr() as usize, Ordering::Relaxed);
    class(&INNER, mem_space.make_hle_trampoline(crate::hle!(inner(_, _))) as usize);
    class(&LIST_PLAIN, mem_space.make_hle_trampoline(crate::hle!(list_plain(_, _))) as usize);
    class(&LIST_INNER, mem_space.make_hle_trampoline(crate::hle!(list_inner(_, _))) as usize);
}

/// An object inside a parameter object, or a list: read from what is under its name. One the document does not name stays as
/// it is.
unsafe extern "C" fn inner(visitor: u64, field: u64) -> u64 {
    let Some(at) = AT.get() else { return 0 };
    let reader = &*(visitor as *const Reader);
    let read = || {
        let name = read_cstr(read_u64(field + at.name)?, 0x100)?;
        let iter = ByamlIter::at(reader.document, (*reader.node).node as u32 as usize).ok()?.try_get_iter_by_key(&name).ok()??;
        let (object, flags) = (read_u64(field + at.object)?, read_u64(field + at.flags)?);
        let taken = TypedParam(object).read_fields(reader, &iter).or_else(|| read_list(object, reader, &iter));
        if taken.is_none() {
            reader.whole.set(false);
            return None;
        }
        // The file has a value of its own for it, as the game's reader marks one it found.
        let f = flags as *mut u8;
        *f = *f & !2 | 1;
        Some(())
    };
    let _ = read();
    0
}

/// Reads the entries of a list again, each into the one there is. Not where there are more or fewer now: the game's own read of
/// a list makes it anew, and others may be reading it.
unsafe fn read_list(list: u64, reader: &Reader, iter: &ByamlIter) -> Option<()> {
    let at = AT.get()?;
    let class = read_u64(list)?;
    let read = read_u64(class + at.read_slot)?.checked_sub(in_main(0) as u64)? as usize;
    let count = iter.get_size().ok()?;
    if read == at.objects.read {
        let entries = Entries::of(list, &at.objects).filter(|e| e.count == count)?;
        for i in 0..count {
            TypedParam(entries.object(i)?).read_fields(reader, &iter.try_get_iter_by_index(i).ok()??)?;
        }
    } else if read == at.values.read {
        Entries::of(list, &at.values).filter(|e| e.count == count)?;
        let node = Node::new(reader.document, iter)?;
        for i in 0..count {
            let entry = iter.get_byaml_data_by_index(i).ok()?;
            let entry = entry.get_value() as u64 | (entry.get_type() as u64) << 32;
            // The list's own read of one entry: (list, document, its node, the entry, file, index).
            crate::guest::call(read_u64(class + at.read_value_slot)? as usize, &[list, node.document, node.node, entry, *reader.file, i as u64]);
        }
    } else {
        return None;
    }
    Some(())
}

/// A list's entries.
struct Entries {
    count: u32,
    first: u64,
}

impl Entries {
    fn of(list: u64, at: &List) -> Option<Entries> {
        Some(Entries { count: read_u32(list + at.count)?, first: read_u64(list + at.entries)? })
    }

    /// Entry `i` of a list of objects.
    fn object(&self, i: u32) -> Option<u64> {
        read_u64(self.first + 8 * i as u64).filter(|&o| o != 0)
    }
}

/// What a visitor is shown of a plain field: its name, whether the file sets it, where its value and the class's are, its type.
unsafe extern "C" fn list_plain(visitor: u64, field: u64) -> u64 {
    let Some(at) = AT.get() else { return 0 };
    let lister = &*(visitor as *const Lister);
    let read = || {
        let name = read_cstr(read_u64(field + at.name)?, 0x100)?;
        let accessor = read_u64(field + at.object)?;
        let read = read_u64(read_u64(accessor)? + at.read_slot)?;
        let kind = at.kinds.iter().find(|k| in_main(k.0) as u64 == read)?.1;
        let own = read_u8(read_u64(field + at.flags)?)? & 1 != 0;
        let without = match lister.parent.and_then(|p| p.now(&name)) {
            Some(v) => v.clone(),
            None => kind.read(read_u64(field + at.default)?)?,
        };
        let now = if own { kind.read(read_u64(accessor + at.accessor_value)?)? } else { without.clone() };
        let fields = &mut *lister.fields;
        fields.plain.push((name, without));
        fields.now.push(now);
        Some(())
    };
    let _ = read();
    0
}

unsafe extern "C" fn list_inner(visitor: u64, field: u64) -> u64 {
    let Some(at) = AT.get() else { return 0 };
    let lister = &*(visitor as *const Lister);
    let read = || {
        let name = read_cstr(read_u64(field + at.name)?, 0x100)?;
        let object = read_u64(field + at.object)?;
        let mut fields = TypedParam(object).fields(lister.parent.and_then(|p| p.under(&name)));
        if read_u64(read_u64(object)? + at.read_slot)? == in_main(at.objects.read) as u64 {
            let entries = Entries::of(object, &at.objects)?;
            fields.entries = (0..entries.count).map(|i| Some(TypedParam(entries.object(i)?).fields(None))).collect::<Option<_>>()?;
        }
        (*lister.fields).inner.push((name, fields));
        Some(())
    };
    let _ = read();
    0
}

/// The documents objects were read from here, by the object: its text fields point into them, so they stay.
static DOCUMENTS: Mutex<BTreeMap<u64, &'static mut [u8]>> = Mutex::new(BTreeMap::new());

/// `document` where it can stay: over the last one of the object where only values differ (the strings, before the root, and
/// the size are the same), else in memory of its own.
fn keep(object: u64, document: Vec<u8>) -> &'static [u8] {
    let mut all = DOCUMENTS.lock().unwrap();
    let root = document.get(12..16).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    match all.get_mut(&object) {
        Some(last) if last.len() == document.len() && last.get(..root) == document.get(..root) => last.copy_from_slice(&document),
        _ => {
            all.insert(object, Box::leak(document.into_boxed_slice()));
        }
    }
    let kept = &all[&object];
    // SAFETY: leaked, and written again only by the next edit, on this same thread.
    unsafe { std::slice::from_raw_parts(kept.as_ptr(), kept.len()) }
}

// Added methods.
impl TypedParam {
    /// Whether the version's objects can be read again.
    pub fn can_read_again() -> bool {
        AT.get().is_some()
    }

    /// Whether its class is read through its visits. The method table of one that reads itself need not have them.
    fn is_visited(self) -> bool {
        let read = |at: &At| Some(read_u64(read_u64(self.0)? + at.read_slot)? == in_main(at.read) as u64);
        AT.get().and_then(read).unwrap_or(false)
    }

    /// Has the object show `visitor` its fields.
    fn visit(self, slot: u64, visitor: u64) -> Option<()> {
        // SAFETY: the object's own visit of its fields, with a visitor on the stack as the game's read has them.
        unsafe { crate::guest::call(read_u64(read_u64(self.0)? + slot)? as usize, &[self.0, visitor]) };
        Some(())
    }

    /// Has the game read the object's fields again from `document`, as `file` (the game's object for the file): its plain ones,
    /// and those of the objects and lists in it; not the files it names. Whether all of it was taken. On the game's main thread.
    pub fn read_again(self, document: Vec<u8>, file: &u64) -> bool {
        if !self.is_visited() {
            return false;
        }
        let document = keep(self.0, document);
        let whole = Cell::new(true);
        let reader = Reader { vtable: 0, node: std::ptr::null(), file, document, whole: &whole };
        ByamlIter::new(document).ok().and_then(|iter| self.read_fields(&reader, &iter)).is_some() && whole.get()
    }

    /// The part of `read_again` for this object: its fields are under `iter`.
    fn read_fields(self, of: &Reader, iter: &ByamlIter) -> Option<()> {
        let at = AT.get()?;
        if !self.is_visited() || !iter.is_type_hash().ok()? {
            return None;
        }
        let node = Node::new(of.document, iter)?;
        for (class, slot) in [(in_main(at.reader) as u64, at.visit_plain), (INNER.load(Ordering::Relaxed) as u64, at.visit_inner)] {
            if class != 0 {
                self.visit(slot, &Reader { vtable: class, node: &node, ..*of } as *const Reader as u64)?;
            }
        }
        Some(())
    }

    /// The fields its class has; `parent`: those of the object it takes values from. On the game's main thread.
    pub fn fields(self, parent: Option<&Fields>) -> Fields {
        let mut fields = Fields::default();
        let Some(at) = AT.get().filter(|_| self.is_visited()) else { return fields };
        for (class, slot) in [(&LIST_PLAIN, at.visit_plain), (&LIST_INNER, at.visit_inner)] {
            let class = class.load(Ordering::Relaxed) as u64;
            if class != 0 {
                self.visit(slot, &Lister { vtable: class, fields: &mut fields, parent } as *const Lister as u64);
            }
        }
        fields
    }
}

/// How a version's parameter objects are laid out (functions and classes: main + offset).
pub struct At {
    /// The virtual function that reads an object from a document (also a field's and a list's), and the one most classes have
    /// there: it goes through the visits below.
    pub read_slot: u64,
    pub read: usize,
    /// The class (its vtable) of the game's reader of plain fields.
    pub reader: usize,
    /// The virtual functions that show a visitor the plain fields, and the objects inside.
    pub visit_plain: u64,
    pub visit_inner: u64,
    /// What a visitor is shown: the field's name, the pointer to its flags (bit 0: the file has its own value; bit 1: an
    /// inner object copied from the parent's), the object inside or a plain field's accessor, and the class's value for it.
    pub name: u64,
    pub flags: u64,
    pub object: u64,
    pub default: u64,
    /// Where an accessor has the pointer to the value, and the type each accessor's read is of.
    pub accessor_value: u64,
    pub kinds: &'static [(usize, Kind)],
    /// A list of parameter objects, and one of plain values, with the virtual function that reads one entry of it.
    pub objects: List,
    pub values: List,
    pub read_value_slot: u64,
}

/// A list: its read, its count (u32) and its entries (the pointer to the first).
pub struct List {
    pub read: usize,
    pub count: u64,
    pub entries: u64,
}

pub static AT: Given<At> = Given::new();
