// sead::PerspectiveProjection: a projection made from a field of view and an aspect; its matrix is made again when it is
// marked dirty.

use crate::profile::given::Given;

/// A sead::PerspectiveProjection.
#[derive(Clone, Copy)]
pub struct PerspectiveProjection(pub usize);

impl PerspectiveProjection {
    // Members.

    /// Where its aspect is.
    pub fn aspect(&self) -> Option<*mut f32> {
        Some((self.0 + AT.get()?.aspect) as *mut f32)
    }

    /// Where its field of view is: fovy, then sin, cos and tan of fovy / 2.
    pub fn fovy(&self) -> Option<*mut [f32; 4]> {
        Some((self.0 + AT.get()?.fovy) as *mut [f32; 4])
    }

    /// The bytes it takes up to the end of its aspect.
    pub fn size(&self) -> usize {
        AT.get().map_or(0, |at| at.aspect + 4)
    }

    /// Has its matrix made again.
    /// # Safety
    /// It is a live projection.
    pub unsafe fn mark_dirty(&self) {
        if let Some(at) = AT.get() {
            *((self.0 + at.dirty) as *mut u8) = 1;
        }
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its matrix's dirty flag (a byte).
    pub dirty: usize,
    /// Its fovy (then sin, cos and tan of fovy / 2), and its aspect.
    pub fovy: usize,
    pub aspect: usize,
}

pub static AT: Given<At> = Given::new();
