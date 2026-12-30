// ares::Handle: a handle on one of the engine's file resources. A handle is loaded by the file's path; the resource system finds the file (a mod's in
// place of the game's), decompresses it with the dictionary it was compressed with, and keeps it while any handle holds
// it, and a while after.

pub mod param_registry;
pub mod resource_size_table;
pub mod zs_dic;

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::in_main;

/// Who loads, as the resource system lists it.
const REQUESTER: &std::ffi::CStr = c"MapEditor";
/// What the editor's files are aligned to, as the scene setup asks for its.
const ALIGNMENT: u32 = 0x2000;

/// The resource system's table of the memory each file needs: how many, and for each the CRC32 of its path and the size,
/// sorted by the hash. The binary does not name the class that keeps it.
#[derive(Clone, Copy)]
pub struct SizeTable(u64);

impl SizeTable {
    /// The game's, from the static the resource system is kept in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?.sizes.as_ref()?;
        let system = read_u64(in_main(at.resource_system)).filter(|&m| m != 0)?;
        read_u64(system + at.resource_sizes).filter(|&t| t != 0).map(Self)
    }

    // Added methods.

    /// Has the game make room for `size` bytes when it loads `path`, at least. Returns whether it will.
    pub fn allow(&self, path: &str, size: u32) -> bool {
        let Some(at) = AT.get().and_then(|a| a.sizes.as_ref()) else { return false };
        let (Some(count), Some(sizes)) = (read_u32(self.0 + at.count), read_u64(self.0 + at.entries)) else { return false };
        let hash = crate::profile::libs::sead::hash_crc32::calc_hash(path.as_bytes());
        let (mut from, mut to) = (0, count as u64);
        while from < to {
            let middle = (from + to) / 2;
            let entry = sizes + middle * 8;
            let Some(h) = read_u32(entry) else { return false };
            if h == hash {
                return read_u32(entry + 4).is_some_and(|now| now >= size) || crate::guest::memory::write_u32(entry + 4, size);
            }
            if h < hash {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        false
    }
}

/// The load context of a resource built from one: its class, the file's name and its type (the game's layout).
struct Context {
    words: [u64; 3],
    _text: Box<[u8]>,
}

/// A parameter file's path as the game's loader cuts it: NUL at every dot, the type after the first.
pub struct ParameterFile {
    text: Box<[u8]>,
    kind: usize,
}

impl ParameterFile {
    /// `path` if it names a parameter file ("<name>.<type>.bgyml") and the version has such a loader.
    pub fn of(path: &str) -> Option<ParameterFile> {
        AT.get()?.context_vtable?;
        let mut copy = path.as_bytes().to_vec();
        let dots: Vec<usize> = copy.iter().enumerate().filter(|&(_, &b)| b == b'.').map(|(i, _)| i).collect();
        if dots.len() < 2 || !path.ends_with(".bgyml") {
            return None;
        }
        copy.push(0);
        for &d in &dots {
            copy[d] = 0;
        }
        Some(ParameterFile { text: copy.into_boxed_slice(), kind: dots[0] + 1 })
    }

    /// The type's name.
    pub fn type_name(&self) -> String {
        let t = &self.text[self.kind..];
        String::from_utf8_lossy(&t[..t.iter().position(|&b| b == 0).unwrap_or(t.len())]).into_owned()
    }

    /// Whether the game has the type registered: the lookup its resource builder makes (a search tree keyed by a 64-bit
    /// hash of the type's name); a type without an entry builds no content.
    pub fn registered(&self) -> bool {
        let Some(at) = AT.get().and_then(|a| a.type_registry) else { return true };
        const M: u64 = 0xc6a4a7935bd1e995;
        let name = &self.text[self.kind..];
        let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
        let mut h = (name.len() as u64).wrapping_mul(M) ^ 0xa9f63e6017234875;
        let mut blocks = name.chunks_exact(8);
        for b in &mut blocks {
            let mut k = u64::from_le_bytes(b.try_into().unwrap()).wrapping_mul(M);
            k ^= k >> 47;
            h = (h ^ k.wrapping_mul(M)).wrapping_mul(M);
        }
        let tail = blocks.remainder();
        if !tail.is_empty() {
            for (i, &b) in tail.iter().enumerate() {
                h ^= (b as u64) << (8 * i);
            }
            h = h.wrapping_mul(M);
        }
        h = (h ^ h >> 47).wrapping_mul(M);
        h ^= h >> 47;
        let Some(registry) = read_u64(in_main(at)).filter(|&r| r != 0) else { return false };
        let mut node = read_u64(registry + 8).unwrap_or(0);
        while node != 0 {
            let Some(key) = read_u64(node + 0x18) else { return false };
            if key == h {
                return true;
            }
            node = read_u64(node + if key < h { 8 } else { 0 }).unwrap_or(0);
        }
        false
    }
}

/// A loaded file, held until dropped.
pub struct Handle {
    /// The game's handle: it keeps a pointer into the resource system, so it does not move.
    raw: Box<[u64; 8]>,
    resource: u64,
    /// The load context the resource was built from; the game's entry keeps its address.
    _context: Option<Box<Context>>,
}

// The game's handle is let go of with the game's function; nothing in it belongs to the thread that loaded it.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    /// Loads the file at `path` (RomFS-relative, without ".zs"). On the game's main thread, as its tools load.
    pub fn load(path: &str) -> Option<Handle> {
        let at = AT.get()?;
        let text = std::ffi::CString::new(path).ok()?;
        let name: [u64; 2] = [text.as_ptr() as u64, path.len() as u64 + 1];
        let mut arg = vec![0u8; at.arg_size];
        arg[..8].copy_from_slice(&(read_u64(in_main(at.arg_vtable))? + 0x10).to_le_bytes());
        for &(at, bytes) in at.arg_fill {
            arg[at..at + bytes.len()].copy_from_slice(bytes);
        }
        arg[at.arg_name..at.arg_name + 8].copy_from_slice(&(REQUESTER.as_ptr() as u64).to_le_bytes());
        arg[at.arg_alignment..at.arg_alignment + 4].copy_from_slice(&ALIGNMENT.to_le_bytes());
        arg[at.arg_heap..at.arg_heap + 8].copy_from_slice(&read_u64(in_main(at.heap))?.to_le_bytes());
        // A file named "<name>.<type>.<ext>" is loaded with a context naming the file and its type, as the game's parameter
        // loader does: it cuts its own copy of the path at every dot, so the name is what precedes the first dot and the
        // type what follows it; resources built from a context read it.
        let context = match at.context_vtable.and_then(|vtable| ParameterFile::of(path).map(|f| (vtable, f))) {
            Some((vtable, file)) => {
                if !file.registered() {
                    return None;
                }
                Some(Box::new(Context { words: [in_main(vtable) as u64, file.text.as_ptr() as u64, file.text[file.kind..].as_ptr() as u64], _text: file.text }))
            }
            None => None,
        };
        if let Some(c) = &context {
            arg[at.arg_context..at.arg_context + 8].copy_from_slice(&(c.words.as_ptr() as u64).to_le_bytes());
        }
        let mut raw = Box::new([0u64; 8]);
        raw[0] = 1;
        if let Some(vtable) = at.handle_vtable {
            raw[2] = read_u64(in_main(vtable))? + 0x10;
        }
        let mut status = -1i32;
        // SAFETY: the game's load, with a handle, path and argument laid out as its own callers lay them out.
        let resource = unsafe {
            crate::guest::call(
                in_main(at.load) as usize,
                &[raw.as_mut_ptr() as u64, name.as_ptr() as u64, arg.as_ptr() as u64, &mut status as *mut i32 as u64],
            )
        };
        let handle = Handle { raw, resource, _context: context };
        (resource != 0).then_some(handle)
    }

    /// The resource, as the game's handle gives it.
    pub fn resource(&self) -> u64 {
        self.resource
    }

    /// The file's bytes, decompressed.
    pub fn data(&self) -> &[u8] {
        let Some(l) = AT.get() else { return &[] };
        let (data, size) = (read_u64(self.resource + l.resource_data).unwrap_or(0), self.size(l));
        if data == 0 {
            return &[];
        }
        // SAFETY: the resource's data, kept while this handle holds it.
        unsafe { std::slice::from_raw_parts(data as *const u8, size) }
    }

    fn size(&self, l: &At) -> usize {
        crate::guest::memory::read_u32(self.resource + l.resource_size).unwrap_or(0) as usize
    }

    /// The file as an archive, if it is one.
    pub fn archive(&self) -> Option<crate::profile::libs::sead::archive_res::ArchiveRes<'_>> {
        let archive = match AT.get()?.archive {
            // SAFETY: the game's cast of a resource it loaded.
            Archive::Cast(f) => unsafe { crate::guest::call(in_main(f) as usize, &[self.resource]) },
            Archive::Checked(type_info) => {
                // SAFETY: the class's static type info (made on first use), and the resource's own check against it
                // (its first virtual), as the game's code checks before it uses a resource as an archive.
                let derived = unsafe {
                    let info = crate::guest::call(in_main(type_info) as usize, &[]);
                    let check = read_u64(read_u64(self.resource)?)?;
                    crate::guest::call(check as usize, &[self.resource, info]) & 1 != 0
                };
                if derived { self.resource } else { 0 }
            }
        };
        crate::profile::libs::sead::archive_res::ArchiveRes::new(archive)
    }
}

