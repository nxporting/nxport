// NormalMapResource: the resource type of a tile's normal map. The map is not loaded from a file: the game renders it
// from the tile's heights when the tile is loaded, level after level, into the tile's texture memory. A tile's image
// cache record says whether that is done; the game's scheduling of such work queues the records whose map is not,
// and the renderer takes them off the queue a few at a time.

use crate::guest::memory::{read_u32, read_u64, read_u8};
use crate::profile::engines::modulesystem::terrain::tile_tree::{Tile, TileTree};
use crate::profile::given::{in_main, Given};

/// The queue request the game makes for a tile's image of one type, as its scheduling reads it.
const REQUEST_WORDS: usize = 16;

/// What came of asking for a tile's normal map.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Queued {
    Yes,
    /// The game had it queued or did not take it.
    No,
    /// The tile's map is not loaded: there is nothing to render over.
    NotLoaded,
    /// The game has no record of its image.
    NoRecord,
}

/// Makes the game render the normal map of `tile` again, from the tile's heights as they are now: the record of its
/// image is marked as not rendered and the game's own scheduling is asked for it, as when the tile was loaded.
pub fn render_again(tree: &TileTree, tile: &Tile) -> Result<Queued, String> {
    let at = AT.get().ok_or("normal maps: no addresses")?;
    let tree_at = super::tile_tree::AT.get().ok_or("normal maps: no tree addresses")?;
    let manager = manager().ok_or("normal maps: no image manager")?;
    let (kind, slot) = tree.resource_type(at.vtable).ok_or("the normal map resource type was not found")?;
    let Some(entry) = tree.entry_of(tile.node, slot) else { return Ok(Queued::NotLoaded) };
    let state = u16::from(read_u8(entry + tree_at.entry_state).ok_or("a tile's normal map state could not be read")?)
        | u16::from(read_u8(entry + tree_at.entry_state + 1).ok_or("a tile's normal map state could not be read")?) << 8;
    if state & at.entry_loaded == 0 {
        return Ok(Queued::NotLoaded);
    }
    let Some(record) = find_record(manager, tree.0, tile.node, kind) else { return Ok(Queued::NoRecord) };
    // SAFETY: the record is the game's, found in its cache; its flags are a u16 the game's threads read and write plain.
    unsafe {
        let flags = (record + at.record_flags) as *mut u16;
        flags.write_unaligned(flags.read_unaligned() & !at.record_rendered);
    }
    let mut request = [0u64; REQUEST_WORDS];
    request[(at.request_record / 8) as usize] = record;
    request[(at.request_tree / 8) as usize] = tree.0;
    request[(at.request_node / 8) as usize] = tile.node;
    request[(at.request_type / 8) as usize] = u64::from(kind);
    // SAFETY: the game's own scheduling, given what it reads of a request; it holds the manager's locks itself.
    unsafe { crate::guest::call(in_main(at.schedule as usize) as usize, &[manager, request.as_ptr() as u64]) };
    let linked = read_u64(record + at.record_link).unwrap_or(0) != 0 || read_u64(record + at.record_link + 8).unwrap_or(0) != 0;
    Ok(if linked { Queued::Yes } else { Queued::No })
}

/// The game's manager of terrain images: the one the renderer's queue of images to render belongs to.
fn manager() -> Option<u64> {
    let at = AT.get()?;
    let holder = read_u64(in_main(at.manager_global as usize))?;
    read_u64(read_u64(holder)? + at.manager_member).filter(|&m| m != 0)
}

/// The record among the manager's image records for the type `kind` of `node` of `tree`: they are kept in a table of
/// lists, one for each low byte of the record's id.
fn find_record(owner: u64, tree: u64, node: u64, kind: u8) -> Option<u64> {
    let at = AT.get()?;
    for bucket in 0..at.buckets {
        let list = owner + at.cache + bucket * at.bucket_size;
        let offset = u64::from(read_u32(list + at.bucket_offset)?);
        let mut link = read_u64(list + at.bucket_head)?;
        while link != 0 && link != list {
            let record = link - offset;
            if read_u32(record)? == at.record_magic
                && read_u64(record + at.record_tree) == Some(tree)
                && read_u64(record + at.record_node) == Some(node)
                && read_u8(record + at.record_type) == Some(kind)
            {
                return Some(record);
            }
            link = read_u64(link + at.bucket_head)?;
        }
    }
    None
}

/// Where a version keeps it.
pub struct At {
    /// The virtual method table of the resource type's object.
    pub vtable: u64,
    /// The pointer to the game's renderer object (a global), and the member of what it points to that is the manager of
    /// terrain images.
    pub manager_global: u64,
    pub manager_member: u64,
    /// The manager's scheduling of one request for a tile's image (manager, request): it queues the image to be rendered
    /// when its record says it is not.
    pub schedule: u64,
    /// The request's members: the image's record, the tree, the node and the type byte.
    pub request_record: u64,
    pub request_tree: u64,
    pub request_node: u64,
    pub request_type: u64,
    /// The state bit of a node's entry that says its resource is loaded.
    pub entry_loaded: u16,
    /// The manager's table of lists of image records: where it is, how many lists, the size of one, the member of a
    /// list that holds its first record's link and the one with the offset of the link in a record.
    pub cache: u64,
    pub buckets: u64,
    pub bucket_size: u64,
    pub bucket_head: u64,
    pub bucket_offset: u64,
    /// A record's members: its identifying word, tree, node and type byte, its flags (u16) and the bit of them that says
    /// the image is rendered, and its link in the queue of images to render.
    pub record_magic: u32,
    pub record_tree: u64,
    pub record_node: u64,
    pub record_type: u64,
    pub record_flags: u64,
    pub record_rendered: u16,
    pub record_link: u64,
}

pub static AT: Given<At> = Given::new();
