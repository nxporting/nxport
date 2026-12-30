// Node graphs in the editor's windows: boxes with inputs on the left and outputs on the right, links, pan and zoom (the node
// editor of host/node_canvas). A window gives its graph as nodes and links; graph_layout places the nodes, and after that
// they are where the user left them (kept while the game runs, not saved).

use std::hash::{DefaultHasher, Hash, Hasher};

use dear_imgui_rs::{MouseButton, Ui};
use dear_node_editor::{FlowDirection, LinkId, NodeEditorUiExt, NodeId, PinId, PinKind, StyleColor, StyleVar};

use super::graph_layout::{self, Edge};
use crate::host::ui::node_canvas;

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
    /// The labels of the inputs on its left, and of the outputs on its right.
    pub ins: Vec<String>,
    pub outs: Vec<String>,
    /// The output the graph is passing through now.
    pub current_out: Option<usize>,
}

/// A link from output `out` of node `from` (none: the node's own value) to input `into` of node `to` (none: the node).
pub struct GLink {
    pub from: usize,
    pub out: Option<usize>,
    pub to: usize,
    pub into: Option<usize>,
}

#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<GNode>,
    pub links: Vec<GLink>,
}

const INPUT: usize = 0x1_0000;
const OUTPUT: usize = 0x100_0000;
const LINK: usize = 0x1000_0000;
const VALUE_IN: usize = 0x2000_0000;
const VALUE_OUT: usize = 0x3000_0000;
/// Between the inputs' and the outputs' labels, and around a node's content.
const LABEL_GAP: f32 = 24.0;
const PADDING: f32 = 8.0;
/// Links that carry a value.
const VALUE: [f32; 4] = [0.40, 0.65, 0.88, 1.0];

/// Whether this window has canvases (a host without them shows the graph's text).
pub fn available(slot: usize) -> bool {
    node_canvas::with(slot, |_| {})
}

/// Draws `graph` in canvas `slot`; `key` names the graph, a new one is laid out again. False when there is no canvas.
pub fn show(ui: &Ui, slot: usize, key: u64, graph: &Graph) -> bool {
    node_canvas::with(slot, |canvas| {
        let line = ui.text_line_height_with_spacing();
        let sizes: Vec<[f32; 2]> = graph.nodes.iter().map(|n| size(ui, n, line)).collect();
        let key = shape(key, graph);
        let relayout = canvas.placed.replace(Some(key)) != Some(key);
        // The pan (right or middle button) steers: the cursor hides and stays while the canvas pans.
        let [cx, cy] = ui.cursor_screen_pos();
        let [cw, ch] = ui.content_region_avail();
        let [mx, my] = ui.io().mouse_pos();
        let inside = ui.is_window_hovered() && mx >= cx && my >= cy && mx < cx + cw && my < cy + ch;
        let panning = crate::host::workspace::canvas_steers() && (ui.is_mouse_down(MouseButton::Right) || ui.is_mouse_down(MouseButton::Middle));
        if inside || panning {
            crate::host::workspace::ask_canvas_steers();
        }
        let frame = ui.node_editor(&canvas.editor, format!("##graph{slot}"), [0.0, 0.0]);
        if relayout {
            for (i, p) in graph_layout::layout(&sizes, &edges(graph, line)).into_iter().enumerate() {
                frame.set_node_position(NodeId::new(i + 1), p);
            }
            canvas.fit.set(3);
        }
        let mut gives = vec![false; graph.nodes.len()];
        graph.links.iter().filter(|l| l.out.is_none()).for_each(|l| gives[l.from] = true);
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
            let text = |t: &str| if n.tone == Tone::Dim { ui.text_disabled(t) } else { ui.text(t) };
            frame.node(NodeId::new(i + 1), |node| {
                let left = ui.cursor_pos_x();
                let right = left + sizes[i][0] - 2.0 * PADDING;
                // Links meet a node's sides.
                let pin = |id: usize, input: bool, label: &str, draw: &dyn Fn(&str)| {
                    if !input {
                        ui.set_cursor_pos_x(right - ui.calc_text_size(label)[0]);
                    }
                    let _p = frame.push_style_var_vec2(StyleVar::PivotAlignment, [if input { 0.0 } else { 1.0 }, 0.5]);
                    node.pin(PinId::new(id), if input { PinKind::Input } else { PinKind::Output }, |_| draw(label));
                };
                pin(INPUT + i, true, ">", &text);
                ui.same_line();
                match n.tone {
                    Tone::Dim => ui.text_disabled(&n.title),
                    Tone::Active => ui.text_colored([0.5, 1.0, 0.6, 1.0], &n.title),
                    Tone::Accent(c) => ui.text_colored(c, &n.title),
                    Tone::Normal => ui.text(&n.title),
                }
                if gives[i] {
                    ui.same_line();
                    pin(VALUE_OUT + i, false, ">", &|t| ui.text_colored(VALUE, t));
                }
                if !n.detail.is_empty() {
                    ui.text_disabled(&n.detail);
                }
                for k in 0..n.ins.len().max(n.outs.len()) {
                    if let Some(label) = n.ins.get(k) {
                        pin(VALUE_IN + i * 256 + k, true, label, &|t| ui.text_colored(VALUE, t));
                        if k < n.outs.len() {
                            ui.same_line();
                        }
                    }
                    if let Some(label) = n.outs.get(k) {
                        pin(OUTPUT + i * 256 + k, false, label, &|t| if n.current_out == Some(k) { ui.text_colored([0.5, 1.0, 0.6, 1.0], t) } else { text(t) });
                    }
                }
            });
        }
        for (i, l) in graph.links.iter().enumerate() {
            let Some(from) = graph.nodes.get(l.from) else { continue };
            let id = LinkId::new(LINK + i);
            let live = from.tone == Tone::Active && l.out.is_some() && from.current_out == l.out;
            let color = match l.out {
                _ if live => [0.4, 1.0, 0.5, 1.0],
                None => VALUE,
                _ if from.tone == Tone::Dim => [0.4, 0.4, 0.45, 0.7],
                _ => [0.8, 0.8, 0.9, 1.0],
            };
            let start = l.out.map_or(VALUE_OUT + l.from, |k| OUTPUT + l.from * 256 + k);
            let end = l.into.map_or(INPUT + l.to, |k| VALUE_IN + l.to * 256 + k);
            frame.link_colored(id, PinId::new(start), PinId::new(end), color, if live { 3.0 } else { 1.5 });
            if live {
                frame.flow(id, FlowDirection::Forward);
            }
        }
        // A hidden canvas has no size, and nodes not drawn yet have none.
        let on_screen = frame.screen_size()[0] > 0.0 && frame.node_size(NodeId::new(1))[0] > 0.0;
        match canvas.fit.get() {
            0 => {}
            _ if !on_screen => {}
            left => {
                if left == 1 {
                    frame.navigate_to_content(0.0);
                }
                canvas.fit.set(left - 1);
            }
        }
        frame.end();
    })
}

