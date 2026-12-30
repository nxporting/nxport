// An actor's logic: the AI graph it runs (engine::actor::ActorLogic files, .ainb, used in place), as the module system
// drives it. An actor owns an instance of its graph (the files its logic names, each with a context holding the nodes
// made so far); a node object has a state word the driver updates as it enters and leaves it. The binary does not name these
// classes. Read only, as the driver reads them.

use crate::guest::memory::{load, method, read_cstr, read_u32, read_u64, read_u8, readable};
use crate::profile::given::Given;

/// An actor's graph instance.
#[derive(Clone, Copy, PartialEq)]
pub struct ActorLogic(pub u64);

/// One logic file's instance in it. The name is ours.
#[derive(Clone, Copy, PartialEq)]
pub struct LogicContext(pub u64);

/// A node of a file as the game's driver sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub index: u16,
    /// Its object (0 while not made).
    object: u64,
    /// What the file says it is: 0 a class of the game's (named), else one of the driver's own.
    pub kind: u16,
    /// The node's name in the file.
    pub name: String,
    /// Whether the driver has made its object yet (nodes are made the first time a plug leads to them).
    pub created: bool,
    /// Its state word as of now (0 until created), and whether the driver has entered it and not yet left it.
    pub state: u32,
    pub running: bool,
    /// The plug it is passing through to a child, if any.
    pub current_plug: Option<u8>,
    /// Its child plugs, then the nodes it only updates.
    pub plugs: Vec<Plug>,
    /// The values other nodes give it or it gives them, as its links in the file say.
    pub values: Vec<ValueLink>,
}

/// A plug: its name in the file (selectors number theirs), and the node it leads to.
#[derive(Clone, Debug, PartialEq)]
pub struct Plug {
    pub name: String,
    pub to: Option<u16>,
}

/// A value link: the node's own parameter it is of, whether that is an input, and the node at the other end.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueLink {
    pub name: String,
    pub input: bool,
    pub node: u16,
}

/// The kinds of link in a node's body, in the file's order: counts and bases by kind.
const LINK_KINDS: u64 = 10;
const LINK_CHILD: u64 = 2;
const LINK_UPDATE: u64 = 3;
/// The value types of a node's parameters, the last one the game's own classes, whose entries name the class too.
const VALUE_TYPES: u64 = 6;
const VALUE_CLASS: u64 = 5;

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
        let (_, file, table) = self.file()?;
        let objects = read_u64(self.0 + AT.get()?.node_objects)?;
        node_of(file, table, index, read_u64(objects + index as u64 * 8).filter(|&p| p != 0))
    }

    /// All its nodes.
    pub fn nodes(&self) -> Vec<Node> {
        (0..self.node_count()).filter_map(|i| self.node(i)).collect()
    }

    /// Brings `nodes`, read from this before, up to now: what the driver changes, and the nodes made or let go since.
    pub fn refresh(&self, nodes: &mut [Node]) {
        let Some(objects) = AT.get().and_then(|at| read_u64(self.0 + at.node_objects)) else { return };
        if !readable(objects, self.node_count() as u64 * 8) {
            return;
        }
        for n in nodes {
            // SAFETY: the context's array of its nodes' objects, found readable.
            let object: u64 = unsafe { load(objects + u64::from(n.index) * 8) };
            if object == n.object {
                n.refresh();
            } else if let Some(now) = self.node(usize::from(n.index)) {
                *n = now;
            }
        }
    }
}

/// A logic file on its own, which no actor runs.
pub struct LogicFile(Vec<u8>);

impl LogicFile {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Its nodes, none made.
    pub fn nodes(&self) -> Vec<Node> {
        let Some(at) = AT.get().filter(|_| self.0.starts_with(MAGIC)) else { return Vec::new() };
        let file = self.0.as_ptr() as u64;
        let word = |o: u64| read_u32(file + o).filter(|_| o + 4 <= self.0.len() as u64).map(u64::from);
        let (Some(commands), Some(count)) = (word(at.file_commands), word(at.file_nodes)) else { return Vec::new() };
        let table = at.file_header + commands * at.command_size;
        if table + count * at.entry_size > self.0.len() as u64 {
            return Vec::new();
        }
        (0..count as usize).filter_map(|i| node_of(file, file + table, i, None)).collect()
    }
}

/// How a logic file starts.
const MAGIC: &[u8] = b"AIB ";

