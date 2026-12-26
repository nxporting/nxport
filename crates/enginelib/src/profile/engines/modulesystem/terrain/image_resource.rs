// A tile's image resource: what the game loads of one file of terrain data (a height map, a material map) into texture
// memory. It keeps a view of each level of that memory, which the game's CPU code reads (the ground-height query) and the
// terrain is drawn from.

use crate::guest::memory::{read_f32, read_u8};
use crate::profile::given::Given;

/// An image resource.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageResource(pub u64);

/// The memory of one level of an image: a square of texels with a border on all four sides, which the neighbouring tiles
/// share.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Where the first texel is, the bytes from one row to the next and from one texel to the next.
    pub memory: u64,
    pub pitch: u32,
    pub stride: u32,
    /// The texels across and down, and those of them that the tile covers (the rest is the border).
    pub width: u32,
    pub height: u32,
    pub inner_width: u32,
    pub inner_height: u32,
    /// The border as a fraction of the covered texels.
    pub border: [f32; 2],
}

impl ImageResource {
    /// The view of `level`.
    pub fn view(&self, level: u32) -> Option<View> {
        let at = AT.get()?;
        let v = self.0 + at.views + u64::from(level) * at.view_size;
        let u16_at = |o: u64| Some(u32::from(u16::from_le_bytes([read_u8(v + o)?, read_u8(v + o + 1)?])));
        Some(View {
            memory: crate::guest::memory::read_u64(v + at.view_memory).filter(|&m| m != 0)?,
            pitch: u16_at(at.view_pitch)?,
            stride: u32::from(read_u8(v + at.view_stride)?),
            width: u16_at(at.view_width)?,
            height: u16_at(at.view_width + 2)?,
            inner_width: u16_at(at.view_inner)?,
            inner_height: u16_at(at.view_inner + 2)?,
            border: [read_f32(v + at.view_border)?, read_f32(v + at.view_border + 4)?],
        })
    }

    /// How many levels the image has.
    pub fn levels(&self) -> Option<u32> {
        read_u8(self.0 + AT.get()?.views).map(u32::from)
    }
}

/// Where a version keeps it: its members.
pub struct At {
    /// The list of views: where it starts, and the size of a view. The first byte of the list is the count of levels.
    pub views: u64,
    pub view_size: u64,
    /// A view's members: its memory, the row pitch (u16), the texel stride (u8), the size (u16 each, across and down), the
    /// covered size (the same) and the border fractions (f32 each).
    pub view_memory: u64,
    pub view_pitch: u64,
    pub view_stride: u64,
    pub view_width: u64,
    pub view_inner: u64,
    pub view_border: u64,
}

pub static AT: Given<At> = Given::new();
