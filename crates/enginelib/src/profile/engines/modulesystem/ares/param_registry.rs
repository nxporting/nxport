// The game's registry of parameter files: a file named by reference ("?Component/X/Name.<type>.bgyml", or "Work/..." with
// ".gyml", as a file's $parent names its parent) is cut into its name and type and found among the files the game keeps,
// loaded if it has none, and handed out counted. The game's own path for a file is its name, its type and ".bgyml".

use crate::guest::memory::{read_cstr, read_u64};
use crate::profile::given::in_main;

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

impl Drop for ParamFile {
    fn drop(&mut self) {
        let Some(a) = AT.get() else { return };
        // SAFETY: the game's release of the reference it filled.
        unsafe { crate::guest::call(in_main(a.release) as usize, &[&mut *self.holder as *mut u64 as u64]) };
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
