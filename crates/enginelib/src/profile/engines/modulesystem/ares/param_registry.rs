// The game's registry of parameter files: a file named by reference ("?Component/X/Name.<type>.bgyml", or "Work/..." with
// ".gyml", as a file's $parent names its parent) is cut into its name and type and found among the files the game keeps,
// loaded if it has none, and handed out counted. The game's own path for a file is its name, its type and ".bgyml".

use std::collections::BTreeSet;
use std::sync::Mutex;

use crate::guest::memory::{read_cstr, read_u64};
use crate::profile::given::in_main;
use crate::profile::engines::modulesystem::pp::typed_param::{Fields, TypedParam};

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
        Self::chain_of(self.object())
    }

    /// `chain` of the game's object for a file.
    pub fn chain_of(mut object: u64) -> Vec<String> {
        let Some(at) = AT.get() else { return Vec::new() };
        let mut paths = Vec::new();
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

/// Is told of each file (its path, the game's object for it) the game read again: a system that copied it copies it again.
pub static TAKEN: crate::profile::given::Given<fn(&str, u64)> = crate::profile::given::Given::new();

/// The files `show` gave the game last that it did not take all of: it has none of that name loaded, its class
/// reads itself, or a list of it has got longer or shorter.
static NOT_SHOWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Has the game read the parameter file `path`, changed to `doc`, into its own copy of the file, where it can.
pub fn show(path: &str, doc: Vec<u8>) {
    if !TypedParam::can_read_again() {
        return;
    }
    let reference = format!("?{path}");
    crate::profile::game_thread::post(move || {
        let file = ParamFile::open(&reference);
        let shown = file.as_ref().is_some_and(|f| f.read_again(doc));
        if let (Some(file), Some(taken)) = (&file, TAKEN.get()) {
            taken(&reference[1..], file.object());
        }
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

impl ParamFile {
    fn content(object: u64) -> Option<TypedParam> {
        read_u64(object + AT.get()?.content).filter(|&c| c != 0).map(TypedParam)
    }

    /// Has the game read the file's values again from `document`, into the object everything made from the file shares.
    /// Whether it took all of them. On the game's main thread.
    pub fn read_again(&self, document: Vec<u8>) -> bool {
        Self::content(self.object()).is_some_and(|c| c.read_again(document, &self.object()))
    }

    /// The fields the class has of the file whose game object is `object`, and of those it takes values from, nearest first;
    /// each with what it is where its file does not set it. On the game's main thread.
    pub fn fields_of(mut object: u64) -> Vec<Fields> {
        let Some(at) = AT.get() else { return Vec::new() };
        let mut chain = Vec::new();
        while let Some(content) = Self::content(object).filter(|c| !chain.contains(c)) {
            chain.push(content);
            object = read_u64(content.0 + at.parent).unwrap_or(0);
        }
        let mut fields: Vec<Fields> = Vec::new();
        for content in chain.iter().rev() {
            fields.push(content.fields(fields.last()));
        }
        fields.reverse();
        fields
    }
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
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
