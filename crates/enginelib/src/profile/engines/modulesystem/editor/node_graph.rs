// Node graphs in the editor's windows: boxes with output pins, links, pan and zoom (the node editor of host/node_canvas).
// A window gives its graph as nodes and links; the first layout puts each node in a column by its depth, and after that
// the nodes are where the user left them (view state only, nothing is saved).

use std::cell::RefCell;
use std::collections::VecDeque;

use dear_imgui_rs::{MouseButton, Ui};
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
        // The pan (right or middle button) steers: the cursor hides and stays while the canvas pans.
        let [cx, cy] = ui.cursor_screen_pos();
        let [cw, ch] = ui.content_region_avail();
        let [mx, my] = ui.io().mouse_pos();
        let inside = ui.is_window_hovered() && mx >= cx && my >= cy && mx < cx + cw && my < cy + ch;
        let panning = crate::host::workspace::canvas_steers() && (ui.is_mouse_down(MouseButton::Right) || ui.is_mouse_down(MouseButton::Middle));
        if inside || panning {
            crate::host::workspace::ask_canvas_steers();
        }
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

/// Each node's first position, as a tidy tree: columns by depth from the nodes nothing leads to (children to the right),
/// each node centred beside the band its children take, subtrees in their own bands so a tree draws without crossings.
/// A node reached from several parents sits under the first that reaches it (breadth first); its other links are drawn
/// across.
fn layout(graph: &Graph) -> Vec<[f32; 2]> {
    const GAP: f32 = 16.0;
    let n = graph.nodes.len();
    let mut led_to = vec![false; n];
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    for l in &graph.links {
        if l.from < n && l.to < n && l.from != l.to {
            led_to[l.to] = true;
            if !next[l.from].contains(&l.to) {
                next[l.from].push(l.to);
            }
        }
    }
    // The spanning tree: each node's children are the nodes it reaches first.
    let mut depth = vec![usize::MAX; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots = Vec::new();
    let mut queue = VecDeque::new();
    let mut grow = |root: usize, depth: &mut Vec<usize>, children: &mut Vec<Vec<usize>>| {
        depth[root] = 0;
        queue.push_back(root);
        while let Some(i) = queue.pop_front() {
            for &t in &next[i] {
                if depth[t] == usize::MAX {
                    depth[t] = depth[i] + 1;
                    children[i].push(t);
                    queue.push_back(t);
                }
            }
        }
    };
    for i in (0..n).filter(|&i| !led_to[i]) {
        roots.push(i);
        grow(i, &mut depth, &mut children);
    }
    // Cycles with no root: from their first node.
    for i in 0..n {
        if depth[i] == usize::MAX {
            roots.push(i);
            grow(i, &mut depth, &mut children);
        }
    }
    let height = |i: usize| 56.0 + 24.0 * graph.nodes[i].outs.len().max(1) as f32;
    // Each tree on its own, from the bottom of its deepest subtree up, without recursion: a node's band is its children's
    // bands stacked, or its own height for a leaf; it sits at the middle of that band.
    let mut y = vec![0.0f32; n];
    // Per tree: its nodes, its height, its deepest column.
    let mut trees: Vec<(Vec<usize>, f32, usize)> = Vec::new();
    for &root in &roots {
        let mut cursor = 0.0f32;
        let mut members = Vec::new();
        let mut stack = vec![(root, false)];
        while let Some((i, done)) = stack.pop() {
            if !done {
                stack.push((i, true));
                for &c in children[i].iter().rev() {
                    stack.push((c, false));
                }
                continue;
            }
            members.push(i);
            match (children[i].first(), children[i].last()) {
                (Some(&first), Some(&last)) => {
                    let top = y[first];
                    let bottom = y[last] + height(last);
                    y[i] = ((top + bottom - height(i)) / 2.0).max(top);
                    cursor = cursor.max(y[i] + height(i) + GAP);
                }
                _ => {
                    y[i] = cursor;
                    cursor += height(i) + GAP;
                }
            }
        }
        let width = members.iter().map(|&i| depth[i]).max().unwrap_or(0);
        trees.push((members, cursor, width));
    }
    // The trees side by side in strips as tall as a wide screen's whole needs (strips are not full, so twice the area), the widest tree of a
    // strip sets the next one's place: a graph of hundreds of small trees is not one column.
    let area: f32 = trees.iter().map(|t| (t.2 + 1) as f32 * COLUMN * t.1).sum();
    let strip = (area * 9.0 / 8.0).sqrt().max(trees.iter().map(|t| t.1).fold(0.0, f32::max));
    let mut order: Vec<usize> = (0..trees.len()).collect();
    order.sort_by(|&a, &b| trees[b].1.total_cmp(&trees[a].1));
    let (mut x0, mut y0, mut widest) = (0.0f32, 0.0f32, 0usize);
    let mut at = vec![[0.0f32; 2]; n];
    for t in order {
        let (members, h, w) = &trees[t];
        if y0 > 0.0 && y0 + h > strip {
            x0 += (widest + 1) as f32 * COLUMN + COLUMN * 0.5;
            (y0, widest) = (0.0, 0);
        }
        for &i in members {
            at[i] = [x0 + depth[i] as f32 * COLUMN, y0 + y[i]];
        }
        y0 += h + GAP * 2.0;
        widest = widest.max(*w);
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(outs: usize) -> GNode {
        GNode { title: String::new(), detail: String::new(), tone: Tone::Normal, outs: vec![String::new(); outs], current_out: None }
    }

    /// Many small trees and loose nodes: no two nodes overlap, and the whole is not one tall column.
    #[test]
    fn many_trees_are_packed_without_overlap() {
        let mut g = Graph::default();
        for t in 0..200 {
            let root = g.nodes.len();
            g.nodes.push(node(2));
            for k in 0..2 {
                g.nodes.push(node(1));
                g.links.push(GLink { from: root, out: k, to: root + 1 + k });
            }
            if t % 3 == 0 {
                g.nodes.push(node(0));
            }
        }
        let at = layout(&g);
        let h = |i: usize| 56.0 + 24.0 * g.nodes[i].outs.len().max(1) as f32;
        for i in 0..at.len() {
            for j in 0..i {
                let apart = at[i][0] + 270.0 <= at[j][0] || at[j][0] + 270.0 <= at[i][0] || at[i][1] + h(i) <= at[j][1] || at[j][1] + h(j) <= at[i][1];
                assert!(apart, "{i} and {j} overlap");
            }
        }
        let tall = at.iter().enumerate().map(|(i, p)| p[1] + h(i)).fold(0.0, f32::max);
        let wide = at.iter().map(|p| p[0]).fold(0.0, f32::max);
        assert!(tall < wide * 3.0, "{tall} tall, {wide} wide");
    }
}
