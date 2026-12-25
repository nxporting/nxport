// agl::utl::DevTools: agl's developer drawing (lines, boxes, axes) into a 3D layer with the draw_imm shader, which the
// editor uses to show what has no model (areas, volumes), and its camera controls: a sead::Controller, or a drag of the
// mouse, moves a sead::LookAtCamera. drawBoundBoxImm, which the game does not have, is built here from drawLineImm.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::profile::given::{in_main, Given};

pub type Vec3 = [f32; 3];
pub type Color = [f32; 4];

/// agl::utl::DevTools (static functions only).
pub struct DevTools;

/// NVN face: none.
const FACE_NONE: u8 = 0;

/// agl::utl::DevTools::CameraControlType: what the controller does to the cameras.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ControlType {
    /// Turns them about what they look at.
    Orbit = 0,
    /// Turns them where they are, and flies.
    Fly = 1,
}

/// What the controller is held at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Held {
    /// The left stick turns the cameras (x right, y up).
    pub turn: [f32; 2],
    /// The right stick moves them (x right, y ahead).
    pub go: [f32; 2],
    /// Rises (positive) or sinks.
    pub rise: f32,
    /// Farther from what they look at (positive), or nearer.
    pub away: f32,
    /// How many times as fast it moves them.
    pub speed: f32,
}

impl Default for Held {
    fn default() -> Held {
        Held { turn: [0.0; 2], go: [0.0; 2], rise: 0.0, away: 0.0, speed: 1.0 }
    }
}

/// What a drag does to the camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag {
    Pan,
    Rotate,
    Dolly,
}

/// The controller the cameras are moved with: what is read of it are the buttons held and the sticks.
static CONTROLLER_STATE: [AtomicU32; 0x80] = [const { AtomicU32::new(0) }; 0x80];
/// What the controller does now.
static HELD_AS: AtomicU32 = AtomicU32::new(ControlType::Orbit as u32);
/// How fast the controller is held to move cameras (f32 bits), for versions that pass it to the camera move.
static HELD_SPEED: AtomicU32 = AtomicU32::new(0x3f80_0000);

impl DevTools {
    // Methods.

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


    /// controlCamera: moves a live camera as the controller is held, for a frame. On the game's main thread.
    pub fn control_camera(camera: u64, as_what: ControlType) {
        let Some(c) = CONTROLLER.get() else { return };
        let Some(f) = c.control.map(|f| in_main(f) as usize) else {
            if let Some(core) = c.move_camera {
                Self::control_with_move(c, in_main(core) as usize, camera, as_what);
            }
            return;
        };
        // SAFETY: the game's function, and a camera the caller has found to be one.
        unsafe { crate::guest::call_with_f32s(f, &[camera, Self::controller(), (as_what == ControlType::Fly) as u64], &[0.0]) };
    }

    /// Moves a live camera by a drag of (x right, y up), with the game's function for it (the binary does not name it or
    /// its class). On the game's main thread.
    pub fn drag_camera(camera: u64, what: Drag, by: [f32; 2]) {
        let Some(c) = CONTROLLER.get() else { return };
        let amount = |w| if what == w { 1.0 } else { 0.0 };
        if c.drag.is_none() {
            if let Some(core) = c.move_camera {
                Self::drag_with_move(in_main(core) as usize, camera, by, [amount(Drag::Pan), amount(Drag::Rotate), amount(Drag::Dolly)]);
            }
            return;
        }
        let Some(f) = c.drag.map(|f| in_main(f) as usize) else { return };
        let amounts = [amount(Drag::Pan), amount(Drag::Rotate), amount(Drag::Dolly)];
        // SAFETY: as in control_camera.
        unsafe { crate::guest::call_with_f32s(f, &[camera, by.as_ptr() as u64], &amounts) };
    }

    // Added methods.

