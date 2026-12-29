// MaterialMapResource: the resource type of material maps (.mate). A texel is four bytes: the index of a material, the index
// of a second one, the weight of the second (0 = all the first, 255 = all the second) and a byte nothing is known of. A file
// holds the four as planes, each row as the changes along it; the type's decode makes the interleaved texels, its encode the
// file (the game's tool writes it). There is no pyramid and nothing else derived from a file.

use crate::guest::memory::read_u64;
use crate::profile::given::Given;

/// The object of the type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialMapResource(pub u64);

/// A texel as the texture memory holds it.
pub type Texel = [u8; 4];

impl MaterialMapResource {
    /// The code of virtual method `slot` of the object.
    fn method(&self, slot: u64) -> Option<u64> {
        read_u64(read_u64(self.0)? + slot * 8)
    }

    /// The header the type's methods read the tile size from: the side (u16) and the border (u8).
    fn header(at: &At, side: u32, border: u32) -> [u8; 0x20] {
        let mut header = [0u8; 0x20];
        header[at.header_side as usize..][..2].copy_from_slice(&(side as u16).to_le_bytes());
        header[at.header_border as usize] = border as u8;
        header
    }

    /// The texels of a file of a tile of `side` and `border`, as the game's loader decodes it (rows of `side + 2 * border`).
    pub fn decode(&self, file: &[u8], side: u32, border: u32) -> Result<Vec<Texel>, String> {
        let at = AT.get().ok_or("material maps: no addresses")?;
        let n = (side + 2 * border) as usize;
        if file.len() < 4 * n * n {
            return Err(format!("material file of {} bytes is short for {n} x {n}", file.len()));
        }
        let header = Self::header(at, side, border);
        let mut texels = vec![0u8; 4 * n * n];
        // SAFETY: the type's own method, which reads the header and the file and fills the buffer, which has the room.
        let ok = unsafe {
            crate::guest::call(self.method(at.decode_slot).ok_or("no decode method")? as usize, &[self.0, texels.as_mut_ptr() as u64, file.as_ptr() as u64, file.len() as u64, 0, header.as_ptr() as u64])
        };
        if ok & 1 == 0 {
            return Err("the game's decode failed".into());
        }
        Ok(texels.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect())
    }

    /// The file the game's tool writes for a tile with `texels` (rows of `side + 2 * border`).
    pub fn encode(&self, texels: &[Texel], side: u32, border: u32) -> Result<Vec<u8>, String> {
        let at = AT.get().ok_or("material maps: no addresses")?;
        let n = (side + 2 * border) as usize;
        if texels.len() != n * n {
            return Err(format!("{} texels for {n} x {n}", texels.len()));
        }
        let header = Self::header(at, side, border);
        let flat: Vec<u8> = texels.iter().flatten().copied().collect();
        let mut file = vec![0u8; 4 * n * n];
        // SAFETY: as in decode.
        let ok = unsafe {
            crate::guest::call(self.method(at.encode_slot).ok_or("no encode method")? as usize, &[self.0, file.as_mut_ptr() as u64, flat.as_ptr() as u64, 0, 0, header.as_ptr() as u64])
        };
        if ok & 1 == 0 {
            return Err("the game's encode failed".into());
        }
        Ok(file)
    }
}

/// Where a version keeps it: the type's methods (indices in its virtual table) and the places in the header the methods read.
pub struct At {
    /// The type's virtual method table (main + offset): which resource type of the tree is this one.
    pub vtable: u64,
    pub decode_slot: u64,
    pub encode_slot: u64,
    pub header_side: u64,
    pub header_border: u64,
}

pub static AT: Given<At> = Given::new();