/// A file of the game's (RomFS path, ".zs" or not) as an edit starts from it: as the mod last made it, else as the game
/// loads it (a mod's, else its own). The game's load is on its main thread.
pub(crate) fn file_to_edit(staged: &crate::horizon::fs::mod_writer::ModBuilder, project: &crate::horizon::fs::mod_writer::Project, path: &str) -> Option<Vec<u8>> {
    project.saved_source(staged, path).or_else(|| file(crate::horizon::fs::mod_writer::game_path(path)))
}

/// The bytes of the file at `path`, as the game loads it. On its main thread.
pub fn file(path: &str) -> Option<Vec<u8>> {
    Some(Handle::load(path)?.data().to_vec())
}

/// The bytes of `path` in the archive at `archive`, as the game loads it. On its main thread.
pub fn file_in_archive(archive: &str, path: &str) -> Option<Vec<u8>> {
    Some(Handle::load(archive)?.archive()?.get_file(path)?.to_vec())
}

impl Drop for Handle {
    fn drop(&mut self) {
        let Some(a) = AT.get() else { return };
        // SAFETY: the game's release of the handle it loaded.
        unsafe { crate::guest::call(in_main(a.release) as usize, &[self.raw.as_mut_ptr() as u64]) };
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Loads a handle: (handle, path, load argument, status out) -> resource.
    pub load: usize,
    /// Lets a handle go.
    pub release: usize,
    /// The archive resource the resource is.
    pub archive: Archive,
    /// The handle's vtable (a pointer to it), where the game's handles are made with one.
    pub handle_vtable: Option<usize>,
    /// The load argument's vtable (a pointer to it), and the heap pointer it names.
    pub arg_vtable: usize,
    pub heap: usize,
    /// A resource: its data and size.
    pub resource_data: u64,
    pub resource_size: u64,
    /// The load argument: its size; its bytes as the game's own loads fill them (gsys's scene setup); where the
    /// requester's name, the alignment of the data and the heap go.
    pub arg_size: usize,
    pub arg_fill: &'static [(usize, &'static [u8])],
    pub arg_name: usize,
    pub arg_alignment: usize,
    pub arg_heap: usize,
    /// The load context's class vtable (main + offset) and where the load argument holds the context's address; where a
    /// game's parameter resources are built from one.
    pub context_vtable: Option<usize>,
    /// The static pointing at the registry of parameter types (main + offset), where the version has one.
    pub type_registry: Option<usize>,
    pub arg_context: usize,
    /// Its table of file sizes, where it is known.
    pub sizes: Option<SizesAt>,
}

/// How a version finds the archive resource a resource is.
pub enum Archive {
    /// Its cast function: (resource) -> the archive, or 0.
    Cast(usize),
    /// The archive class's type info function: the resource is the archive where its runtime type derives from it (the
    /// game checks inline).
    Checked(usize),
}

/// The resource system (the static pointer to it), and its table of file sizes (count, array).
pub struct SizesAt {
    pub resource_system: usize,
    pub resource_sizes: u64,
    pub count: u64,
    pub entries: u64,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
pub mod pack_catalog;