    /// A drag where the version has no drag function: its pointer control's steps, done here with agl's own scales
    /// (pan -0.1 and rotate -0.08 per pixel, the same in every version seen; dolly half the drag's y less its x), then
    /// the camera move both share: (camera, const Vector2f& rotate, const Vector2f& pan, bool, bool, float dolly,
    /// float rise, float twist, float scale, float scale).
    fn drag_with_move(core: usize, camera: u64, by: [f32; 2], [pan, rotate, dolly]: [f32; 3]) {
        const PAN: f32 = -0.1;
        const ROTATE: f32 = -0.08;
        let rotation = [by[0] * ROTATE * rotate, by[1] * ROTATE * rotate];
        let panning = [by[0] * PAN * pan, by[1] * PAN * pan];
        let dollying = (by[1] - by[0]) * 0.5 * dolly;
        // SAFETY: the game's function, and a camera the caller has found to be one.
        unsafe {
            crate::guest::call_with_f32s(
                core,
                &[camera, rotation.as_ptr() as u64, panning.as_ptr() as u64, 0, 0],
                &[dollying, 0.0, 0.0, 1.0, 1.0],
            )
        };
    }

    /// controlCamera where the version has it only inlined (Splatoon 3 1.0.0: agl's layer update, main+0x361663c): its
    /// steps, done here as there: the camera move with the left stick to turn and the right to go, dolly 1 farther and -1
    /// nearer, rise 1 up and -1 down, no twist, and the debug camera's two speeds, going (and dollying, rising) and
    /// turning: the speed held, and 1.
    fn control_with_move(c: &Controller, core: usize, camera: u64, as_what: ControlType) {
        let held = CONTROLLER_STATE[c.buttons_held / 4].load(Ordering::Relaxed);
        let either = |minus: u32, plus: u32| if held & plus != 0 { 1.0 } else if held & minus != 0 { -1.0 } else { 0.0 };
        let (dolly, rise) = (either(c.button_nearer, c.button_farther), either(c.button_sink, c.button_rise));
        let controller = Self::controller();
        let (turn, go) = (controller + c.left_stick as u64, controller + c.right_stick as u64);
        let speed = f32::from_bits(HELD_SPEED.load(Ordering::Relaxed));
        // SAFETY: the game's function, and a camera the caller has found to be one.
        unsafe { crate::guest::call_with_f32s(core, &[camera, turn, go, 1, (as_what == ControlType::Fly) as u64], &[dolly, rise, 0.0, speed, 1.0]) };
    }

    /// The controller, as the game takes it.
    pub fn controller() -> u64 {
        CONTROLLER_STATE.as_ptr() as u64
    }

    /// What the controller does now.
    pub fn held_as() -> ControlType {
        if HELD_AS.load(Ordering::Relaxed) == ControlType::Fly as u32 {
            ControlType::Fly
        } else {
            ControlType::Orbit
        }
    }

    /// Holds the controller as `held`. On the game's main thread.
    pub fn hold(as_what: ControlType, held: Held) {
        let Some(at) = CONTROLLER.get() else { return };
        let set = |o: usize, v: u32| CONTROLLER_STATE[o / 4].store(v, Ordering::Relaxed);
        let pressed = |on: bool, button| if on { button } else { 0 };
        set(
            at.buttons_held,
            pressed(held.rise > 0.0, at.button_rise)
                | pressed(held.rise < 0.0, at.button_sink)
                | pressed(held.away < 0.0, at.button_nearer)
                | pressed(held.away > 0.0, at.button_farther),
        );
        // The speed is the turns' too; a version without a speed moves them at 1.
        let turn = match at.speed {
            Some(speed) => {
                crate::guest::memory::write_u32(in_main(speed), held.speed.to_bits());
                held.turn.map(|t| t / held.speed)
            }
            None => held.turn,
        };
        for (stick, [x, y]) in [(at.left_stick, turn), (at.right_stick, held.go)] {
            set(stick, x.to_bits());
            set(stick + 4, y.to_bits());
        }
        HELD_AS.store(as_what as u32, Ordering::Relaxed);
        HELD_SPEED.store(held.speed.to_bits(), Ordering::Relaxed);
    }