/// How large a node is drawn, with text lines `line` apart: its title, or its widest row of an input and an output.
fn size(ui: &Ui, n: &GNode, line: f32) -> [f32; 2] {
    let wide = |t: &str| ui.calc_text_size(t)[0];
    let title = wide(&n.title) + 2.0 * (wide(">") + LABEL_GAP / 2.0);
    let rows = n.ins.len().max(n.outs.len());
    let row = |k: usize| n.ins.get(k).map_or(0.0, |t| wide(t)) + n.outs.get(k).map_or(0.0, |t| wide(t)) + LABEL_GAP;
    let inner = (0..rows).map(row).fold(title.max(wide(&n.detail)), f32::max);
    let lines = first_row(n) + rows;
    [inner + 2.0 * PADDING, lines as f32 * line + 2.0 * PADDING]
}

/// The lines above a node's inputs and outputs.
fn first_row(n: &GNode) -> usize {
    1 + usize::from(!n.detail.is_empty())
}

/// The graph's links with where they meet the nodes.
fn edges(graph: &Graph, line: f32) -> Vec<Edge> {
    let height = |node: usize, row: Option<usize>| PADDING + line * (0.5 + row.map_or(0, |k| first_row(&graph.nodes[node]) + k) as f32);
    graph
        .links
        .iter()
        .filter(|l| l.from < graph.nodes.len() && l.to < graph.nodes.len())
        .map(|l| Edge { from: l.from, to: l.to, from_y: height(l.from, l.out), to_y: height(l.to, l.into), runs: l.out.is_some() })
        .collect()
}

/// `key` with the graph's shape: what a layout depends on, not what changes as the graph runs.
fn shape(key: u64, graph: &Graph) -> u64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    for n in &graph.nodes {
        (&n.title, &n.ins, &n.outs).hash(&mut h);
    }
    for l in &graph.links {
        (l.from, l.out, l.to, l.into).hash(&mut h);
    }
    h.finish()
}
