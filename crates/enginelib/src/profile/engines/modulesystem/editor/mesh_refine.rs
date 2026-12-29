// Finer triangles where a mesh needs them: a triangle is halved across its longest edge, and so is the one on the other side of
// that edge, so the surface stays whole.

use std::collections::HashMap;

/// Triangles by their vertices, each with a material.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Triangles {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<([u32; 3], u32)>,
}

/// An edge, the same from both of its sides.
type Edge = (u32, u32);

fn edge(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

impl Triangles {
    fn length(&self, (a, b): Edge) -> f32 {
        let (a, b) = (self.vertices[a as usize], self.vertices[b as usize]);
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
    }

    /// Which side of `t` is its longest (from its corner k to the next); of two as long, the one both triangles at it pick.
    fn longest(&self, t: [u32; 3]) -> usize {
        let of = |k: usize| edge(t[k], t[(k + 1) % 3]);
        (0..3).max_by(|&i, &j| self.length(of(i)).total_cmp(&self.length(of(j))).then(of(i).cmp(&of(j)))).unwrap_or(0)
    }

    /// The length of the longest side of the triangle with these corners.
    pub fn longest_side(t: [[f32; 3]; 3]) -> f32 {
        (0..3).map(|i| (0..3).map(|k| (t[i][k] - t[(i + 1) % 3][k]).powi(2)).sum::<f32>().sqrt()).fold(0.0, f32::max)
    }

    /// Halves the triangles that `coarse(corners)` takes, and those that must follow, until it takes none.
    pub fn refine(&mut self, coarse: impl Fn([[f32; 3]; 3]) -> bool) {
        // Which triangles are not yet known to be fine enough: all, then those the last round made.
        let mut new = vec![true; self.triangles.len()];
        loop {
            // The edges to halve. A triangle with one that is not its longest is halved across its longest first.
            let mut halved: HashMap<Edge, u32> = HashMap::new();
            let mut last = 0;
            for ((t, _), _) in self.triangles.iter().zip(&new).filter(|(_, new)| **new) {
                if coarse(t.map(|v| self.vertices[v as usize])) {
                    let k = self.longest(*t);
                    halved.insert(edge(t[k], t[(k + 1) % 3]), 0);
                }
            }
            if halved.is_empty() {
                return;
            }
            while halved.len() != last {
                last = halved.len();
                for (t, _) in &self.triangles {
                    if (0..3).any(|k| halved.contains_key(&edge(t[k], t[(k + 1) % 3]))) {
                        let k = self.longest(*t);
                        halved.insert(edge(t[k], t[(k + 1) % 3]), 0);
                    }
                }
            }
            for (&(a, b), middle) in &mut halved {
                let (a, b) = (self.vertices[a as usize], self.vertices[b as usize]);
                *middle = self.vertices.len() as u32;
                self.vertices.push(std::array::from_fn(|k| (a[k] + b[k]) * 0.5));
            }
            let mut out = Vec::with_capacity(self.triangles.len() + halved.len() * 2);
            let mut made = Vec::with_capacity(out.capacity());
            for &(t, material) in &self.triangles {
                let k = self.longest(t);
                let [a, b, c] = [t[k], t[(k + 1) % 3], t[(k + 2) % 3]];
                let Some(&m) = halved.get(&edge(a, b)) else {
                    out.push((t, material));
                    made.push(false);
                    continue;
                };
                // The halves (a, m, c) and (m, b, c), each across its outer side where that is halved too.
                match halved.get(&edge(c, a)) {
                    Some(&n) => out.extend([([a, m, n], material), ([n, m, c], material)]),
                    None => out.push(([a, m, c], material)),
                }
                match halved.get(&edge(b, c)) {
                    Some(&n) => out.extend([([m, b, n], material), ([m, n, c], material)]),
                    None => out.push(([m, b, c], material)),
                }
                made.resize(out.len(), true);
            }
            self.triangles = out;
            new = made;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twice the area seen from above, its sign the way the triangle is wound.
    fn above(m: &Triangles, t: [u32; 3]) -> f32 {
        let [a, b, c] = t.map(|v| m.vertices[v as usize]);
        (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0])
    }

    #[test]
    fn a_hill_on_flat_ground() {
        // A field of 3 x 3 squares of 20 m, two triangles each, two materials.
        let mut m = Triangles::default();
        for z in 0..4 {
            m.vertices.extend((0..4).map(|x| [x as f32 * 20.0, 0.0, z as f32 * 20.0]));
        }
        for (x, z) in (0..9).map(|i| (i % 3, i / 3)) {
            let v = z * 4 + x;
            m.triangles.extend([([v, v + 4, v + 1], x), ([v + 1, v + 4, v + 5], x)]);
        }
        let before = m.clone();
        // The edit: 3 m around a point inside one triangle.
        let near = |p: [f32; 3]| (p[0] - 27.0).hypot(p[2] - 26.0) < 3.0;
        let texels: Vec<[f32; 3]> = (0..240).flat_map(|x| (0..240).map(move |z| [x as f32 * 0.25, 0.0, z as f32 * 0.25])).filter(|&p| near(p)).collect();
        let inside = |[a, b, c]: [[f32; 3]; 3], p: [f32; 3]| {
            let side = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (p[2] - a[2]) - (b[2] - a[2]) * (p[0] - a[0]);
            let s = [side(a, b), side(b, c), side(c, a)];
            s.iter().all(|&v| v <= 0.0) || s.iter().all(|&v| v >= 0.0)
        };
        let coarse = |t: [[f32; 3]; 3]| {
            let long = (0..3).map(|k| (t[k][0] - t[(k + 1) % 3][0]).hypot(t[k][2] - t[(k + 1) % 3][2])).fold(0.0, f32::max);
            long > 0.5 && texels.iter().any(|&p| inside(t, p))
        };
        m.refine(coarse);
        // The same ground, wound the same way, by material too.
        for material in 0..3 {
            let area = |m: &Triangles| m.triangles.iter().filter(|t| t.1 == material).map(|t| above(m, t.0)).sum::<f32>();
            assert!((area(&m) - area(&before)).abs() < 0.01);
        }
        assert!(m.triangles.iter().all(|t| above(&m, t.0) < 0.0));
        // No cracks: each side is of two triangles, or on the field's border.
        let mut sides: HashMap<Edge, u32> = HashMap::new();
        m.triangles.iter().for_each(|(t, _)| (0..3).for_each(|k| *sides.entry(edge(t[k], t[(k + 1) % 3])).or_default() += 1));
        for (&(a, b), &n) in &sides {
            let (a, b) = (m.vertices[a as usize], m.vertices[b as usize]);
            let border = [0, 2].iter().any(|&k| a[k] == b[k] && (a[k] == 0.0 || a[k] == 60.0));
            assert_eq!(n, if border { 1 } else { 2 }, "{a:?} {b:?}");
        }
        // Fine at the edit, few elsewhere.
        assert!(m.triangles.iter().all(|t| !coarse(t.0.map(|v| m.vertices[v as usize]))));
        let far = m.triangles.iter().filter(|t| t.0.iter().all(|&v| (m.vertices[v as usize][0] - 27.0).hypot(m.vertices[v as usize][2] - 26.0) > 12.0)).count();
        assert!(far < 60, "{far} triangles away from the edit, {} in all", m.triangles.len());
    }
}
