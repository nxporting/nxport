// The AI graph window: the logic graph the selected actor runs (its .ainb files as the game's driver holds them), each
// node with its plugs, whether the driver has made it, its state word, and the nodes it is running marked. Read between frames, as the driver left them.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use super::node_graph::{self, GLink, GNode, Graph, Tone};
use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::actor::actor_logic::{ActorLogic, Node};

/// The actor whose graph is read, and whether the window asked for it since the last read.
static WATCHED: AtomicU64 = AtomicU64::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Whether the window lists the nodes as text, and the logic file its graph shows.
static AS_TEXT: AtomicBool = AtomicBool::new(false);
static FILE: AtomicUsize = AtomicUsize::new(0);

/// The canvas slot of this window (host/node_canvas).
const CANVAS: usize = 0;

/// What was read: the actor, whether it has an observer, and each file's nodes.
struct Snapshot {
    actor: u64,
    observer: bool,
    files: Vec<Vec<Node>>,
}

static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);

/// Between two frames, while the window is open: the watched actor's nodes.
fn refresh() {
    if !ASKED.swap(false, Ordering::Relaxed) {
        return;
    }
    let actor = WATCHED.load(Ordering::Relaxed);
    let read = ActorLogic::of_actor(actor).map(|logic| Snapshot {
        actor,
        observer: logic.observer().is_some(),
        files: logic.contexts().iter().map(|c| c.nodes()).collect(),
    });
    *SNAPSHOT.lock().unwrap() = read;
}

pub fn draw(ui: &Ui, actor: Option<u64>) {
    let Some(actor) = actor else {
        ui.text_disabled("Select an actor (World, or click it in the game).");
        return;
    };
    if !STARTED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::between_frames(refresh);
    }
    WATCHED.store(actor, Ordering::Relaxed);
    ASKED.store(true, Ordering::Relaxed);
    ui.text(Actor(actor).name().unwrap_or_else(|| format!("{actor:#x}")));
    let snapshot = SNAPSHOT.lock().unwrap();
    let Some(s) = snapshot.as_ref().filter(|s| s.actor == actor) else {
        ui.text_disabled("Reading, or this actor runs no logic graph.");
        return;
    };
    if s.observer {
        ui.text_disabled("(the game has an observer on this graph)");
    }
    let mut as_text = AS_TEXT.load(Ordering::Relaxed) || !node_graph::available(CANVAS);
    if node_graph::available(CANVAS) && ui.checkbox("Text list", &mut as_text) {
        AS_TEXT.store(as_text, Ordering::Relaxed);
    }
    if as_text {
        for (i, nodes) in s.files.iter().enumerate() {
            heading(ui, i, nodes);
            let mut shown = BTreeSet::new();
            for root in roots(nodes) {
                line(ui, nodes, root, 0, &mut shown);
            }
        }
        return;
    }
    let mut file = FILE.load(Ordering::Relaxed).min(s.files.len().saturating_sub(1));
    if s.files.len() > 1 {
        let names: Vec<String> = (0..s.files.len()).map(|i| format!("Logic file {i}")).collect();
        ui.same_line();
        ui.set_next_item_width(160.0);
        if ui.combo_simple_string("##ai_file", &mut file, &names) {
            FILE.store(file, Ordering::Relaxed);
        }
    }
    let Some(nodes) = s.files.get(file) else { return };
    heading(ui, file, nodes);
    node_graph::show(ui, CANVAS, actor.rotate_left(8) ^ file as u64 ^ (nodes.len() as u64) << 48, &graph(nodes));
}

fn heading(ui: &Ui, i: usize, nodes: &[Node]) {
    let made = nodes.iter().filter(|n| n.created).count();
    let running = nodes.iter().filter(|n| n.running).count();
    ui.separator();
    ui.text(format!("Logic file {i}: {} nodes, {made} made, {running} running", nodes.len()));
}

/// A file's nodes as a graph: a node per node, an output pin per plug, a link per plug that leads somewhere.
fn graph(nodes: &[Node]) -> Graph {
    let position: std::collections::BTreeMap<usize, usize> = nodes.iter().enumerate().map(|(at, n)| (usize::from(n.index), at)).collect();
    let mut g = Graph::default();
    for (at, n) in nodes.iter().enumerate() {
        let name = if n.name.is_empty() { "(unnamed)" } else { &n.name };
        g.nodes.push(GNode {
            title: format!("{name}  #{}", n.index),
            detail: if n.created { format!("state {:#x}", n.state) } else { String::new() },
            tone: if n.running { Tone::Active } else if n.created { Tone::Normal } else { Tone::Dim },
            outs: (0..n.plugs.len()).map(|p| format!("plug {p}")).collect(),
            current_out: n.current_plug.map(usize::from),
        });
        for (out, to) in n.plugs.iter().enumerate() {
            if let Some(&to) = to.and_then(|t| position.get(&usize::from(t))) {
                g.links.push(GLink { from: at, out, to });
            }
        }
    }
    g
}

/// The nodes no plug leads to.
fn roots(nodes: &[Node]) -> Vec<usize> {
    let mut led_to = BTreeSet::new();
    for n in nodes {
        led_to.extend(n.plugs.iter().flatten().map(|&t| usize::from(t)));
    }
    nodes.iter().filter(|n| !led_to.contains(&usize::from(n.index))).map(|n| usize::from(n.index)).collect()
}

/// A node's line, indented by its depth, and those of its children.
fn line(ui: &Ui, nodes: &[Node], at: usize, depth: usize, shown: &mut BTreeSet<usize>) {
    let Some(n) = nodes.get(at) else { return };
    if !shown.insert(at) {
        return;
    }
    let pad = "    ".repeat(depth);
    let label = format!("{}  #{}", if n.name.is_empty() { "(unnamed)" } else { &n.name }, n.index);
    if n.running {
        ui.text_colored([0.4, 1.0, 0.5, 1.0], format!("{pad}> {label}  state {:#x}", n.state));
    } else if n.created {
        ui.text(format!("{pad}  {label}  state {:#x}", n.state));
    } else {
        ui.text_disabled(format!("{pad}  {label}"));
    }
    for t in n.plugs.iter().flatten() {
        line(ui, nodes, usize::from(*t), depth + 1, shown);
    }
}