    /// Sets the render state lines are drawn with: sead's defaults (depth test, alpha blending), no face culling and no
    /// depth writes, so debug shapes are hidden by the scene but never hide it; with `on_top`, no depth test.
    pub unsafe fn apply_line_state(ctx: u64, on_top: bool) -> bool {
        let (Some(new), Some(apply), Some(l)) = (func(|a| a.graphics_context_new), func(|a| a.graphics_context_apply), AT.get())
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

    /// drawBoundBoxImm: the box's twelve edges as lines.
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
            Self::draw_line_imm(ctx, &c(a.0, a.1, a.2), &c(b.0, b.1, b.2), color, width);
        }
    }
}

/// What draw_capsule draws with and how: agl's program table (a global pointer to it) and draw_capsule's place in
/// it, the program's apply; PrimitiveShape (a global pointer to it) and its vertex attribute and stream states; the
/// program's uniform setters (4x4 matrix, vector, float); the line width (the graphics driver, a global pointer to it);
/// sead's matrix products (3x4 * 3x4, 4x4 * 3x4); the NVN functions it binds vertex state and buffers with (global
/// pointers to them) and nvnBufferGetAddress.
pub struct Capsule {
    pub programs: usize,
    pub program_array: u64,
    pub program_count: u64,
    pub program: u64,
    pub apply: usize,
    pub primitive_shape: usize,
    pub attrib_state: u64,
    pub stream_state: u64,
    pub set_matrix44: usize,
    pub set_vector4: usize,
    pub set_float: usize,
    pub set_line_width: usize,
    pub graphics_driver: usize,
    pub mul_matrix34: usize,
    pub mul_matrix44_34: usize,
    pub bind_vertex_attrib_state: usize,
    pub bind_vertex_stream_state: usize,
    pub bind_vertex_buffer: usize,
    pub buffer_get_address: usize,
    /// A draw context's command buffer.
    pub command_buffer: u64,
}

pub static CAPSULE: Given<Capsule> = Given::new();

/// NVN's vertex attributes (and streams) a state binds at most.
const VERTEX_STATES: u64 = 16;

impl DevTools {
    // Added methods.

    /// The vertex layout draw_capsule's position is read with: its stream, its format (an NVNformat), its offset in a
    /// vertex and the stride.
    pub fn capsule_vertex_layout() -> Option<(u32, u32, u32, u32)> {
        let c = CAPSULE.get()?;
        let shape = crate::guest::memory::read_u64(in_main(c.primitive_shape)).and_then(crate::guest::memory::read_u64)?;
        let (stream, format, offset) = crate::nvn::state::vertex_attrib_decode(crate::guest::memory::read_u32(shape + c.attrib_state)?);
        let stride = crate::nvn::state::vertex_stream_stride(crate::guest::memory::read_u64(shape + c.stream_state + 8 * stream as u64)?);
        Some((stream as u32, format, offset, stride))
    }

