// Node graphs in the editor's windows: boxes with output pins, links, pan and zoom (the node editor of host/node_canvas).
// A window gives its graph as nodes and links; the first layout puts each node in a column by its depth, and after that
// the nodes are where the user left them (view state only, nothing is saved).

use std::cell::RefCell;
use std::collections::VecDeque;

use dear_imgui_rs::Ui;
use dear_node_editor::{FlowDirection, LinkId, NodeEditorUiExt, NodeId, PinId, PinKind, StyleColor, StyleVar};

use crate::host::node_canvas;

/// How a node is drawn.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Normal,
    /// Running now.
    Active,
    /// Not made yet.
    Dim,
    /// A kind of node to tell apart (a switch, a fork, a sub-flow, an entry point).
    Accent([f32; 4]),
}

pub struct GNode {
    pub title: String,
    pub detail: String,
    pub tone: Tone,
    /// The output pins' labels; empty ones are left without a link.
    pub outs: Vec<String>,
    /// The output the graph is passing through now.
    pub current_out: Option<usize>,
}

/// A link from output `out` of node `from` to node `to`.
pub struct GLink {
    pub from: usize,
    pub out: usize,
    pub to: usize,
}

#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<GNode>,
    pub links: Vec<GLink>,
}

/// What a canvas has been shown: the graph it was laid out for, and the frames left to fit it into view.
#[derive(Default, Clone, Copy)]
struct Shown {
    key: Option<u64>,
    fit: u8,
}

thread_local! {
    static SHOWN: RefCell<[Shown; node_canvas::SLOTS]> = const { RefCell::new([Shown { key: None, fit: 0 }; node_canvas::SLOTS]) };
}

const INPUT: usize = 0x1_0000;
const OUTPUT: usize = 0x100_0000;
const LINK: usize = 0x1000_0000;
const COLUMN: f32 = 280.0;

/// Whether this window has canvases (a host without them shows the graph's text).
pub fn available(slot: usize) -> bool {
    node_canvas::with(slot, |_| {})
}

/// Draws `graph` in canvas `slot`; `key` names the graph, a new one is laid out again. False when there is no canvas.
pub fn show(ui: &Ui, slot: usize, key: u64, graph: &Graph) -> bool {
    node_canvas::with(slot, |editor| {
        let mut shown = SHOWN.with(|s| s.borrow()[slot]);
        let relayout = shown.key != Some(key);
        let frame = ui.node_editor(editor, format!("##graph{slot}"), [0.0, 0.0]);
        if relayout {
            for (i, p) in layout(graph).into_iter().enumerate() {
                frame.set_node_position(NodeId::new(i + 1), p);
            }
            shown = Shown { key: Some(key), fit: 3 };
        }
        for (i, n) in graph.nodes.iter().enumerate() {
            let (back, border, width) = match n.tone {
                Tone::Active => ([0.10, 0.30, 0.16, 0.95], [0.4, 1.0, 0.5, 1.0], 3.0),
                Tone::Dim => ([0.10, 0.10, 0.12, 0.70], [0.30, 0.30, 0.34, 0.8], 1.0),
                Tone::Accent(c) => ([c[0] * 0.3, c[1] * 0.3, c[2] * 0.3, 0.95], c, 2.0),
                Tone::Normal => ([0.14, 0.15, 0.20, 0.95], [0.5, 0.55, 0.7, 1.0], 1.5),
            };
            let _b = frame.push_style_color(StyleColor::NodeBackground, back);
            let _c = frame.push_style_color(StyleColor::NodeBorder, border);
            let _w = frame.push_style_var_float(StyleVar::NodeBorderWidth, width);
            frame.node(NodeId::new(i + 1), |node| {
                node.pin(PinId::new(INPUT + i), PinKind::Input, |_| {
                    if n.tone == Tone::Dim {
                        ui.text_disabled("> ");
                    } else {
                        ui.text("> ");
                    }
                });
                ui.same_line();
                match n.tone {
                    Tone::Dim => ui.text_disabled(&n.title),
                    Tone::Active => ui.text_colored([0.5, 1.0, 0.6, 1.0], &n.title),
                    Tone::Accent(c) => ui.text_colored(c, &n.title),
                    Tone::Normal => ui.text(&n.title),
                }
                if !n.detail.is_empty() {
                    ui.text_disabled(&n.detail);
                }
                for (k, label) in n.outs.iter().enumerate() {
                    node.pin(PinId::new(OUTPUT + i * 256 + k), PinKind::Output, |_| {
                        let text = format!("{label} >");
                        if n.tone == Tone::Dim {
                            ui.text_disabled(text);
                        } else if n.current_out == Some(k) {
                            ui.text_colored([0.5, 1.0, 0.6, 1.0], text);
                        } else {
                            ui.text(text);
                        }
                    });
                }
            });
        }
        for (i, l) in graph.links.iter().enumerate() {
            let Some(from) = graph.nodes.get(l.from) else { continue };
            let id = LinkId::new(LINK + i);
            let live = from.tone == Tone::Active && from.current_out == Some(l.out);
            let color = if live { [0.4, 1.0, 0.5, 1.0] } else if from.tone == Tone::Dim { [0.4, 0.4, 0.45, 0.7] } else { [0.8, 0.8, 0.9, 1.0] };
            frame.link_colored(id, PinId::new(OUTPUT + l.from * 256 + l.out), PinId::new(INPUT + l.to), color, if live { 3.0 } else { 1.5 });
            if live {
                frame.flow(id, FlowDirection::Forward);
            }
        }
        if shown.fit > 0 {
            if shown.fit == 1 {
                frame.navigate_to_content(0.0);
            }
            shown.fit -= 1;
        }
        frame.end();
        SHOWN.with(|s| s.borrow_mut()[slot] = shown);
    })
}

/// Each node's first position: a column per depth from the nodes nothing leads to (children to the right), nodes of a
/// column stacked by their height.
fn layout(graph: &Graph) -> Vec<[f32; 2]> {
    let n = graph.nodes.len();
    let mut led_to = vec![false; n];
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    for l in &graph.links {
        if l.from < n && l.to < n {
            led_to[l.to] = true;
            next[l.from].push(l.to);
        }
    }
    let mut depth = vec![usize::MAX; n];
    let mut queue = VecDeque::new();
    let start = |at: usize, depth: &mut Vec<usize>, queue: &mut VecDeque<usize>| {
        depth[at] = 0;
        queue.push_back(at);
        while let Some(i) = queue.pop_front() {
            for &t in &next[i] {
                if depth[t] == usize::MAX {
                    depth[t] = depth[i] + 1;
                    queue.push_back(t);
                }
            }
        }
    };
    for i in (0..n).filter(|&i| !led_to[i]) {
        start(i, &mut depth, &mut queue);
    }
    // Cycles with no root: from their first node.
    for i in 0..n {
        if depth[i] == usize::MAX {
            start(i, &mut depth, &mut queue);
        }
    }
    let mut fill: Vec<f32> = Vec::new();
    (0..n)
        .map(|i| {
            let d = depth[i];
            if fill.len() <= d {
                fill.resize(d + 1, 0.0);
            }
            let y = fill[d];
            fill[d] += 56.0 + 24.0 * graph.nodes[i].outs.len().max(1) as f32;
            [d as f32 * COLUMN, y]
        })
        .collect()
}
