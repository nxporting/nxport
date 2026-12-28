// NVN primitive restart on hosts with Metal's rules.

/// Whether `v` contains `x`, four indices per 64-bit word (a lane equals x iff it is zero after XOR; the classic
/// has-zero-lane test, which has no false positives). ~4x the element-by-element scan.
fn contains_u16(v: &[u16], x: u16) -> bool {
    const LO: u64 = 0x0001_0001_0001_0001;
    const HI: u64 = 0x8000_8000_8000_8000;
    let pat = x as u64 * LO;
    let (head, words, tail) = unsafe { v.align_to::<u64>() };
    if head.contains(&x) || tail.contains(&x) {
        return true;
    }
    for c in words.chunks(4) {
        let mut hit = 0u64;
        for &w in c {
            let y = w ^ pat;
            hit |= y.wrapping_sub(LO) & !y & HI;
        }
        if hit != 0 {
            return true;
        }
    }
    false
}

/// `n` indices at `addr` copied through the render-target guard's second mappings when they lie on a page it holds
/// (reading them in place would end the hold); None: read them in place.
unsafe fn guest_indices<T: Copy + Default>(addr: u64, n: usize) -> Option<Vec<T>> {
    #[cfg(nx_native)]
    return crate::gpu::metal::rt_guard::guest_copy::<T>(addr as usize, n);
    #[cfg(not(nx_native))]
    {
        let _ = (addr, n);
        None
    }
}

/// NVN primitive restart for an indexed draw whose indices contain the restart value (None: draw as is). Metal restarts
/// only strips, only on 0xFFFF / 0xFFFFFFFF, and compares after adding the base vertex: TotK's strips use restart index
/// 0xFFFF with base vertices in the thousands, so the restart would become a real (garbage) vertex. The rewrite produces
/// 32-bit indices with the base vertex added: strips keep a 0xFFFFFFFF restart (Metal's own), lists drop the unfinished primitive at each restart (NVN/GL rules).
pub unsafe fn restart_rewrite(
    mode: i32,
    index_type: i32,
    addr: u64,
    count: i32,
    restart: u32,
    base_vertex: i32,
) -> Option<Vec<u32>> {
    if addr < 0x10000 || count <= 0 {
        return None;
    }
    let n = count as usize;
    // Checked before anything is allocated: most indexed draws contain no restart index.
    let values: Vec<u32> = match index_type {
        0 => {
            let held = guest_indices::<u8>(addr, n);
            let v = held.as_deref().unwrap_or_else(|| std::slice::from_raw_parts(addr as *const u8, n));
            if restart > 0xFF || !v.contains(&(restart as u8)) {
                return None;
            }
            v.iter().map(|&x| x as u32).collect()
        }
        1 => {
            let held = guest_indices::<u16>(addr, n);
            let v = held.as_deref().unwrap_or_else(|| std::slice::from_raw_parts(addr as *const u16, n));
            if restart > 0xFFFF || !contains_u16(v, restart as u16) {
                return None;
            }
            v.iter().map(|&x| x as u32).collect()
        }
        2 => {
            let held = guest_indices::<u32>(addr, n);
            let v = held.as_deref().unwrap_or_else(|| std::slice::from_raw_parts(addr as *const u32, n));
            if !v.contains(&restart) {
                return None;
            }
            v.to_vec()
        }
        _ => return None,
    };
    let rebase = |v: u32| (v as i64 + base_vertex as i64).clamp(0, u32::MAX as i64 - 1) as u32;
    let per_prim = match mode {
        0 => 1,     // points
        1 => 2,     // lines
        4 => 3,     // triangles
        3 | 5 => 0, // line strip, triangle strip: Metal restarts these itself
        _ => return None,
    };
    let mut out = Vec::with_capacity(n);
    if per_prim == 0 {
        out.extend(
            values
                .iter()
                .map(|&v| if v == restart { u32::MAX } else { rebase(v) }),
        );
    } else {
        let mut cur = Vec::with_capacity(3);
        for &v in &values {
            if v == restart {
                cur.clear();
                continue;
            }
            cur.push(rebase(v));
            if cur.len() == per_prim {
                out.extend_from_slice(&cur);
                cur.clear();
            }
        }
    }
    Some(out)
}