/// Node `index` of the file at `file` whose node table is at `table`, and its object, where made.
fn node_of(file: u64, table: u64, index: usize, object: Option<u64>) -> Option<Node> {
    let at = AT.get()?;
    let entry = table + index as u64 * at.entry_size;
    let pool = file + u64::from(read_u32(file + at.file_strings)?);
    let name = read_u32(entry + at.entry_name).and_then(|o| read_cstr(pool + u64::from(o), 128)).unwrap_or_default();
    // A made node's own accessor gives its body (as the driver asks it, TotK 1.1.2 main+0x9af684); a node not made yet has only the
    // table's entry.
    let body = match object {
        Some(o) => {
            let body = method(o, at.object_body_slot)?;
            // SAFETY: the node's own virtual, called between frames on the game's thread.
            unsafe { crate::guest::call(body, &[o]) }
        }
        None => file + u64::from(read_u32(entry + at.entry_body)?),
    };
    let mut plugs = Vec::new();
    let mut values = Vec::new();
    let mut parameters = None;
    for kind in 0..LINK_KINDS {
        let counts = body + at.body_links + kind * 2;
        let (count, base) = (u64::from(read_u8(counts)?), u64::from(read_u8(counts + 1)?));
        for k in 0..count {
            let link = file + u64::from(read_u32(body + at.body_link_offsets + (base + k) * 4)?);
            let target = read_u32(link)? as u16 as i16;
            let to = (target >= 0 && target != 0x7fff).then_some(target as u16);
            let name = || read_u32(link + 4).and_then(|o| read_cstr(pool + u64::from(o), 128)).unwrap_or_default();
            match (kind, to) {
                (LINK_CHILD, to) => plugs.push(Plug { name: name(), to }),
                (LINK_UPDATE, to) => plugs.push(Plug { name: "update".to_string(), to }),
                (_, Some(node)) => {
                    let name = name();
                    if parameters.is_none() {
                        parameters = Some(node_parameters(file, pool, body)?);
                    }
                    let (inputs, outputs) = parameters.as_ref()?;
                    // A name both an input and an output have: the input, if its value comes from there (or from several nodes).
                    let given = inputs.iter().find(|i| i.0 == name);
                    let input = given.is_some_and(|i| !outputs.contains(&name) || i.1 == target || i.1 < -1);
                    values.push(ValueLink { name, input, node });
                }
                _ => {}
            }
        }
    }
    let mut node = Node {
        index: index as u16,
        object: object.unwrap_or(0),
        kind: read_u32(entry)? as u16,
        name,
        created: object.is_some(),
        state: 0,
        running: false,
        current_plug: None,
        plugs,
        values,
    };
    node.refresh();
    Some(node)
}

/// The inputs of the node whose body is at `body` (names, and the node each one's value comes from: -1 none, below that
/// several) and the names of its outputs, from the file's parameter tables (an input and an output table per type).
#[allow(clippy::type_complexity)]
fn node_parameters(file: u64, pool: u64, body: u64) -> Option<(Vec<(String, i16)>, Vec<String>)> {
    let at = AT.get()?;
    let tables = file + u64::from(read_u32(file + at.file_parameters)?);
    // The top bits of a name's offset are flags.
    let name = |entry: u64| read_u32(entry).and_then(|o| read_cstr(pool + u64::from(o & 0x3fff_ffff), 128)).unwrap_or_default();
    let (mut inputs, mut outputs) = (Vec::new(), Vec::new());
    for kind in 0..VALUE_TYPES {
        let own = body + at.body_parameters + kind * 16;
        let class = if kind == VALUE_CLASS { 4 } else { 0 };
        let input_table = file + u64::from(read_u32(tables + kind * 8)?);
        for k in 0..u64::from(read_u32(own + 4)?) {
            let entry = input_table + (u64::from(read_u32(own)?) + k) * (16 + class);
            inputs.push((name(entry), read_u32(entry + class + 4)? as u16 as i16));
        }
        let output_table = file + u64::from(read_u32(tables + kind * 8 + 4)?);
        for k in 0..u64::from(read_u32(own + 12)?) {
            outputs.push(name(output_table + (u64::from(read_u32(own + 8)?) + k) * (4 + class)));
        }
    }
    Some((inputs, outputs))
}

impl Node {
    /// What the driver keeps in its object, as of now.
    fn refresh(&mut self) {
        let Some(at) = AT.get().filter(|_| self.object != 0) else { return };
        // SAFETY: an object the context's array holds.
        let (state, child): (u32, u8) = unsafe { (load(self.object + at.object_state), load(self.object + at.object_plug)) };
        (self.state, self.running) = (state, state & at.state_entered != 0);
        self.current_plug = (child != 0xff).then_some(child);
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
    /// A file's own header: its size, and where it has the counts of commands and nodes; the commands, then the node table,
    /// follow it.
    pub file_header: u64,
    pub file_commands: u64,
    pub file_nodes: u64,
    pub command_size: u64,
    /// The offset of the file's parameter tables.
    pub file_parameters: u64,
    /// In a node's body: its parameters (base and count of its inputs, then outputs, for each type), its links (count and
    /// base among the body's link offsets, for each kind), and those offsets.
    pub body_parameters: u64,
    pub body_links: u64,
    pub body_link_offsets: u64,
    /// The vtable slot of a node object's body accessor.
    pub object_body_slot: u64,
    /// A node object's state word, the bit set on entering and cleared on leaving, and its current child plug.
    pub object_state: u64,
    pub state_entered: u32,
    pub object_plug: u64,
}

pub static AT: Given<At> = Given::new();
