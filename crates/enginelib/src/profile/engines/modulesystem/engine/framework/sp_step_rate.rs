// engine::framework: slow motion (SpStepRate). How fast time goes for each group of things is in a table of the game's, by
// type of slow motion (HitStop, Bow, EventSlow1, ...); of those asked for, the slowest goes. The binary does not name the
// manager's class.

use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;

/// The game's slow-motion manager.
#[derive(Clone, Copy)]
pub struct Manager(u64);

/// One type of slow motion: its name, whether it is asked for, and how fast time goes for each group of things.
#[derive(Clone, Copy)]
#[repr(C)]
struct Type {
    name: u64,
    /// Asked for while this is not 0 (the top bits are for how many frames yet, where it is for some).
    asked: u32,
    rates: [f32; 16],
    _end: u32,
}

impl Manager {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        read_u64(base + at.instance as u64).and_then(read_u64).filter(|&m| m != 0).map(Self)
    }

    // Its members.

    fn types(&self) -> Option<&[Type]> {
        let m = &AT.get()?.members;
        let (count, first) = (read_u32(self.0 + m.type_count)?.min(64) as usize, read_u64(self.0 + m.types)?);
        // SAFETY: the game's array of `count` types, never changed or let go of once made.
        Some(unsafe { std::slice::from_raw_parts(first as *const Type, count) })
    }

    // Added: what the development build had.

    /// Adds a type of slow motion named `name` (a string that lives as long as the game) in which everything goes at
    /// `rate`, if it is not there yet. (The game takes no rate of 0: it divides by it.)
    pub fn add_type(&self, name: &'static CStr, rate: f32) -> Option<()> {
        let types = self.types()?;
        if types.iter().any(|t| t.name == name.as_ptr() as u64) {
            return Some(());
        }
        let mut more = types.to_vec();
        more.push(Type { name: name.as_ptr() as u64, asked: 0, rates: [rate; 16], _end: 0 });
        let more = more.leak();
        let m = &AT.get()?.members;
        // SAFETY: the game's own fields, written whole. It looks through them on other threads: never past the end of either.
        unsafe {
            (*((self.0 + m.types) as *const AtomicU64)).store(more.as_ptr() as u64, Ordering::SeqCst);
            (*((self.0 + m.type_count) as *const AtomicU32)).store(more.len() as u32, Ordering::SeqCst);
        }
        Some(())
    }

    /// Asks for the type named `name`, or asks no more.
    pub fn ask(&self, name: &'static CStr, on: bool) -> Option<()> {
        let t = self.types()?.iter().find(|t| t.name == name.as_ptr() as u64)?;
        // SAFETY: the type's field, as the game sets it.
        unsafe { (*(&t.asked as *const u32 as *const AtomicU32)).store(on as u32, Ordering::SeqCst) };
        Some(())
    }
}

// Modified: none.

/// Where a version of the game keeps it (main + offset of the pointer to the static), and its members.
pub struct At {
    pub instance: usize,
    pub members: Members,
}

pub struct Members {
    pub type_count: u64,
    pub types: u64,
}

pub static AT: Given<At> = Given::new();