/// Whether NVN primitive mode `mode` has no Metal equivalent and is drawn as a list (emulated_indices): line loops,
/// triangle fans, quads, quad strips, polygons and the adjacency modes (without a geometry stage the adjacent vertices
/// are only inputs to it, so these rasterize as the plain primitives).
pub fn emulated_mode(mode: i32) -> bool {
    matches!(mode, 2 | 6..=13)
}

/// Whether a draw in NVN primitive mode `mode` is drawn as a list through generated indices: the modes Metal lacks, and,
/// where the fragment stage has flat inputs (`flat`), every line and triangle mode, so each primitive's provoking vertex
/// can lead (provoking_last_indices).
pub fn drawn_as_list(mode: i32, flat: bool) -> bool {
    emulated_mode(mode) || (flat && matches!(mode, 1 | 3 | 4 | 5))
}

/// The generated list for a draw that drawn_as_list says is one.
pub fn list_indices(mode: i32, flat: bool, vertices: impl Iterator<Item = u32>, restart: Option<u32>) -> Vec<u32> {
    if flat {
        provoking_last_indices(mode, vertices, restart)
    } else {
        emulated_indices(mode, vertices, restart)
    }
}

/// The list (lines for a line loop and the line adjacency modes, else triangles) that draws `vertices` in NVN primitive
/// mode `mode`, restarting at each `restart` value (GL rules: the unfinished primitive is dropped). A quad's triangles
/// both end in its last vertex, which flat inputs come from.
pub fn emulated_indices(mode: i32, vertices: impl Iterator<Item = u32>, restart: Option<u32>) -> Vec<u32> {
    let mut out = Vec::new();
    let mut seg: Vec<u32> = Vec::new();
    let flush = |seg: &mut Vec<u32>, out: &mut Vec<u32>| {
        let s = &seg[..];
        match mode {
            2 if s.len() >= 2 => {
                for i in 0..s.len() {
                    out.extend_from_slice(&[s[i], s[(i + 1) % s.len()]]);
                }
            }
            6 | 9 => {
                for i in 1..s.len().saturating_sub(1) {
                    out.extend_from_slice(&[s[0], s[i], s[i + 1]]);
                }
            }
            7 => {
                for q in s.chunks_exact(4) {
                    out.extend_from_slice(&[q[0], q[1], q[3], q[1], q[2], q[3]]);
                }
            }
            8 => {
                for i in (0..s.len().saturating_sub(3)).step_by(2) {
                    let (a, b, c, d) = (s[i], s[i + 1], s[i + 3], s[i + 2]);
                    out.extend_from_slice(&[a, b, c, d, a, c]);
                }
            }
            // LINES_ADJACENCY: each 4 vertices, the line from the second to the third.
            10 => {
                for q in s.chunks_exact(4) {
                    out.extend_from_slice(&[q[1], q[2]]);
                }
            }
            // LINE_STRIP_ADJACENCY: the first and last vertices are adjacency only.
            11 => {
                for i in 1..s.len().saturating_sub(2) {
                    out.extend_from_slice(&[s[i], s[i + 1]]);
                }
            }
            // TRIANGLES_ADJACENCY: each 6 vertices, the triangle of the even ones.
            12 => {
                for q in s.chunks_exact(6) {
                    out.extend_from_slice(&[q[0], q[2], q[4]]);
                }
            }
            // TRIANGLE_STRIP_ADJACENCY: triangle j of the even vertices 2j, 2j + 2, 2j + 4, every other one wound the other
            // way (GL's table for the mode), each led by its vertex 2j, the provoking one under FIRST.
            13 => {
                let n = s.len().saturating_sub(4) / 2;
                for j in 0..n {
                    let (a, b, c) = (s[2 * j], s[2 * j + 2], s[2 * j + 4]);
                    out.extend_from_slice(&if j % 2 == 0 { [a, b, c] } else { [a, c, b] });
                }
            }
            _ => {}
        }
        seg.clear();
    };
    for v in vertices {
        if Some(v) == restart {
            flush(&mut seg, &mut out);
        } else {
            seg.push(v);
        }
    }
    flush(&mut seg, &mut out);
    out
}

