// sead::ArchiveRes, an archive resource: its files by path or by number, through its own methods.

use std::marker::PhantomData;
use std::sync::OnceLock;

use crate::guest::memory::{read_u32, read_u64};

/// Where a version of sead keeps what this reads, given by the game's profile: the methods (vtable offsets) and the count.
pub struct Layout {
    pub get_file: u64,
    pub try_get_file_path: u64,
    pub file_count: u64,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// An archive, borrowed from the resource that holds it.
pub struct ArchiveRes<'a> {
    this: u64,
    held: PhantomData<&'a ()>,
}

/// sead's SafeString as the methods take it: the text first.
#[repr(C)]
struct SafeString {
    text: *const std::ffi::c_char,
    size: u64,
}

impl<'a> ArchiveRes<'a> {
    pub(crate) fn new(this: u64) -> Option<Self> {
        (this != 0 && LAYOUT.get().is_some()).then_some(ArchiveRes { this, held: PhantomData })
    }

    fn method(&self, offset: u64) -> Option<usize> {
        read_u64(read_u64(self.this)? + offset).map(|m| m as usize)
    }

    /// The file at `path`.
    pub fn get_file(&self, path: &str) -> Option<&'a [u8]> {
        let text = std::ffi::CString::new(path).ok()?;
        let name = SafeString { text: text.as_ptr(), size: path.len() as u64 + 1 };
        let mut info = [0u32; 2];
        let get = self.method(LAYOUT.get()?.get_file)?;
        // SAFETY: the archive's getFileImpl_, given a path and the file info it fills in.
        let data = unsafe { crate::guest::call(get, &[self.this, &name as *const SafeString as u64, info.as_mut_ptr() as u64]) };
        // SAFETY: the file's bytes in the archive, which lives as long as its resource.
        (data != 0).then(|| unsafe { std::slice::from_raw_parts(data as *const u8, info[1] as usize) })
    }

    pub fn file_count(&self) -> usize {
        LAYOUT.get().and_then(|l| read_u32(self.this + l.file_count)).unwrap_or(0) as usize
    }

    /// The path of file `index`.
    pub fn file_path(&self, index: usize) -> Option<String> {
        let mut out = SafeString { text: std::ptr::null(), size: 0 };
        let get = self.method(LAYOUT.get()?.try_get_file_path)?;
        // SAFETY: the archive's tryGetFilePathImpl_, which points `out` at the name in the archive.
        let found = unsafe { crate::guest::call(get, &[self.this, &mut out as *mut SafeString as u64, index as u64]) };
        (found & 1 != 0 && !out.text.is_null())
            // SAFETY: a NUL-terminated name in the archive.
            .then(|| unsafe { std::ffi::CStr::from_ptr(out.text) }.to_string_lossy().into_owned())
    }
}
