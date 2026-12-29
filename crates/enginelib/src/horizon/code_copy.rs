// A copy of guest code as it was at one moment. Where the host can, its pages are the code's own until one side writes them.

use std::ops::{Deref, DerefMut};

#[cfg(nx_native)]
extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_remap(
        target: u32,
        addr: *mut u64,
        size: u64,
        mask: u64,
        flags: i32,
        src_task: u32,
        src: u64,
        copy: i32,
        cur: *mut i32,
        max: *mut i32,
        inherit: u32,
    ) -> i32;
    fn mach_vm_protect(task: u32, addr: u64, size: u64, set_max: i32, prot: i32) -> i32;
    fn mach_vm_deallocate(task: u32, addr: u64, size: u64) -> i32;
}

pub(super) enum CodeCopy {
    Bytes(Vec<u8>),
    /// Copy-on-write pages [map, map + map_size), of which [at, at + size) is the copy.
    #[cfg(nx_native)]
    Pages { map: u64, map_size: u64, at: usize, size: usize },
}

impl CodeCopy {
    /// # Safety
    /// [src, src + size) is readable.
    pub unsafe fn bytes(src: usize, size: usize) -> Self {
        CodeCopy::Bytes(std::slice::from_raw_parts(src as *const u8, size).to_vec())
    }

    /// # Safety
    /// [src, src + size) is readable, and so are the 16 KiB pages it is in.
    #[cfg(nx_native)]
    pub unsafe fn of(src: usize, size: usize) -> Self {
        const PAGE: usize = 0x4000;
        const ANYWHERE: i32 = 1;
        const INHERIT_NONE: u32 = 2;
        let start = src & !(PAGE - 1);
        let map_size = (((src + size + PAGE - 1) & !(PAGE - 1)) - start) as u64;
        let (mut map, mut cur, mut max) = (0u64, 0i32, 0i32);
        let task = mach_task_self_;
        if size == 0 || mach_vm_remap(task, &mut map, map_size, 0, ANYWHERE, task, start as u64, 1, &mut cur, &mut max, INHERIT_NONE) != 0 {
            return Self::bytes(src, size);
        }
        if mach_vm_protect(task, map, map_size, 0, libc::PROT_READ | libc::PROT_WRITE) != 0 {
            mach_vm_deallocate(task, map, map_size);
            return Self::bytes(src, size);
        }
        CodeCopy::Pages { map, map_size, at: map as usize + (src - start), size }
    }

    /// # Safety
    /// [src, src + size) is readable.
    #[cfg(not(nx_native))]
    pub unsafe fn of(src: usize, size: usize) -> Self {
        Self::bytes(src, size)
    }
}

impl Deref for CodeCopy {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            CodeCopy::Bytes(b) => b,
            // SAFETY: the mapping lives as long as self, and nothing else has its address.
            #[cfg(nx_native)]
            CodeCopy::Pages { at, size, .. } => unsafe { std::slice::from_raw_parts(*at as *const u8, *size) },
        }
    }
}

impl DerefMut for CodeCopy {
    fn deref_mut(&mut self) -> &mut [u8] {
        match self {
            CodeCopy::Bytes(b) => b,
            // SAFETY: as in deref; the pages were made writable.
            #[cfg(nx_native)]
            CodeCopy::Pages { at, size, .. } => unsafe { std::slice::from_raw_parts_mut(*at as *mut u8, *size) },
        }
    }
}

#[cfg(nx_native)]
impl Drop for CodeCopy {
    fn drop(&mut self) {
        if let CodeCopy::Pages { map, map_size, .. } = *self {
            // SAFETY: made by `of`, freed once.
            unsafe { mach_vm_deallocate(mach_task_self_, map, map_size) };
        }
    }
}

#[cfg(all(test, nx_native))]
mod tests {
    use super::*;

    #[test]
    fn a_copy_keeps_what_was_there_and_writes_stay_on_their_side() {
        const LEN: usize = 5 * 0x4000;
        unsafe {
            let p = libc::mmap(std::ptr::null_mut(), LEN, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0);
            assert_ne!(p, libc::MAP_FAILED);
            let code = std::slice::from_raw_parts_mut(p as *mut u8, LEN);
            code.iter_mut().enumerate().for_each(|(i, b)| *b = (i / 7) as u8);
            let was = code.to_vec();
            // Code is not writable but while it is patched.
            assert_eq!(libc::mprotect(p, LEN, libc::PROT_READ | libc::PROT_EXEC), 0);
            // From a 4 KiB page inside a host page.
            let (at, n) = (0x5000, 0x9123);
            let mut copy = CodeCopy::of(p as usize + at, n);
            assert!(matches!(copy, CodeCopy::Pages { .. }));
            assert_eq!(&copy[..], &was[at..at + n]);
            assert_eq!(libc::mprotect(p, LEN, libc::PROT_READ | libc::PROT_WRITE), 0);
            code[0x6000..0x6010].fill(0xee);
            assert_eq!(&copy[..], &was[at..at + n]);
            copy[0x4000..0x4010].fill(0xdd);
            assert_eq!(code[at + 0x4000..at + 0x4010], was[at + 0x4000..at + 0x4010]);
            assert!(copy[0x4000..0x4010].iter().all(|&b| b == 0xdd));
            drop(copy);
            assert_eq!(code[0x6000], 0xee);
            libc::munmap(p, LEN);
        }
    }
}
