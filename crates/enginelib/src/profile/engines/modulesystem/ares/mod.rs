// ares, the engine's file resources. A handle is loaded by the file's path; the resource system finds the file (a mod's in
// place of the game's), decompresses it with the dictionary it was compressed with, and keeps it while any handle holds
// it, and a while after.

pub mod resource_size_table;
pub mod zs_dic;

use crate::guest::memory::read_u64;

/// Who loads, as the resource system lists it.
const REQUESTER: &std::ffi::CStr = c"MapEditor";
/// What the editor's files are aligned to, as the scene setup asks for its.
const ALIGNMENT: u32 = 0x2000;

/// A loaded file, held until dropped.
pub struct Handle {
    /// The game's handle: it keeps a pointer into the resource system, so it does not move.
    raw: Box<[u64; 8]>,
    resource: u64,
}

// The game's handle is let go of with the game's function; nothing in it belongs to the thread that loaded it.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    /// Loads the file at `path` (RomFS-relative, without ".zs"). On the game's main thread, as its tools load.
    pub fn load(path: &str) -> Option<Handle> {
        let at = AT.get()?;
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        let text = std::ffi::CString::new(path).ok()?;
        let name: [u64; 2] = [text.as_ptr() as u64, path.len() as u64 + 1];
        let mut arg = vec![0u8; at.arg_size];
        arg[..8].copy_from_slice(&(read_u64(base + at.arg_vtable as u64)? + 0x10).to_le_bytes());
        for &(at, bytes) in at.arg_fill {
            arg[at..at + bytes.len()].copy_from_slice(bytes);
        }
        arg[at.arg_name..at.arg_name + 8].copy_from_slice(&(REQUESTER.as_ptr() as u64).to_le_bytes());
        arg[at.arg_alignment..at.arg_alignment + 4].copy_from_slice(&ALIGNMENT.to_le_bytes());
        arg[at.arg_heap..at.arg_heap + 8].copy_from_slice(&read_u64(base + at.heap as u64)?.to_le_bytes());
        let mut raw = Box::new([0u64; 8]);
        raw[0] = 1;
        let mut status = -1i32;
        // SAFETY: the game's load, with a handle, path and argument laid out as its own callers lay them out.
        let resource = unsafe {
            crate::guest::call(
                (base + at.load as u64) as usize,
                &[raw.as_mut_ptr() as u64, name.as_ptr() as u64, arg.as_ptr() as u64, &mut status as *mut i32 as u64],
            )
        };
        let handle = Handle { raw, resource };
        (resource != 0).then_some(handle)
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
    pub fn archive(&self) -> Option<crate::profile::libs::sead_archive_res::ArchiveRes<'_>> {
        let a = AT.get()?;
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        // SAFETY: the game's cast of a resource it loaded.
        let archive = unsafe { crate::guest::call((base + a.archive as u64) as usize, &[self.resource]) };
        crate::profile::libs::sead_archive_res::ArchiveRes::new(archive)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let Some(a) = AT.get() else { return };
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        // SAFETY: the game's release of the handle it loaded.
        unsafe { crate::guest::call((base + a.release as u64) as usize, &[self.raw.as_mut_ptr() as u64]) };
    }
}

/// Where a version of the game keeps its functions (main + offset), a resource's members and its load argument's.
pub struct At {
    /// Loads a handle: (handle, path, load argument, status out) -> resource.
    pub load: usize,
    /// Lets a handle go.
    pub release: usize,
    /// The archive resource the resource is, or 0.
    pub archive: usize,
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
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
