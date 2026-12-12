// agl::utl::DevTools: agl's developer drawing (lines, boxes, axes) into a 3D layer with the draw_imm shader, which the
// editor uses to show what has no model (areas, volumes). Each game supplies where its copies of the functions are; a
// function the game no longer has is built here from the ones it does, as agl builds it.

use std::sync::OnceLock;

/// Where the game's DevTools functions are (main + offset), and sead's render-state context, which DevTools' callers apply
/// first (beginDrawImm sets the shader and its matrices only).
pub struct Addrs {
    /// sead::GraphicsContext::GraphicsContext() (default state)
    pub graphics_context_new: usize,
    /// sead::GraphicsContext::apply(DrawContext*) const
    pub graphics_context_apply: usize,
    /// beginDrawImm(DrawContext*, const Matrix34f& view, const Matrix44f& projection)
    pub begin_draw_imm: usize,
    /// drawLineImm(DrawContext*, const Vector3f& from, const Vector3f& to, const Color4f&, float width)
    pub draw_line_imm: usize,
    /// drawAxisImm(DrawContext*, const Matrix34f&, float length, float width, float alpha)
    pub draw_axis_imm: usize,
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();

pub fn set(addrs: Addrs) {
    let _ = ADDRS.set(addrs);
}

fn func(offset: impl Fn(&Addrs) -> usize) -> Option<usize> {
    let base = crate::guest::exec::crash_handler::get_guest_base();
    ADDRS.get().filter(|_| base != 0).map(|a| base + offset(a))
}

/// Where a version of sead keeps what this sets of a sead::GraphicsContext (from its constructor and apply), given by the
/// game's profile: its size, whether it tests and writes depth (bytes), the faces it culls (an NVN face).
pub struct Layout {
    pub context_size: usize,
    pub depth_test: usize,
    pub depth_write: usize,
    pub cull_face: usize,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// NVN face: none.
const FACE_NONE: u8 = 0;

/// Sets the render state DevTools lines are drawn with: sead's defaults (depth test, alpha blending), no face culling and
/// no depth writes, so debug shapes are hidden by the scene but never hide it; with `on_top`, no depth test.
pub unsafe fn apply_line_state(ctx: u64, on_top: bool) -> bool {
    let (Some(new), Some(apply), Some(l)) = (func(|a| a.graphics_context_new), func(|a| a.graphics_context_apply), LAYOUT.get())
    else {
        return false;
    };
    let mut gc = vec![0u64; l.context_size.div_ceil(8)];
    let p = gc.as_mut_ptr() as *mut u8;
    crate::guest::call(new, &[p as u64]);
    *p.add(l.depth_test) = !on_top as u8;
    *p.add(l.depth_write) = 0;
    *p.add(l.cull_face) = FACE_NONE;
    crate::guest::call(apply, &[p as u64, ctx]);
    true
}

pub type Vec3 = [f32; 3];
pub type Color = [f32; 4];

/// Sets the draw_imm shader up for lines in world space seen through `view` (row-major 3x4) and `projection` (4x4).
pub unsafe fn begin_draw_imm(ctx: u64, view: *const [f32; 12], projection: *const [f32; 16]) -> bool {
    let Some(f) = func(|a| a.begin_draw_imm) else { return false };
    crate::guest::call(f, &[ctx, view as u64, projection as u64]);
    true
}

pub unsafe fn draw_line_imm(ctx: u64, from: &Vec3, to: &Vec3, color: &Color, width: f32) {
    if let Some(f) = func(|a| a.draw_line_imm) {
        crate::guest::call_with_f32s(f, &[ctx, from as *const _ as u64, to as *const _ as u64, color as *const _ as u64], &[width]);
    }
}

/// The axes of a matrix (row-major 3x4) at its origin: x red, y green, z blue.
pub unsafe fn draw_axis_imm(ctx: u64, matrix: &[f32; 12], length: f32, width: f32, alpha: f32) {
    if let Some(f) = func(|a| a.draw_axis_imm) {
        crate::guest::call_with_f32s(f, &[ctx, matrix as *const _ as u64], &[length, width, alpha]);
    }
}

/// drawBoundBoxImm: the box's twelve edges as lines, as agl draws it.
pub unsafe fn draw_bound_box_imm(ctx: u64, min: &Vec3, max: &Vec3, color: &Color, width: f32) {
    let c = |x: bool, y: bool, z: bool| -> Vec3 {
        [if x { max[0] } else { min[0] }, if y { max[1] } else { min[1] }, if z { max[2] } else { min[2] }]
    };
    for (a, b) in [
        ((false, false, false), (true, false, false)),
        ((false, false, false), (false, true, false)),
        ((false, false, false), (false, false, true)),
        ((true, true, true), (false, true, true)),
        ((true, true, true), (true, false, true)),
        ((true, true, true), (true, true, false)),
        ((true, false, false), (true, true, false)),
        ((true, false, false), (true, false, true)),
        ((false, true, false), (true, true, false)),
        ((false, true, false), (false, true, true)),
        ((false, false, true), (true, false, true)),
        ((false, false, true), (false, true, true)),
    ] {
        draw_line_imm(ctx, &c(a.0, a.1, a.2), &c(b.0, b.1, b.2), color, width);
    }
}
