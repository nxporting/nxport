// The AI graph window: the logic graph the selected actor runs (its .ainb files as the game's driver holds them), each
// node with its plugs, whether the driver has made it, its state word, and the nodes it is running marked. Read between frames, as the driver left them.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use crate::host::ui::node_graph::{self, GLink, GNode, Graph, Tone};
use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::actor::actor_logic::{ActorLogic, LogicContext, LogicFile, Node, Plug};

/// The window an actor's graph is shown in, in the workspace.
pub const WINDOW: &str = "ed_ai_graph";

/// The actor whose graph is read, and whether the window asked for it since the last read.
static WATCHED: AtomicU64 = AtomicU64::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Whether the window lists the nodes as text, and the logic file its graph shows.
static AS_TEXT: AtomicBool = AtomicBool::new(false);
static FILE: AtomicUsize = AtomicUsize::new(0);

/// The canvas slot of this window (host/node_canvas).
const CANVAS: usize = 0;

/// What was read: the actor, whether it has an observer, and each file's instance and nodes.
struct Snapshot {
    actor: u64,
    observer: bool,
    contexts: Vec<LogicContext>,
    files: Vec<Vec<Node>>,
}

static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);

/// A logic file opened to look at, in place of the selected actor's graph until another is selected.
struct Opened {
    path: String,
    /// None until read; empty where it could not be.
    nodes: Option<Vec<Node>>,
    /// The actor selected when the window first showed it, if one was. None until then.
    over: Option<Option<u64>>,
}

static OPENED: Mutex<Option<Opened>> = Mutex::new(None);

/// Opens the logic file a map file names by `path` in the window.
pub fn open(path: &str) {
    let file = crate::profile::engines::modulesystem::engine::banc::links::graph_file(path);
    *OPENED.lock().unwrap() = Some(Opened { path: file.clone(), nodes: None, over: None });
    crate::host::workspace::show(WINDOW);
    crate::profile::game_thread::post_between_frames(move || {
        let nodes = crate::profile::engines::modulesystem::ares::pack_catalog::read_file(&file).map(|bytes| LogicFile::new(bytes).nodes()).unwrap_or_default();
        if let Some(o) = OPENED.lock().unwrap().as_mut().filter(|o| o.path == file) {
            o.nodes = Some(nodes);
        }
    });
}

/// Draws the opened file, if one is.
fn draw_opened(ui: &Ui, actor: Option<u64>) -> bool {
    let mut opened = OPENED.lock().unwrap();
    let Some(o) = opened.as_mut().and_then(|o| (*o.over.get_or_insert(actor) == actor).then_some(o)) else {
        *opened = None;
        return false;
    };
    ui.text(o.path.rsplit('/').next().unwrap_or(&o.path));
    ui.same_line();
    if ui.small_button("Close") {
        *opened = None;
        return false;
    }
    match o.nodes.as_deref() {
        None => ui.text_disabled("Reading."),
        Some([]) => ui.text_disabled("This logic file could not be read."),
        Some(nodes) => {
            ui.text_disabled(format!("{} nodes. The file, not what runs.", nodes.len()));
            if node_graph::available(CANVAS) {
                let mut key = std::hash::DefaultHasher::new();
                o.path.hash(&mut key);
                node_graph::show(ui, CANVAS, key.finish(), &graph(nodes, false));
            } else {
                list(ui, nodes);
            }
        }
    }
    true
}

/// Between two frames, while the window is open: the watched actor's nodes.
fn refresh() {
    if !ASKED.swap(false, Ordering::Relaxed) {
        return;
    }
    let actor = WATCHED.load(Ordering::Relaxed);
    let mut kept = SNAPSHOT.lock().unwrap();
    let Some(logic) = ActorLogic::of_actor(actor) else {
        *kept = None;
        return;
    };
    let (observer, contexts) = (logic.observer().is_some(), logic.contexts());
    // The files' part of a node stays as it was read; only what runs is read again.
    match kept.as_mut().filter(|s| s.actor == actor && s.contexts == contexts) {
        Some(s) => {
            s.observer = observer;
            contexts.iter().zip(&mut s.files).for_each(|(c, nodes)| c.refresh(nodes));
        }
        None => *kept = Some(Snapshot { actor, observer, files: contexts.iter().map(|c| c.nodes()).collect(), contexts }),
    }
}

