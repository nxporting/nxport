// An actor's logic: the AI graph it runs (engine::actor::ActorLogic files, .ainb, used in place), as the module system
// drives it. An actor owns an instance of its graph (the files its logic names, each with a context holding the nodes
// made so far); a node object has a state word the driver updates as it enters and leaves it. The binary does not name these
// classes. Read only, as the driver reads them.

use crate::guest::memory::{read_cstr, read_u32, read_u64, read_u8};
use crate::profile::given::Given;

/// An actor's graph instance.
#[derive(Clone, Copy, PartialEq)]
pub struct ActorLogic(pub u64);

/// One logic file's instance in it.
#[derive(Clone, Copy, PartialEq)]
pub struct LogicContext(pub u64);

/// A node of a file as the game's driver sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub index: u16,
    /// The node's name in the file.
    pub name: String,
    /// Whether the driver has made its object yet (nodes are made the first time a plug leads to them).
    pub created: bool,
    /// Its state word as of now (0 until created), and whether the driver has entered it and not yet left it.
    pub state: u32,
    pub running: bool,
    /// The plug it is passing through to a child, if any.
    pub current_plug: Option<u8>,
    /// Where each of its child plugs leads (a node index of the file).
    pub plugs: Vec<Option<u16>>,
}

impl ActorLogic {
    /// The graph instance of `actor`: found as the game finds it (the actor's chain of objects), and checked by what it
    /// points back at.
    pub fn of_actor(actor: u64) -> Option<Self> {
        let at = AT.get()?;
        let mut at_object = actor;
        for hop in at.actor_chain {
            at_object = read_u64(at_object + hop).filter(|&p| p != 0)?;
        }
        (read_u64(at_object + at.owner)? == actor).then_some(Self(at_object))
    }

    /// Its files' instances.
    pub fn contexts(&self) -> Vec<LogicContext> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(count), Some(array)) = (read_u32(self.0 + at.files_count), read_u64(self.0 + at.files)) else { return Vec::new() };
        (0..u64::from(count)).filter_map(|i| read_u64(array + i * at.file_size).filter(|&c| c != 0).map(LogicContext)).collect()
    }

    /// The observer object the driver tells of each enter / update / leave, if one is set (none in the shipped game).
    pub fn observer(&self) -> Option<u64> {
        read_u64(self.0 + AT.get()?.observer).filter(|&o| o != 0)
    }
}

impl LogicContext {
    /// The loaded file: its bytes (used in place) and its node table.
    fn file(&self) -> Option<(u64, u64, u64)> {
        let at = AT.get()?;
        let resource = read_u64(self.0 + at.resource).filter(|&r| r != 0)?;
        let file = read_u64(resource + at.resource_file).filter(|&f| f != 0)?;
        let table = read_u64(resource + at.resource_nodes).filter(|&t| t != 0)?;
        Some((resource, file, table))
    }

    /// How many nodes its file has.
    pub fn node_count(&self) -> usize {
        let Some(at) = AT.get() else { return 0 };
        read_u32(self.0 + at.node_count).unwrap_or(0) as usize
    }

    /// Node `index`, from the file and, where made, its object.
    pub fn node(&self, index: usize) -> Option<Node> {
        let at = AT.get()?;
        let (_, file, table) = self.file()?;
        let objects = read_u64(self.0 + at.node_objects)?;
        let object = read_u64(objects + index as u64 * 8).filter(|&p| p != 0);
        let entry = table + index as u64 * at.entry_size;
        let pool = file + u64::from(read_u32(file + at.file_strings)?);
        let name = read_u32(entry + at.entry_name).and_then(|o| read_cstr(pool + u64::from(o), 128)).unwrap_or_default();
        // A made node's own accessor gives its body (as the driver asks it, main+0x9af684); a node not made yet has only the
        // table's entry.
        let body = match object {
            Some(o) => {
                let slot = read_u64(read_u64(o)? + at.object_body_slot)?;
                // SAFETY: the node's own virtual, called between frames on the game's thread.
                unsafe { crate::guest::call(slot as usize, &[o]) }
            }
            None => file + u64::from(read_u32(entry + at.entry_body)?),
        };
        // The plugs that lead to children: how many, and where the first one's offset is among the body's offsets.
        let (plug_count, plug_base) = (u64::from(read_u8(body + at.body_plug_count)?), u64::from(read_u8(body + at.body_plug_base)?));
        let plugs = (0..plug_count)
            .map(|k| {
                let offset = read_u32(body + (plug_base + k) * 4 + at.body_plugs)?;
                let target = read_u32(file + u64::from(offset))? as u16 as i16;
                (target >= 0 && target != 0x7fff).then_some(target as u16)
            })
            .collect();
        let (state, current_plug) = match object {
            Some(o) => {
                let child = read_u8(o + at.object_plug)?;
                (read_u32(o + at.object_state)?, (child != 0xff).then_some(child))
            }
            None => (0, None),
        };
        Some(Node { index: index as u16, name, created: object.is_some(), state, running: state & at.state_entered != 0, current_plug, plugs })
    }

    /// All its nodes.
    pub fn nodes(&self) -> Vec<Node> {
        (0..self.node_count()).filter_map(|i| self.node(i)).collect()
    }
}

/// Where a version keeps it.
pub struct At {
    /// From an actor to its graph instance: the offsets of the objects in the chain, and where the instance points back at
    /// its actor.
    pub actor_chain: [u64; 3],
    pub owner: u64,
    /// The instance's file contexts (count, array, each entry's size) and its observer.
    pub files_count: u64,
    pub files: u64,
    pub file_size: u64,
    pub observer: u64,
    /// A context's resource, its node count and node object array (an object is made when first entered).
    pub resource: u64,
    pub node_count: u64,
    pub node_objects: u64,
    /// A resource's file bytes and node table; the table's entry size, a node's name and body offsets; the file's
    /// string pool offset.
    pub resource_file: u64,
    pub resource_nodes: u64,
    pub entry_size: u64,
    pub entry_name: u64,
    pub entry_body: u64,
    pub file_strings: u64,
    /// In a node's body: how many child plugs it has and where their offsets start among the body's; the offsets' start.
    pub body_plug_count: u64,
    pub body_plug_base: u64,
    pub body_plugs: u64,
    /// The vtable slot of a node object's body accessor.
    pub object_body_slot: u64,
    /// A node object's state word, the bit set on entering and cleared on leaving, and its current child plug.
    pub object_state: u64,
    pub state_entered: u32,
    pub object_plug: u64,
}

pub static AT: Given<At> = Given::new();