/// Puts the vertex flat inputs come from under NVN's provoking vertex FIRST at the head of each triangle of `list`
/// (emulated_indices of `mode`): a quad is split along the diagonal through its first vertex, which leads both halves; a
/// fan's triangle takes its second vertex, not the fan's centre (GL's table), and keeps its winding.
pub fn first_vertex_leads(mode: i32, list: &mut [u32]) {
    if mode == 6 {
        list.chunks_exact_mut(3).for_each(|t| t.rotate_left(1));
        return;
    }
    for t in list.chunks_exact_mut(6) {
        // The quad's vertices in the order around it.
        let [a, b, c, d] = match mode {
            7 => [t[0], t[1], t[4], t[2]],
            8 => [t[0], t[1], t[2], t[3]],
            _ => return,
        };
        t.copy_from_slice(&[a, b, c, a, c, d]);
    }
}

/// The list that draws `vertices` in NVN primitive mode `mode` with each primitive's provoking vertex first, for NVN's
/// default provoking vertex LAST (GL's table: the last vertex of a line, a list or strip triangle and a fan triangle, a
/// quad's fourth vertex, a polygon's first) on hosts whose flat inputs come from the first vertex. Triangles keep their
/// winding (a rotation of the GL vertex order); a quad is split along the diagonal through its fourth vertex so both
/// halves have it. Points and patches are returned as they are.
pub fn provoking_last_indices(mode: i32, vertices: impl Iterator<Item = u32>, restart: Option<u32>) -> Vec<u32> {
    let mut out = Vec::new();
    let mut seg: Vec<u32> = Vec::new();
    let flush = |seg: &mut Vec<u32>, out: &mut Vec<u32>| {
        let s = &seg[..];
        let n = s.len();
        match mode {
            0 | 14 => out.extend_from_slice(s),
            1 => {
                for l in s.chunks_exact(2) {
                    out.extend_from_slice(&[l[1], l[0]]);
                }
            }
            2 if n >= 2 => {
                for i in 0..n {
                    out.extend_from_slice(&[s[(i + 1) % n], s[i]]);
                }
            }
            3 => {
                for i in 0..n.saturating_sub(1) {
                    out.extend_from_slice(&[s[i + 1], s[i]]);
                }
            }
            4 => {
                for t in s.chunks_exact(3) {
                    out.extend_from_slice(&[t[2], t[0], t[1]]);
                }
            }
            5 => {
                for i in 0..n.saturating_sub(2) {
                    let (a, b, c) = if i % 2 == 0 { (s[i], s[i + 1], s[i + 2]) } else { (s[i + 1], s[i], s[i + 2]) };
                    out.extend_from_slice(&[c, a, b]);
                }
            }
            6 => {
                for i in 1..n.saturating_sub(1) {
                    out.extend_from_slice(&[s[i + 1], s[0], s[i]]);
                }
            }
            7 => {
                for q in s.chunks_exact(4) {
                    out.extend_from_slice(&[q[3], q[0], q[1], q[3], q[1], q[2]]);
                }
            }
            8 => {
                for i in (0..n.saturating_sub(3)).step_by(2) {
                    let (a, b, c, d) = (s[i], s[i + 1], s[i + 3], s[i + 2]);
                    out.extend_from_slice(&[c, a, b, c, d, a]);
                }
            }
            9 => {
                for i in 1..n.saturating_sub(1) {
                    out.extend_from_slice(&[s[0], s[i], s[i + 1]]);
                }
            }
            10 => {
                for q in s.chunks_exact(4) {
                    out.extend_from_slice(&[q[2], q[1]]);
                }
            }
            11 => {
                for i in 1..n.saturating_sub(2) {
                    out.extend_from_slice(&[s[i + 1], s[i]]);
                }
            }
            12 => {
                for q in s.chunks_exact(6) {
                    out.extend_from_slice(&[q[4], q[0], q[2]]);
                }
            }
            13 => {
                let k = n.saturating_sub(4) / 2;
                for j in 0..k {
                    let (a, b, c) = (s[2 * j], s[2 * j + 2], s[2 * j + 4]);
                    out.extend_from_slice(&if j % 2 == 0 { [c, a, b] } else { [c, b, a] });
                }
            }
            _ => {}
        }
        seg.clear();
    };
    for v in vertices {
        if Some(v) == restart {
            flush(&mut seg, &mut out);
        } else {
            seg.push(v);
        }
    }
    flush(&mut seg, &mut out);
    out
}

