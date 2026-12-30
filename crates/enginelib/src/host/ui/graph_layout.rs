// The places of a node graph's nodes, in layers from left to right: a node is right of all that lead to it, the nodes of a
// layer are ordered for the fewest crossing links, and each stands level with those it is linked to. A node that only
// feeds others is in the layer just before them.

/// A link from the right side of node `from` to the left side of `to`, with the height of each end in its node.
#[derive(Clone, Copy)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub from_y: f32,
    pub to_y: f32,
    /// Whether the graph runs along it, not only a value.
    pub runs: bool,
}

/// Between two layers, two nodes of a layer, a node and a link beside it, and two graphs that are not linked.
const LAYER_GAP: f32 = 70.0;
const NODE_GAP: f32 = 18.0;
const LINK_GAP: f32 = 10.0;
const PART_GAP: f32 = 60.0;

/// Each node's top left corner, for nodes of `sizes`.
pub fn layout(sizes: &[[f32; 2]], edges: &[Edge]) -> Vec<[f32; 2]> {
    let n = sizes.len();
    let edges: Vec<Edge> = edges.iter().copied().filter(|e| e.from < n && e.to < n && e.from != e.to).collect();
    let mut parts: Vec<(Vec<(usize, [f32; 2])>, [f32; 2])> = parts(n, &edges)
        .into_iter()
        .map(|nodes| {
            let mut local = vec![usize::MAX; n];
            nodes.iter().enumerate().for_each(|(i, &g)| local[g] = i);
            let inner: Vec<Edge> =
                edges.iter().filter(|e| local[e.from] != usize::MAX).map(|e| Edge { from: local[e.from], to: local[e.to], ..*e }).collect();
            let sizes: Vec<[f32; 2]> = nodes.iter().map(|&g| sizes[g]).collect();
            let at = Part::new(sizes.clone(), inner).place();
            let size = [0, 1].map(|k| at.iter().zip(&sizes).map(|(p, s)| p[k] + s[k]).fold(0.0, f32::max));
            (nodes.into_iter().zip(at).collect(), size)
        })
        .collect();
    // The largest first; the others in rows below it, as wide as it or as a screen holding them all.
    parts.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    let area: f32 = parts.iter().map(|(_, s)| (s[0] + PART_GAP) * (s[1] + PART_GAP)).sum();
    let width = parts.iter().map(|(_, s)| s[0]).fold((area * 16.0 / 9.0).sqrt(), f32::max);
    let mut out = vec![[0.0; 2]; n];
    let (mut x, mut y, mut row) = (0.0f32, 0.0f32, 0.0f32);
    for (nodes, size) in parts {
        if x > 0.0 && x + size[0] > width {
            (x, y, row) = (0.0, y + row + PART_GAP, 0.0);
        }
        for (g, at) in nodes {
            out[g] = [x + at[0], y + at[1]];
        }
        x += size[0] + PART_GAP;
        row = row.max(size[1]);
    }
    out
}

/// The nodes of each part of the graph no link leads out of, in their order.
fn parts(n: usize, edges: &[Edge]) -> Vec<Vec<usize>> {
    let mut up: Vec<usize> = (0..n).collect();
    fn top(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    for e in edges {
        let (a, b) = (top(&mut up, e.from), top(&mut up, e.to));
        up[a.max(b)] = a.min(b);
    }
    let mut parts: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        let t = top(&mut up, i);
        parts[t].push(i);
    }
    parts.retain(|p| !p.is_empty());
    parts
}

/// One linked part, with a place in each layer a link passes through (`sizes` past `real`).
struct Part {
    real: usize,
    sizes: Vec<[f32; 2]>,
    layer: Vec<usize>,
    /// Links between neighbouring layers, left to right.
    edges: Vec<Edge>,
    layers: Vec<Vec<usize>>,
}

