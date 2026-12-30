// The game's registry of parameter files: a file named by reference ("?Component/X/Name.<type>.bgyml", or "Work/..." with
// ".gyml", as a file's $parent names its parent) is cut into its name and type and found among the files the game keeps,
// loaded if it has none, and handed out counted. The game's own path for a file is its name, its type and ".bgyml".

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::guest::memory::{read_cstr, read_u64};
use crate::profile::given::in_main;
use crate::profile::libs::byaml::iter::ByamlIter;

/// A parameter file the registry handed out, held until dropped.
pub struct ParamFile {
    /// The counted reference the game's lookup fills and its release reads.
    holder: Box<u64>,
}

// The reference is let go of with the game's function; nothing in it belongs to the thread that took it.
unsafe impl Send for ParamFile {}

impl ParamFile {
    /// The file `reference` names, on a game thread. None where the version has no registry, or the game has no such file.
    pub fn open(reference: &str) -> Option<ParamFile> {
        let at = AT.get()?;
        let text = std::ffi::CString::new(reference).ok()?;
        let name = text.as_ptr() as u64;
        let mut file = ParamFile { holder: Box::new(0) };
        let registry = read_u64(in_main(at.registry))?;
        // SAFETY: the game's lookup, which constructs the counted reference where its caller says (x8), given its registry
        // and a pointer to the name, as its callers pass them.
        unsafe { crate::guest::call_into(in_main(at.by_reference) as usize, &mut *file.holder as *mut u64 as u64, &[registry, &name as *const u64 as u64]) };
        (*file.holder != 0).then_some(file)
    }

    /// The game's object for the file.
    pub fn object(&self) -> u64 {
        *self.holder
    }

    /// The path in a pack of the file whose game object is `object`, built as the game builds it (name, type, ".bgyml").
    fn path_of(object: u64) -> Option<String> {
        let at = AT.get()?;
        match at.path_of {
            PathOf::Function(function) => {
                let mut text = [0u8; 0x100];
                // The game's text buffer: its address and its size.
                let mut buffer: [u64; 2] = [text.as_mut_ptr() as u64, 0x100];
                // SAFETY: the game's formatter of a parameter file's path, with the file and a text buffer.
                unsafe { crate::guest::call(in_main(function) as usize, &[object, buffer.as_mut_ptr() as u64]) };
                let end = text.iter().position(|&b| b == 0)?;
                std::str::from_utf8(&text[..end]).ok().map(str::to_string)
            }
            PathOf::Parts { name, type_slot } => {
                let content = read_u64(object + at.content)?;
                let function = read_u64(read_u64(content)? + type_slot)?;
                // SAFETY: the content's type name, a virtual function of no other argument.
                let kind = unsafe { crate::guest::call(function as usize, &[content]) };
                Some(format!("{}.{}.bgyml", read_cstr(read_u64(object + name)?, 0x100)?, read_cstr(kind, 0x100)?))
            }
        }
    }

    /// The paths of the file and of the files it takes values from ($parent, which the game resolved when it loaded the
    /// file: its content keeps the parent's object), nearest first.
    pub fn chain(&self) -> Vec<String> {
        let Some(at) = AT.get() else { return Vec::new() };
        let mut paths = Vec::new();
        let mut object = self.object();
        while object != 0 {
            let Some(path) = Self::path_of(object) else { break };
            // The game's parameter files have no cycles, but a read of one that is not should end.
            if paths.contains(&path) {
                break;
            }
            paths.push(path);
            object = read_u64(object + at.content).and_then(|c| read_u64(c + at.parent)).unwrap_or(0);
        }
        paths
    }
}

/// The files `show` gave the game last that it did not take: it has none of that name loaded, or its class reads itself.
static NOT_SHOWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Has the game read the parameter file `path`, changed to `doc`, into its own copy of the file, where it can.
pub fn show(path: &str, doc: Vec<u8>) {
    if !ParamFile::can_read_again() {
        return;
    }
    let reference = format!("?{path}");
    crate::profile::game_thread::post(move || {
        let shown = ParamFile::open(&reference).is_some_and(|f| f.read_again(doc));
        let mut not_shown = NOT_SHOWN.lock().unwrap();
        if shown {
            not_shown.remove(&reference[1..]);
        } else {
            not_shown.insert(reference[1..].to_string());
        }
    });
}

/// Whether the game did not take the file `path` when it was last changed.
pub fn not_shown(path: &str) -> bool {
    NOT_SHOWN.lock().unwrap().contains(path)
}

impl Drop for ParamFile {
    fn drop(&mut self) {
        let Some(a) = AT.get() else { return };
        // SAFETY: the game's release of the reference it filled.
        unsafe { crate::guest::call(in_main(a.release) as usize, &[&mut *self.holder as *mut u64 as u64]) };
    }
}

/// The game's reader of an object's plain fields, as its read of a file lays it out: its class, the document's node and
/// the file it names in its warnings. The game's visitors of inner objects are this shape too; ours adds the document.
#[repr(C)]
struct Reader<'a> {
    vtable: u64,
    node: *const Node,
    file: *const u64,
    document: &'a [u8],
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

/// Our visitor's class: its only method the game calls, `inner`.
static INNER: AtomicUsize = AtomicUsize::new(0);

/// Sets reading a changed document into a live file up, before the game's code runs.
#[cfg(nx_runtime)]
pub fn install(mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    let method = mem_space.make_hle_trampoline(crate::hle!(inner(_, _))) as usize;
    INNER.store(Box::leak(Box::new([method])).as_ptr() as usize, Ordering::Relaxed);
}