/// An indexed draw's guest indices as a geometry stage takes them, without the base vertex: as they are without restart;
/// with it, whole primitives only and strips, loops and fans as lists, each triangle's vertices in the order the stage sees.
pub unsafe fn input_elements(mode: i32, index_type: i32, addr: u64, count: i32, restart: Option<u32>) -> Vec<u32> {
    let values = guest_elements(index_type, addr, count);
    match restart {
        Some(r) => input_lists(mode, &values, r),
        None => values,
    }
}

fn input_lists(mode: i32, values: &[u32], restart: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for s in values.split(|&v| v == restart) {
        let n = s.len();
        let whole = |k: usize| &s[..n / k * k];
        match mode {
            1 => out.extend_from_slice(whole(2)),
            2 if n >= 2 => (0..n).for_each(|i| out.extend([s[i], s[(i + 1) % n]])),
            3 => s.windows(2).for_each(|w| out.extend_from_slice(w)),
            4 => out.extend_from_slice(whole(3)),
            5 => s.windows(3).enumerate().for_each(|(i, w)| out.extend(if i & 1 == 0 { [w[0], w[1], w[2]] } else { [w[1], w[0], w[2]] })),
            6 => (1..n.saturating_sub(1)).for_each(|i| out.extend([s[0], s[i], s[i + 1]])),
            10 => out.extend_from_slice(whole(4)),
            11 => s.windows(4).for_each(|w| out.extend_from_slice(w)),
            12 => out.extend_from_slice(whole(6)),
            0 => out.extend_from_slice(s),
            _ => {}
        }
    }
    out
}

/// emulated_indices of an indexed draw's guest indices, with the base vertex added (32-bit output).
pub unsafe fn emulated_elements(
    mode: i32,
    index_type: i32,
    addr: u64,
    count: i32,
    restart: Option<u32>,
    base_vertex: i32,
    flat: bool,
) -> Vec<u32> {
    let values = guest_elements(index_type, addr, count);
    let rebase = |v: u32| (v as i64 + base_vertex as i64).clamp(0, u32::MAX as i64 - 1) as u32;
    list_indices(mode, flat, values.into_iter(), restart).into_iter().map(rebase).collect()
}