impl Part {
    fn new(mut sizes: Vec<[f32; 2]>, mut edges: Vec<Edge>) -> Self {
        let real = sizes.len();
        let order = without_loops(real, &mut edges);
        let layer = layers(real, &edges, &order);
        let mut all = layer.clone();
        let mut short = Vec::new();
        for e in edges {
            let (mut from, mut from_y) = (e.from, e.from_y);
            for l in layer[e.from] + 1..layer[e.to] {
                sizes.push([0.0, 0.0]);
                all.push(l);
                let to = sizes.len() - 1;
                short.push(Edge { from, to, from_y, to_y: 0.0, runs: e.runs });
                (from, from_y) = (to, 0.0);
            }
            short.push(Edge { from, from_y, ..e });
        }
        let mut part = Part { real, sizes, layer: all, edges: short, layers: Vec::new() };
        part.order(&order);
        part
    }

    /// Each node's neighbours a layer to the left (or right) with the heights of the link's ends: its own, the other's.
    fn beside(&self, right: bool) -> Vec<Vec<(usize, f32, f32)>> {
        let mut out = vec![Vec::new(); self.sizes.len()];
        for e in &self.edges {
            if right {
                out[e.from].push((e.to, e.from_y, e.to_y));
            } else {
                out[e.to].push((e.from, e.to_y, e.from_y));
            }
        }
        out
    }

    /// Orders each layer: first as a walk along the links meets the nodes, then by the middle of their neighbours for as
    /// long as that takes crossings away.
    fn order(&mut self, walk: &[usize]) {
        let count = self.layer.iter().max().map_or(0, |m| m + 1);
        let (left, right) = (self.beside(false), self.beside(true));
        let mut layers = vec![Vec::new(); count];
        let mut met = vec![false; self.sizes.len()];
        for &start in walk {
            let mut stack = vec![start];
            while let Some(i) = stack.pop() {
                if std::mem::replace(&mut met[i], true) {
                    continue;
                }
                layers[self.layer[i]].push(i);
                let mut next = right[i].clone();
                next.sort_by(|a, b| b.1.total_cmp(&a.1));
                stack.extend(next.iter().map(|x| x.0));
            }
        }
        let mut place = vec![0.0f32; self.sizes.len()];
        let number = |layers: &[Vec<usize>], place: &mut [f32]| {
            for l in layers {
                l.iter().enumerate().for_each(|(k, &i)| place[i] = k as f32);
            }
        };
        number(&layers, &mut place);
        let mut best = self.crossings(&place, count);
        self.layers = layers.clone();
        while best > 0 {
            for (beside, to_right) in [(&left, true), (&right, false)] {
                for step in 0..count {
                    let l = if to_right { step } else { count - 1 - step };
                    // Ends in one node are told apart by their height in it.
                    let key = |i: usize| {
                        let mut at: Vec<f32> = beside[i].iter().map(|&(o, _, y)| place[o] + y / (self.sizes[o][1] + 1.0)).collect();
                        at.sort_by(f32::total_cmp);
                        match at.len() {
                            0 => place[i],
                            k => (at[(k - 1) / 2] + at[k / 2]) / 2.0,
                        }
                    };
                    let mut keyed: Vec<(f32, usize)> = layers[l].iter().map(|&i| (key(i), i)).collect();
                    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
                    layers[l] = keyed.into_iter().map(|k| k.1).collect();
                    layers[l].iter().enumerate().for_each(|(k, &i)| place[i] = k as f32);
                }
            }
            let now = self.crossings(&place, count);
            if now >= best {
                break;
            }
            best = now;
            self.layers = layers.clone();
        }
    }

