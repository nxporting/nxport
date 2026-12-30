// nn::ui2d: layouts, their panes and their animations, as the profiles' hooks read and change them.

use crate::profile::given::Given;

/// A layout (nn::ui2d::Layout).
#[derive(Clone, Copy)]
pub struct Layout(pub usize);

/// A pane of a layout (nn::ui2d::Pane).
#[derive(Clone, Copy, PartialEq)]
pub struct Pane(pub usize);

impl Layout {
    // Members.

    /// Its root pane.
    pub fn root(&self) -> Option<Pane> {
        // SAFETY: the game's layout.
        Some(Pane(unsafe { *((self.0 + AT.get()?.layout_root) as *const usize) }))
    }

    /// Where its name is (a layout rebuilt at the same address has another).
    pub fn name_ptr(&self) -> Option<usize> {
        // SAFETY: the game's layout.
        Some(unsafe { *((self.0 + AT.get()?.layout_name) as *const usize) })
    }

    pub fn name(&self) -> &[u8] {
        // SAFETY: the game's string, NUL-terminated.
        self.name_ptr().map_or(&[], |p| unsafe { c_str(p, 64) })
    }

    /// Its animations' resources (each AnimTransform's ResAnimationBlock), in the order of its list.
    pub fn anim_resources(&self) -> Vec<usize> {
        let Some((head_at, link, resource)) = AT.get().and_then(|at| at.anim_list) else { return Vec::new() };
        let head = self.0 + head_at;
        let mut out = Vec::new();
        // SAFETY: the layout's list of its AnimTransforms (prev, next), each linked at `link`.
        let mut node = unsafe { *((head + 8) as *const usize) };
        while node != 0 && node != head && out.len() < 64 {
            out.push(unsafe { *((node - link + resource) as *const usize) });
            node = unsafe { *((node + 8) as *const usize) };
        }
        out
    }

    /// Its size (width, height in layout units).
    pub fn size(&self) -> Option<*mut [f32; 2]> {
        Some((self.0 + AT.get()?.layout_size) as *mut [f32; 2])
    }
}

impl Pane {
    // Members.

    pub fn name(&self) -> &[u8] {
        let Some(at) = AT.get() else { return &[] };
        // SAFETY: the pane's name, a NUL-terminated array of the pane's.
        unsafe { c_str(self.0 + at.pane_name, 24) }
    }

    /// The pane named `name` in the tree under this one (itself included).
    pub fn find(&self, name: &[u8]) -> Option<Pane> {
        if self.name() == name {
            return Some(*self);
        }
        // The list head of its children; a child's node is at child + 8, its next pointer at node + 8.
        let head = self.0 + AT.get()?.pane_children;
        // SAFETY: the game's list of the pane's children.
        let mut node = unsafe { *((head + 8) as *const usize) };
        while node != head && node != 0 {
            if let Some(p) = Pane(node - 8).find(name) {
                return Some(p);
            }
            node = unsafe { *((node + 8) as *const usize) };
        }
        None
    }

    /// Where its translation (x, y) and scale (x, y) are.
    pub fn translate(&self) -> Option<[usize; 2]> {
        let at = self.0 + AT.get()?.pane_translate;
        Some([at, at + 4])
    }

    /// Where its size (width, height in layout units) is, where the version gives it.
    pub fn size(&self) -> Option<[usize; 2]> {
        let at = self.0 + AT.get()?.pane_size?;
        Some([at, at + 4])
    }

    /// Its children, in their order.
    pub fn children(&self) -> Vec<Pane> {
        let Some(at) = AT.get() else { return Vec::new() };
        let head = self.0 + at.pane_children;
        let mut out = Vec::new();
        // SAFETY: the game's list of the pane's children (a child's node at child + 8, its next pointer at node + 8).
        let mut node = unsafe { *((head + 8) as *const usize) };
        while node != head && node != 0 && out.len() < 4096 {
            out.push(Pane(node - 8));
            node = unsafe { *((node + 8) as *const usize) };
        }
        out
    }

    pub fn scale(&self) -> Option<[usize; 2]> {
        let at = self.0 + AT.get()?.pane_scale;
        Some([at, at + 4])
    }

    /// Where its flags are: bit 0 visible, 0x10 its matrix to recalculate.
    pub fn flags(&self) -> Option<*mut u8> {
        Some((self.0 + AT.get()?.pane_flags) as *mut u8)
    }

    pub fn visible(&self) -> bool {
        // SAFETY: the pane's flags.
        self.flags().is_some_and(|f| unsafe { *f } & 1 != 0)
    }

    pub fn set_visible(&self, on: bool) {
        // SAFETY: the pane's flags, as the game sets them.
        if let Some(f) = self.flags() {
            unsafe { *f = (*f & !1) | on as u8 };
        }
    }

    /// Has its matrix recalculated (after its translation or scale changed).
    pub fn mark_dirty(&self) {
        // SAFETY: the pane's flags, as the game sets them.
        if let Some(f) = self.flags() {
            unsafe { *f |= FLAG_MTX_DIRTY };
        }
    }
}

const FLAG_MTX_DIRTY: u8 = 0x10;

/// A float a hook writes: the game's own value and what was last written over it.
pub(crate) struct Field {
    at: usize,
    base: f32,
    written: f32,
}

impl Field {
    pub(crate) unsafe fn new(at: usize) -> Field {
        let v = *(at as *const f32);
        Field { at, base: v, written: f32::NAN }
    }

    /// Writes f(base); returns whether the value changed. A value the game or an animation wrote since becomes the new
    /// base.
    pub(crate) unsafe fn set(&mut self, f: impl Fn(f32) -> f32) -> bool {
        let cur = *(self.at as *const f32);
        if cur.to_bits() != self.written.to_bits() {
            self.base = cur;
        }
        let v = f(self.base);
        self.written = v;
        if v.to_bits() == cur.to_bits() {
            return false;
        }
        *(self.at as *mut f32) = v;
        true
    }
}

/// A pane's visibility a hook overrides: the game's own value and what was last written.
pub(crate) struct Visibility {
    pane: Pane,
    base: bool,
    written: Option<bool>,
}

impl Visibility {
    pub(crate) fn new(pane: Pane) -> Visibility {
        Visibility { pane, base: pane.visible(), written: None }
    }

    /// Hides the pane, or leaves it as the game has it. A value the game wrote since becomes the new base.
    pub(crate) fn set(&mut self, hide: bool) {
        let cur = self.pane.visible();
        if self.written != Some(cur) {
            self.base = cur;
        }
        let v = self.base && !hide;
        self.written = Some(v);
        if v != cur {
            self.pane.set_visible(v);
        }
    }
}

/// The NUL-terminated string at `p`, at most `max` bytes (empty for a null pointer).
pub(crate) unsafe fn c_str<'a>(p: usize, max: usize) -> &'a [u8] {
    if p == 0 {
        return &[];
    }
    let s = std::slice::from_raw_parts(p as *const u8, max);
    &s[..s.iter().position(|&c| c == 0).unwrap_or(max)]
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub layout_root: usize,
    pub layout_name: usize,
    pub layout_size: usize,
    pub pane_translate: usize,
    pub pane_scale: usize,
    pub pane_flags: usize,
    pub pane_name: usize,
    pub pane_children: usize,
    /// Its size, where known.
    pub pane_size: Option<usize>,
    /// The layout's list of AnimTransforms (its head), where a transform is linked into it, and its resource; where known.
    pub anim_list: Option<(usize, usize, usize)>,
}

pub static AT: Given<At> = Given::new();