/// An object inside a parameter object: read from the dictionary under its name. One the document does not name, or keeps
/// as a list, stays as it is.
#[cfg(nx_runtime)]
unsafe extern "C" fn inner(visitor: u64, field: u64) -> u64 {
    let Some(at) = AT.get().and_then(|a| a.fields.as_ref()) else { return 0 };
    let reader = &*(visitor as *const Reader);
    let node = &*reader.node;
    let read = || {
        let name = read_cstr(read_u64(field + at.name)?, 0x100)?;
        let iter = ByamlIter::at(reader.document, node.node as u32 as usize).ok()?.try_get_iter_by_key(&name).ok()??;
        if !iter.is_type_hash().ok()? {
            return None;
        }
        let (object, flags) = (read_u64(field + at.inner)?, read_u64(field + at.flags)?);
        read_fields(object, reader.document, &iter, &*reader.file)?;
        // The file has a value of its own for it, as the game's reader marks one it found.
        let f = flags as *mut u8;
        *f = *f & !2 | 1;
        Some(())
    };
    let _ = read();
    0
}

/// Has the game read an object's plain fields, and those of the objects in it, from the document. Not an object whose class
/// reads itself: its method table need not have the visits.
fn read_fields(object: u64, document: &[u8], iter: &ByamlIter, file: &u64) -> Option<()> {
    let at = AT.get()?.fields.as_ref()?;
    let node = Node::new(document, iter)?;
    let vtable = read_u64(object)?;
    if read_u64(vtable + at.read_slot)? != in_main(at.read) as u64 {
        return None;
    }
    for (class, slot) in [(in_main(at.reader) as u64, at.visit_plain), (INNER.load(Ordering::Relaxed) as u64, at.visit_inner)] {
        if class == 0 {
            continue;
        }
        let reader = Reader { vtable: class, node: &node, file, document };
        // SAFETY: the object's own visit of its fields, with the game's reader (or ours of its shape), both on the stack
        // as the game's read has them.
        unsafe { crate::guest::call(read_u64(vtable + slot)? as usize, &[object, &reader as *const Reader as u64]) };
    }
    Some(())
}

/// The documents files were read from here, by the content: its text fields point into them, so they stay.
static DOCUMENTS: Mutex<BTreeMap<u64, &'static mut [u8]>> = Mutex::new(BTreeMap::new());

/// `document` where it can stay: over the last one of the file where only values differ (the strings, before the root, and
/// the size are the same), else in memory of its own.
fn keep(content: u64, document: Vec<u8>) -> &'static [u8] {
    let mut all = DOCUMENTS.lock().unwrap();
    let root = document.get(12..16).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    match all.get_mut(&content) {
        Some(last) if last.len() == document.len() && last.get(..root) == document.get(..root) => last.copy_from_slice(&document),
        _ => {
            all.insert(content, Box::leak(document.into_boxed_slice()));
        }
    }
    let kept = &all[&content];
    // SAFETY: leaked, and written again only by the next edit, on this same thread.
    unsafe { std::slice::from_raw_parts(kept.as_ptr(), kept.len()) }
}

impl ParamFile {
    /// Has the game read the file's values again from `document`, into the object everything made from the file shares:
    /// its plain fields and those of the objects in it, not its lists or the files it names. On the game's main thread.
    pub fn read_again(&self, document: Vec<u8>) -> bool {
        let Some(at) = AT.get().filter(|a| a.fields.is_some()) else { return false };
        let Some(content) = read_u64(self.object() + at.content).filter(|&c| c != 0) else { return false };
        let document = keep(content, document);
        ByamlIter::new(document).ok().and_then(|iter| read_fields(content, document, &iter, &self.object())).is_some()
    }

    /// Whether the version can.
    pub fn can_read_again() -> bool {
        AT.get().is_some_and(|a| a.fields.is_some())
    }
}

/// How a parameter object's fields are visited.
pub struct Fields {
    /// The parameter object's virtual function that reads it from a document, and the one most classes have there: it goes
    /// through the visits below.
    pub read_slot: u64,
    pub read: usize,
    /// The class (its vtable) of the game's reader of plain fields.
    pub reader: usize,
    /// The parameter object's virtual functions that show a visitor its plain fields, and the objects in it.
    pub visit_plain: u64,
    pub visit_inner: u64,
    /// What a visitor is shown: the field's name, the pointer to its flags (bit 0: the file has its own value; bit 1: an
    /// inner object copied from the parent's) and the object inside.
    pub name: u64,
    pub flags: u64,
    pub inner: u64,
}

/// How a version makes a file's path.
pub enum PathOf {
    /// A function of the game's: (file, text buffer).
    Function(usize),
    /// The game formats the file's name (the text pointer at `name` in the file) and the type its content names (the
    /// content's virtual function at `type_slot`) itself, with ".bgyml".
    Parts { name: u64, type_slot: u64 },
}

/// Where a version keeps them (main + offset).
pub struct At {
    /// The static holding the registry.
    pub registry: usize,
    /// Finds a file by reference: (counted reference out, registry, pointer to the reference's text).
    pub by_reference: usize,
    /// Lets a counted reference go.
    pub release: usize,
    /// How a file's path is made.
    pub path_of: PathOf,
    /// A file's content (its member in the file), and the member of the content that holds the parent file.
    pub content: u64,
    pub parent: u64,
    /// How its fields are visited, where the version's are known.
    pub fields: Option<Fields>,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