    /// How many pairs of links cross.
    fn crossings(&self, place: &[f32], layers: usize) -> usize {
        let mut between: Vec<Vec<(f32, f32)>> = vec![Vec::new(); layers];
        for e in &self.edges {
            let at = |i: usize, y: f32| place[i] + y / (self.sizes[i][1] + 1.0);
            between[self.layer[e.from]].push((at(e.from, e.from_y), at(e.to, e.to_y)));
        }
        let mut crossings = 0;
        for links in &mut between {
            links.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            // The ends so far, sorted: those below this one's cross it.
            let mut ends: Vec<f32> = Vec::with_capacity(links.len());
            for &(_, to) in links.iter() {
                let at = ends.partition_point(|&e| e <= to);
                crossings += ends.len() - at;
                ends.insert(at, to);
            }
        }
        crossings
    }

    fn place(self) -> Vec<[f32; 2]> {
        let (left, right) = (self.beside(false), self.beside(true));
        let mut y = vec![0.0f32; self.sizes.len()];
        for l in &self.layers {
            self.settle(l, &mut y, |_| None);
        }
        // Each layer level with the one before it, there and back, until nothing moves by a pixel; a graph this does not
        // settle has had every layer reach every other.
        for _ in 0..2 * self.layers.len() {
            let before = y.clone();
            for (beside, to_right) in [(&left, true), (&right, false)] {
                for step in 0..self.layers.len() {
                    let l = if to_right { step } else { self.layers.len() - 1 - step };
                    let old = y.clone();
                    self.settle(&self.layers[l], &mut y, |i| {
                        let b = &beside[i];
                        (!b.is_empty()).then(|| b.iter().map(|&(o, own, other)| old[o] + other - own).sum::<f32>() / b.len() as f32)
                    });
                }
            }
            if y.iter().zip(&before).all(|(a, b)| (a - b).abs() < 1.0) {
                break;
            }
        }
        let top = y[..self.real].iter().copied().fold(f32::MAX, f32::min);
        let mut x = 0.0;
        let mut at = vec![[0.0; 2]; self.real];
        for l in &self.layers {
            let width = l.iter().map(|&i| self.sizes[i][0]).fold(0.0, f32::max);
            for &i in l.iter().filter(|&&i| i < self.real) {
                at[i] = [x, y[i] - top];
            }
            x += width + LAYER_GAP;
        }
        at
    }

    /// Moves a layer's nodes, kept in order and apart, as near as they all get to where `wanted` has them (or to where they
    /// are): neighbours that would overlap move as one, to the middle of what they want.
    fn settle(&self, layer: &[usize], y: &mut [f32], wanted: impl Fn(usize) -> Option<f32>) {
        // Runs of touching nodes: the first one's place, how many, and each one's distance from the first.
        let mut runs: Vec<(f32, usize)> = Vec::new();
        let mut from_first = vec![0.0f32; layer.len()];
        let gap = |a: usize, b: usize| if a < self.real && b < self.real { NODE_GAP } else { LINK_GAP };
        let mut offset = 0.0;
        for (k, &i) in layer.iter().enumerate() {
            if k > 0 {
                offset += self.sizes[layer[k - 1]][1] + gap(layer[k - 1], i);
            }
            from_first[k] = offset;
            runs.push((wanted(i).unwrap_or(y[i]) - offset, 1));
            while let [.., a, b] = runs[..] {
                if a.0 <= b.0 {
                    break;
                }
                runs.truncate(runs.len() - 2);
                runs.push(((a.0 * a.1 as f32 + b.0 * b.1 as f32) / (a.1 + b.1) as f32, a.1 + b.1));
            }
        }
        let mut k = 0;
        for (at, count) in runs {
            for _ in 0..count {
                y[layer[k]] = at + from_first[k];
                k += 1;
            }
        }
    }
}