    /// A mesh of lines: `indices` (pairs) of `vertices` in `buffer` laid out as draw_capsule's vertices, placed by
    /// `world` (row-major 3x4) and seen through `view` and `projection`, in one colour. Drawn as drawCapsule draws: its
    /// program with both of its matrices the same and no hemisphere offset, so every vertex goes through that one
    /// matrix.
    pub unsafe fn draw_mesh(
        ctx: u64,
        buffer: &mut crate::profile::libs::agl_vertex_buffer::VertexBuffer,
        indices: &mut crate::profile::libs::agl_index_stream::IndexStream,
        world: &[f32; 12],
        view: *const [f32; 12],
        projection: *const [f32; 16],
        color: &Color,
    ) -> bool {
        let Some(c) = CAPSULE.get() else { return false };
        let read = |a: u64| crate::guest::memory::read_u64(a);
        let Some(programs) = read(in_main(c.programs)).and_then(read) else { return false };
        if crate::guest::memory::read_u32(programs + c.program_count).is_none_or(|n| u64::from(n) <= c.program / 8) {
            return false;
        }
        let (Some(program), Some(shape), Some((stream, _, _, _))) = (
            read(programs + c.program_array).and_then(|a| read(a + c.program)),
            read(in_main(c.primitive_shape)).and_then(read),
            Self::capsule_vertex_layout(),
        ) else {
            return false;
        };
        let (Some(cmd), Some((nvn_buffer, size))) = (read(ctx + c.command_buffer), buffer.nvn_buffer()) else { return false };
        let f = |o: usize| in_main(o) as usize;
        let pfn = |o: usize| read(in_main(o)).and_then(read).map(|p| p as usize);
        let (Some(bind_attribs), Some(bind_streams), Some(bind_buffer), Some(get_address)) =
            (pfn(c.bind_vertex_attrib_state), pfn(c.bind_vertex_stream_state), pfn(c.bind_vertex_buffer), pfn(c.buffer_get_address))
        else {
            return false;
        };
        let mut view_world = [0.0f32; 12];
        let mut pvw = [0.0f32; 16];
        crate::guest::call(f(c.mul_matrix34), &[view_world.as_mut_ptr() as u64, view as u64, world.as_ptr() as u64]);
        crate::guest::call(f(c.mul_matrix44_34), &[pvw.as_mut_ptr() as u64, projection as u64, view_world.as_ptr() as u64]);
        crate::guest::call(f(c.apply), &[program, ctx]);
        crate::guest::call(bind_attribs, &[cmd, VERTEX_STATES, shape + c.attrib_state]);
        crate::guest::call(bind_streams, &[cmd, VERTEX_STATES, shape + c.stream_state]);
        let address = crate::guest::call(get_address, &[nvn_buffer]);
        crate::guest::call(bind_buffer, &[cmd, u64::from(stream), address, size]);
        for slot in [0, 1] {
            crate::guest::call(f(c.set_matrix44), &[program, ctx, slot, pvw.as_ptr() as u64]);
        }
        crate::guest::call(f(c.set_vector4), &[program, ctx, 2, color.as_ptr() as u64]);
        crate::guest::call_with_f32s(f(c.set_float), &[program, ctx, 3], &[0.0]);
        if let Some(driver) = read(in_main(c.graphics_driver)).and_then(read) {
            crate::guest::call_with_f32s(f(c.set_line_width), &[driver, ctx], &[1.0]);
        }
        indices.draw(ctx);
        true
    }
}

/// The function at main + the offset `offset` picks from this version's At.
fn func(offset: impl Fn(&At) -> usize) -> Option<usize> {
    AT.get().map(|a| in_main(offset(a)) as usize)
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub context_size: usize,
    pub depth_test: usize,
    pub depth_write: usize,
    pub cull_face: usize,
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

pub static AT: Given<At> = Given::new();

/// The camera controls of a version: the controller's members and the functions that move a camera.
pub struct Controller {
    /// The controller: the buttons held, and the left and right sticks (x, y each).
    pub buttons_held: usize,
    pub left_stick: usize,
    pub right_stick: usize,
    /// The buttons that make the camera rise, sink, go nearer to what it looks at and farther (flying: slower, faster).
    pub button_rise: u32,
    pub button_sink: u32,
    pub button_nearer: u32,
    pub button_farther: u32,
    /// DevTools::controlCamera(float twist, camera, const Controller&, bool fly), where the version has it on its own.
    pub control: Option<usize>,
    /// Moves a camera by a drag: (camera, const Vector2f& drag, float pan, float rotate, float dolly), where it has one.
    pub drag: Option<usize>,
    /// The camera move controlCamera and the pointer control share, where there is no drag function to call (see
    /// drag_with_move for its arguments).
    pub move_camera: Option<usize>,
    /// How fast a controller moves and turns cameras (1 at first), where that is one value.
    pub speed: Option<usize>,
}

pub static CONTROLLER: Given<Controller> = Given::new();

