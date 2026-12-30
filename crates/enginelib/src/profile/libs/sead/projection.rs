// sead::PerspectiveProjection: a projection made from a field of view and an aspect; its matrix is made again when it is
// marked dirty.

use crate::guest::memory::read_f32;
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

    /// Its near and far planes.
    pub fn near_far(&self) -> Option<(f32, f32)> {
        let at = AT.get()?;
        let (near, far) = (read_f32((self.0 + at.near) as u64)?, read_f32((self.0 + at.far) as u64)?);
        (near > 0.0 && far > near).then_some((near, far))
    }

    /// Sees as `other` does from now on.
    /// # Safety
    /// Both are live projections, between two frames.
    pub unsafe fn take(&self, other: PerspectiveProjection) {
        let Some(at) = AT.get() else { return };
        std::ptr::copy_nonoverlapping((other.0 + at.made_of.start) as *const u8, (self.0 + at.made_of.start) as *mut u8, at.made_of.len());
        self.mark_dirty();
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
    pub near: usize,
    pub far: usize,
    /// What it is made of: near to its offset.
    pub made_of: std::ops::Range<usize>,
}

pub static AT: Given<At> = Given::new();