pub fn draw(ui: &Ui, actor: Option<u64>) {
    if draw_opened(ui, actor) {
        return;
    }
    let Some(actor) = actor else {
        ui.text_disabled("Select an actor (in the Outliner, or click it in the game).");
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
            list(ui, nodes);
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
    node_graph::show(ui, CANVAS, actor.rotate_left(8) ^ file as u64, &graph(nodes, true));
}

fn heading(ui: &Ui, i: usize, nodes: &[Node]) {
    let made = nodes.iter().filter(|n| n.created).count();
    let running = nodes.iter().filter(|n| n.running).count();
    ui.separator();
    ui.text(format!("Logic file {i}: {} nodes, {made} made, {running} running", nodes.len()));
}

/// What the driver's own nodes do; the file does not name them.
fn title(n: &Node) -> String {
    let what = match n.kind {
        _ if !n.name.is_empty() => n.name.as_str(),
        1 => "Select by number",
        2 => "In sequence",
        3 => "All at once",
        4 => "Select by decimal number",
        5 => "Select by text",
        6 => "Select at random",
        7 => "Select by true or false",
        10 | 20 => "Expression",
        100..=105 => "Module input",
        200..=205 => "Module output",
        300 => "Module child",
        400 => "End of state",
        500 => "Enter, update, leave",
        _ => "(unnamed)",
    };
    format!("{what}  #{}", n.index)
}

/// A plug's label: its name, or its number.
fn plug_label(k: usize, p: &Plug) -> String {
    if p.name.is_empty() { k.to_string() } else { p.name.clone() }
}

/// A file's nodes as a graph: a node per node with the inputs that are linked on its left and its plugs on its right, and what
/// each is doing where the file is one that runs (`live`).
fn graph(nodes: &[Node], live: bool) -> Graph {
    let position: BTreeMap<u16, usize> = nodes.iter().enumerate().map(|(at, n)| (n.index, at)).collect();
    let mut g = Graph::default();
    let mut given: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (at, n) in nodes.iter().enumerate() {
        let mut ins: Vec<String> = Vec::new();
        for v in n.values.iter().filter(|v| v.input) {
            let Some(&from) = position.get(&v.node) else { continue };
            let into = ins.iter().position(|i| *i == v.name).unwrap_or_else(|| {
                ins.push(v.name.clone());
                ins.len() - 1
            });
            given.insert((from, at));
            g.links.push(GLink { from, out: None, to: at, into: Some(into) });
        }
        for (out, p) in n.plugs.iter().enumerate() {
            if let Some(&to) = p.to.and_then(|t| position.get(&t)) {
                g.links.push(GLink { from: at, out: Some(out), to, into: None });
            }
        }
        g.nodes.push(GNode {
            title: title(n),
            detail: if !live { String::new() } else if n.created { format!("state {:#x}", n.state) } else { "not made".to_string() },
            tone: if n.running { Tone::Active } else if n.created || !live { Tone::Normal } else { Tone::Dim },
            ins,
            outs: n.plugs.iter().enumerate().map(|(k, p)| plug_label(k, p)).collect(),
            current_out: n.current_plug.map(usize::from),
        });
    }
    // The links only the giving node has.
    for (from, n) in nodes.iter().enumerate() {
        for v in n.values.iter().filter(|v| !v.input) {
            if let Some(&to) = position.get(&v.node).filter(|&&to| given.insert((from, to))) {
                g.links.push(GLink { from, out: None, to, into: None });
            }
        }
    }
    g
}

/// The nodes no plug leads to.
fn roots(nodes: &[Node]) -> Vec<usize> {
    let mut led_to = BTreeSet::new();
    for n in nodes {
        led_to.extend(n.plugs.iter().filter_map(|p| p.to).map(usize::from));
    }
    nodes.iter().filter(|n| !led_to.contains(&usize::from(n.index))).map(|n| usize::from(n.index)).collect()
}

/// The nodes as lines, each under the one whose plug leads to it.
fn list(ui: &Ui, nodes: &[Node]) {
    let mut shown = BTreeSet::new();
    for root in roots(nodes) {
        line(ui, nodes, root, 0, &mut shown);
    }
}

/// A node's line, indented by its depth, and those of its children.
fn line(ui: &Ui, nodes: &[Node], at: usize, depth: usize, shown: &mut BTreeSet<usize>) {
    let Some(n) = nodes.get(at) else { return };
    if !shown.insert(at) {
        return;
    }
    let pad = "    ".repeat(depth);
    let label = title(n);
    if n.running {
        ui.text_colored([0.4, 1.0, 0.5, 1.0], format!("{pad}> {label}  state {:#x}", n.state));
    } else if n.created {
        ui.text(format!("{pad}  {label}  state {:#x}", n.state));
    } else {
        ui.text_disabled(format!("{pad}  {label}"));
    }
    for t in n.plugs.iter().filter_map(|p| p.to) {
        line(ui, nodes, usize::from(t), depth + 1, shown);
    }
}