/// An indexed draw's guest indices as 32-bit ones.
unsafe fn guest_elements(index_type: i32, addr: u64, count: i32) -> Vec<u32> {
    if addr < 0x10000 || count <= 0 {
        return Vec::new();
    }
    let n = count as usize;
    fn widen<T: Copy + Default + Into<u32>>(addr: u64, n: usize) -> Vec<u32> {
        let held = unsafe { guest_indices::<T>(addr, n) };
        let v = held.as_deref().unwrap_or_else(|| unsafe { std::slice::from_raw_parts(addr as *const T, n) });
        v.iter().map(|&x| x.into()).collect()
    }
    match index_type {
        0 => widen::<u8>(addr, n),
        1 => widen::<u16>(addr, n),
        2 => widen::<u32>(addr, n),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod input_tests {
    use super::input_lists;

    #[test]
    fn restarts_end_strips() {
        assert_eq!(input_lists(5, &[0, 1, 2, 3, 9, 4, 5, 6], 9), [0, 1, 2, 2, 1, 3, 4, 5, 6]);
        assert_eq!(input_lists(4, &[0, 1, 9, 2, 3, 4], 9), [2, 3, 4]);
        assert_eq!(input_lists(3, &[0, 1, 2, 9, 3], 9), [0, 1, 1, 2]);
    }
}

#[cfg(test)]
mod emulated_tests {
    use super::emulated_indices as e;
    #[test]
    fn modes() {
        assert_eq!(e(7, 0..8, None), vec![0, 1, 3, 1, 2, 3, 4, 5, 7, 5, 6, 7]);
        assert_eq!(e(6, 0..5, None), vec![0, 1, 2, 0, 2, 3, 0, 3, 4]);
        assert_eq!(e(8, 0..6, None), vec![0, 1, 3, 2, 0, 3, 2, 3, 5, 4, 2, 5]);
        assert_eq!(e(2, 0..3, None), vec![0, 1, 1, 2, 2, 0]);
        assert_eq!(e(6, [0, 1, 2, 9, 3, 4, 5, 6].into_iter(), Some(9)), vec![0, 1, 2, 3, 4, 5, 3, 5, 6]);
        assert_eq!(e(7, 0..6, None), vec![0, 1, 3, 1, 2, 3]);
        assert_eq!(e(10, 0..8, None), vec![1, 2, 5, 6]);
        assert_eq!(e(11, 0..5, None), vec![1, 2, 2, 3]);
        assert_eq!(e(12, 0..12, None), vec![0, 2, 4, 6, 8, 10]);
        assert_eq!(e(13, 0..6, None), vec![0, 2, 4]);
        assert_eq!(e(13, 0..10, None), vec![0, 2, 4, 2, 6, 4, 4, 6, 8]);
    }
}

#[cfg(test)]
mod provoking_tests {
    use super::{emulated_indices, provoking_last_indices as p, first_vertex_leads};

    #[test]
    fn first_vertex_leads_quads_and_fans() {
        let split = |mode, n| {
            let mut v = emulated_indices(mode, 0..n, None);
            first_vertex_leads(mode, &mut v);
            v
        };
        assert_eq!(split(7, 8), [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
        assert_eq!(split(8, 6), [0, 1, 3, 0, 3, 2, 2, 3, 5, 2, 5, 4]);
        assert_eq!(split(6, 5), [1, 2, 0, 2, 3, 0, 3, 4, 0]);
        assert_eq!(split(2, 3), emulated_indices(2, 0..3, None));
    }

    /// The triangle (a, b, c) rotated so `first` leads: the same winding.
    fn rotation_of(t: &[u32], u: &[u32]) -> bool {
        (0..3).any(|r| (0..3).all(|k| t[(k + r) % 3] == u[k]))
    }

    #[test]
    fn last_vertex_leads() {
        // Lists: triangle i's provoking vertex is 3i + 2.
        assert_eq!(p(4, 0..6, None), vec![2, 0, 1, 5, 3, 4]);
        // Strips: triangle i's is i + 2; odd triangles keep GL's swapped order.
        assert_eq!(p(5, 0..5, None), vec![2, 0, 1, 3, 2, 1, 4, 2, 3]);
        // Fans: i + 2.
        assert_eq!(p(6, 0..5, None), vec![2, 0, 1, 3, 0, 2, 4, 0, 3]);
        // Quads: the fourth vertex in both halves.
        assert_eq!(p(7, 0..4, None), vec![3, 0, 1, 3, 1, 2]);
        // Lines and strips of lines: the second vertex.
        assert_eq!(p(1, 0..4, None), vec![1, 0, 3, 2]);
        assert_eq!(p(3, 0..3, None), vec![1, 0, 2, 1]);
        // Polygons: the first.
        assert_eq!(p(9, 0..4, None), vec![0, 1, 2, 0, 2, 3]);
        // Restart drops the unfinished primitive and starts a new one.
        assert_eq!(p(4, [0, 1, 2, 9, 3, 4, 5].into_iter(), Some(9)), vec![2, 0, 1, 5, 3, 4]);
    }

    #[test]
    fn winding_kept() {
        // Fans, quad strips and the triangle adjacency modes: each triangle a rotation of the plain emulation's.
        for mode in [6, 8, 12, 13] {
            let a = emulated_indices(mode, 0..12, None);
            let b = p(mode, 0..12, None);
            assert_eq!(a.len(), b.len(), "mode {mode}");
            for (t, u) in a.chunks(3).zip(b.chunks(3)) {
                assert!(rotation_of(t, u), "mode {mode}: {t:?} vs {u:?}");
            }
        }
    }
}

#[cfg(test)]
mod contains_u16_tests {
    #[test]
    fn matches_slice_contains() {
        let mut seed = 0x1234_5678u32;
        for len in 0..80usize {
            for &x in &[0u16, 1, 0x7FFF, 0x8000, 0xFFFE, 0xFFFF] {
                for off in 0..4 {
                    let mut v: Vec<u16> = (0..len + off)
                        .map(|_| {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            (seed >> 16) as u16 | 1
                        })
                        .collect();
                    v.retain(|&y| y != x);
                    v.resize(len + off, if x == 1 { 2 } else { 1 });
                    let s = &v[off.min(v.len())..];
                    assert_eq!(super::contains_u16(s, x), s.contains(&x));
                    if !s.is_empty() {
                        let mut w = s.to_vec();
                        let i = (seed as usize) % w.len();
                        w[i] = x;
                        assert!(
                            super::contains_u16(&w, x),
                            "len {} x {:#x} at {}",
                            w.len(),
                            x,
                            i
                        );
                    }
                }
            }
        }
    }
}