/// Turns the links that lead back round, and gives the nodes in an order in which every link leads on.
fn without_loops(n: usize, edges: &mut [Edge]) -> Vec<usize> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let (mut led_to, mut run_to) = (vec![false; n], vec![false; n]);
    for (k, e) in edges.iter().enumerate() {
        out[e.from].push(k);
        led_to[e.to] = true;
        run_to[e.to] |= e.runs;
    }
    // From where the graph starts running, then the nodes that only give values, then loops nothing leads into.
    let mut starts: Vec<usize> = (0..n).filter(|&i| !run_to[i] && out[i].iter().any(|&k| edges[k].runs)).collect();
    starts.extend((0..n).filter(|&i| !led_to[i]));
    starts.extend(0..n);
    #[derive(Clone, Copy, PartialEq)]
    enum Met {
        No,
        Open,
        Done,
    }
    let mut met = vec![Met::No; n];
    let mut back = Vec::new();
    let mut left = Vec::new();
    for start in starts {
        if met[start] != Met::No {
            continue;
        }
        met[start] = Met::Open;
        let mut stack = vec![(start, 0)];
        while let Some(&mut (i, ref mut next)) = stack.last_mut() {
            let Some(&k) = out[i].get(*next) else {
                met[i] = Met::Done;
                left.push(i);
                stack.pop();
                continue;
            };
            *next += 1;
            let to = edges[k].to;
            match met[to] {
                Met::No => {
                    met[to] = Met::Open;
                    stack.push((to, 0));
                }
                Met::Open => back.push(k),
                Met::Done => {}
            }
        }
    }
    for k in back {
        let e = edges[k];
        edges[k] = Edge { from: e.to, to: e.from, from_y: e.to_y, to_y: e.from_y, ..e };
    }
    left.reverse();
    left
}

/// Each node's layer: one after the last that leads to it; a node the graph does not run to, just before the first it leads
/// to.
fn layers(n: usize, edges: &[Edge], order: &[usize]) -> Vec<usize> {
    let mut layer = vec![0usize; n];
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut run_to = vec![false; n];
    for e in edges {
        out[e.from].push(e.to);
        run_to[e.to] |= e.runs;
    }
    for &i in order {
        for &t in &out[i] {
            layer[t] = layer[t].max(layer[i] + 1);
        }
    }
    for &i in order.iter().rev().filter(|&&i| !run_to[i]) {
        if let Some(first) = out[i].iter().map(|&t| layer[t]).min() {
            layer[i] = first - 1;
        }
    }
    let first = layer.iter().copied().min().unwrap_or(0);
    layer.iter_mut().for_each(|l| *l -= first);
    layer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: usize, to: usize, runs: bool) -> Edge {
        Edge { from, to, from_y: 10.0, to_y: 10.0, runs }
    }

    #[test]
    fn a_node_is_right_of_what_leads_to_it_and_level_with_it() {
        let at = layout(&[[100.0, 30.0]; 4], &[edge(0, 1, true), edge(1, 2, true), edge(3, 2, false)]);
        assert!(at[0][0] < at[1][0] && at[1][0] < at[2][0]);
        assert_eq!(at[0][1], at[1][1]);
        assert_eq!(at[3][0], at[1][0], "what only gives a value is just before what takes it");
    }

    #[test]
    fn links_that_need_not_cross_do_not() {
        let at = layout(&[[100.0, 30.0]; 4], &[edge(0, 3, true), edge(1, 2, true), edge(0, 2, true)]);
        assert_eq!(at[0][1] < at[1][1], at[3][1] < at[2][1]);
    }

    /// Any graph, loops and all: no two nodes overlap.
    #[test]
    fn nodes_do_not_overlap() {
        let n = 300;
        let sizes: Vec<[f32; 2]> = (0..n).map(|i| [80.0 + (i * 37 % 300) as f32, 30.0 + (i * 13 % 90) as f32]).collect();
        let edges: Vec<Edge> = (0..400).map(|i| edge(i * 7919 % n, i * i * 31 % n, i % 3 != 0)).collect();
        let at = layout(&sizes, &edges);
        for i in 0..n {
            for j in 0..i {
                let apart = |k: usize| at[i][k] + sizes[i][k] <= at[j][k] + 0.1 || at[j][k] + sizes[j][k] <= at[i][k] + 0.1;
                assert!(apart(0) || apart(1), "{i} and {j} overlap");
            }
        }
    }
}
