// The AI graph window: the logic graph the selected actor runs (its .ainb files as the game's driver holds them), each
// node with its plugs and the nodes the driver is running now marked. Read between frames, as the driver left them.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::actor::actor_logic::{ActorLogic, Node};

/// The actor whose graph is read, and whether the window asked for it since the last read.
static WATCHED: AtomicU64 = AtomicU64::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static RUNNING_ONLY: AtomicBool = AtomicBool::new(true);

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
    let mut only = RUNNING_ONLY.load(Ordering::Relaxed);
    if ui.checkbox("Running only", &mut only) {
        RUNNING_ONLY.store(only, Ordering::Relaxed);
    }
    if s.observer {
        ui.same_line();
        ui.text_disabled("(the game has an observer on this graph)");
    }
    for (i, nodes) in s.files.iter().enumerate() {
        let running = nodes.iter().filter(|n| n.running).count();
        ui.separator();
        ui.text(format!("Logic file {i}: {} nodes, {running} running", nodes.len()));
        let mut shown = BTreeSet::new();
        for root in roots(nodes) {
            line(ui, nodes, root, 0, only, &mut shown);
        }
    }
}

/// The nodes no plug leads to.
fn roots(nodes: &[Node]) -> Vec<usize> {
    let mut led_to = BTreeSet::new();
    for n in nodes {
        led_to.extend(n.plugs.iter().flatten().map(|&t| usize::from(t)));
    }
    nodes.iter().filter(|n| !led_to.contains(&usize::from(n.index))).map(|n| usize::from(n.index)).collect()
}

/// Whether node `at` or one below it is running (each node looked at once).
fn runs_below(nodes: &[Node], at: usize, seen: &mut BTreeSet<usize>) -> bool {
    let Some(n) = nodes.get(at) else { return false };
    if !seen.insert(at) {
        return false;
    }
    n.running || n.plugs.iter().flatten().any(|&t| runs_below(nodes, usize::from(t), seen))
}

/// A node's line, indented by its depth, and those of its children.
fn line(ui: &Ui, nodes: &[Node], at: usize, depth: usize, only: bool, shown: &mut BTreeSet<usize>) {
    const DEPTH_LIMIT: usize = 64;
    let Some(n) = nodes.get(at) else { return };
    if !shown.insert(at) || depth > DEPTH_LIMIT {
        return;
    }
    if only && !runs_below(nodes, at, &mut BTreeSet::new()) {
        return;
    }
    let pad = "    ".repeat(depth);
    let label = format!("{}  #{}", if n.name.is_empty() { "(unnamed)" } else { &n.name }, n.index);
    if n.running {
        ui.text_colored([0.4, 1.0, 0.5, 1.0], format!("{pad}> {label}"));
    } else if n.created {
        ui.text(format!("{pad}  {label}"));
    } else {
        ui.text_disabled(format!("{pad}  {label}"));
    }
    for (k, target) in n.plugs.iter().enumerate() {
        if let Some(t) = target {
            let _ = k;
            line(ui, nodes, usize::from(*t), depth + 1, only, shown);
        }
    }
}
