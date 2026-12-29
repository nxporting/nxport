// NVN's 16 viewports, scissors and depth ranges (nvnCommandBufferSetViewports and the like), beside viewport 0's whole
// numbers that every draw reads: what a stage writing gl_ViewportIndex selects, and viewport 0's fractions.

use std::sync::Arc;

use super::cmd::Cmd;

#[derive(Clone, Debug, PartialEq)]
pub struct Viewports {
    pub rects: [[f32; 4]; 16],
    pub scissors: [[i32; 4]; 16],
    pub depth: [[f32; 2]; 16],
    /// `rects[0]` is viewport 0 (its whole numbers are rounded).
    pub exact: bool,
    /// A viewport above 0 was set.
    pub several: bool,
}

const NONE: Viewports = Viewports { rects: [[0.0; 4]; 16], scissors: [[0; 4]; 16], depth: [[0.0, 1.0]; 16], exact: false, several: false };

fn set<T: Copy>(to: &mut [T; 16], first: u8, from: &[T]) -> bool {
    for (t, f) in to.iter_mut().skip(first as usize).zip(from) {
        *t = *f;
    }
    first as usize + from.len() > 1
}

/// Applies a command that sets several, or a viewport that is not in whole pixels. Returns element 0 for the caller's own
/// state, where the command has it.
pub fn apply(to: &mut Option<Arc<Viewports>>, c: &Cmd) -> Option<Cmd> {
    let v = Arc::make_mut(to.get_or_insert_with(|| Arc::new(NONE)));
    match c {
        Cmd::SetViewports { first, rects } => {
            v.several |= set(&mut v.rects, *first, rects);
            let [x, y, w, h] = *rects.first().filter(|_| *first == 0)?;
            v.exact = true;
            Some(Cmd::SetViewport { x: x.round() as i32, y: y.round() as i32, w: w.round() as i32, h: h.round() as i32 })
        }
        Cmd::SetScissors { first, rects } => {
            v.several |= set(&mut v.scissors, *first, rects);
            let [x, y, w, h] = *rects.first().filter(|_| *first == 0)?;
            Some(Cmd::SetScissor { x, y, w, h })
        }
        Cmd::SetDepthRanges { first, ranges } => {
            v.several |= set(&mut v.depth, *first, ranges);
            let [near, far] = *ranges.first().filter(|_| *first == 0)?;
            Some(Cmd::SetDepthRange { near, far })
        }
        _ => None,
    }
}

/// Viewport 0 was set in whole numbers.
pub fn whole(to: &mut Option<Arc<Viewports>>) {
    if to.as_ref().is_some_and(|v| v.exact) {
        Arc::make_mut(to.as_mut().unwrap()).exact = false;
    }
}

/// Viewport 0's rectangle with its fractions, where it has any.
pub fn exact(v: &Option<Arc<Viewports>>) -> Option<[f32; 4]> {
    v.as_ref().filter(|v| v.exact).map(|v| v.rects[0])
}

/// The others, where the game set any.
pub fn several(v: &Option<Arc<Viewports>>) -> Option<&Arc<Viewports>> {
    v.as_ref().filter(|v| v.several)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrays_set_a_part_and_whole_numbers_replace_fractions() {
        let mut v = None;
        let zero = apply(&mut v, &Cmd::SetViewports { first: 0, rects: vec![[0.5, 1.0, 10.5, 20.0]] });
        assert!(matches!(zero, Some(Cmd::SetViewport { y: 1, h: 20, .. })));
        assert_eq!(exact(&v), Some([0.5, 1.0, 10.5, 20.0]));
        assert!(several(&v).is_none());
        whole(&mut v);
        assert_eq!(exact(&v), None);
        assert!(apply(&mut v, &Cmd::SetScissors { first: 2, rects: vec![[1, 2, 3, 4], [5, 6, 7, 8]] }).is_none());
        let s = several(&v).unwrap();
        assert_eq!((s.scissors[2], s.scissors[3], s.scissors[4]), ([1, 2, 3, 4], [5, 6, 7, 8], [0; 4]));
    }
}
