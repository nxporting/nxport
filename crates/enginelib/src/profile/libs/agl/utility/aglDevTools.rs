// agl::utl::DevTools: agl's developer drawing (lines, boxes, axes) into a 3D layer with the draw_imm shader, which the
// editor uses to show what has no model (areas, volumes), and its camera controls: a sead::Controller, or a drag of the
// mouse, moves a sead::LookAtCamera. drawBoundBoxImm, which the game does not have, is built here from drawLineImm, and
// meshes of lines (begin_draw_mesh, draw_mesh) from how drawCapsule or drawPointLight draw PrimitiveShape's meshes.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::profile::given::{in_main, Given};

pub use crate::profile::libs::sead::math::vector::Vec3;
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
/// What the controller is held at, as asked (before the frame's scaling).
static HELD: std::sync::Mutex<(ControlType, Held)> =
    std::sync::Mutex::new((ControlType::Orbit, Held { turn: [0.0; 2], go: [0.0; 2], rise: 0.0, away: 0.0, speed: 1.0 }));
/// The last game frame's start, and its length in 60ths of a second (f32 bits).
static LAST_FRAME_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FRAME_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);
/// The time between the last two game frames (f32 bits, seconds).
static MEASURED_S: AtomicU32 = AtomicU32::new(0x3c88_8889);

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
        // Again right before the move, with the latest step.
        Self::hold_for_frame();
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

    /// Holds the controller as `held`. On the game's main thread. The camera control moves the camera by the sticks and
    /// buttons once a game frame, so each frame the hold is set again scaled to that frame's length (at 60 frames a
    /// second, as held): the camera moves at the same speed at any frame rate.
    pub fn hold(as_what: ControlType, held: Held) {
        static EACH_FRAME: std::sync::Once = std::sync::Once::new();
        EACH_FRAME.call_once(|| crate::profile::game_thread::each_frame(Self::hold_this_frame));
        *HELD.lock().unwrap() = (as_what, held);
        Self::set_held(as_what, held, f32::from_bits(FRAME_SCALE.load(Ordering::Relaxed)));
    }

    /// Each game frame: the hold for this frame's length.
    fn hold_this_frame() {
        let now = crate::platform::clock::now_ns();
        let last = LAST_FRAME_NS.swap(now, Ordering::Relaxed);
        let seconds = if last == 0 { 1.0 / 60.0 } else { (now - last) as f32 / 1e9 };
        MEASURED_S.store(seconds.to_bits(), Ordering::Relaxed);
        Self::hold_for_frame();
    }

    /// The hold scaled to this frame's step: the game's own (profile/frame_step.rs, rounded to the refreshes frames are
    /// shown at, so the camera moves as evenly as the world on screen), else the time since the previous game frame.
    fn hold_for_frame() {
        let step = crate::profile::frame_step::last_step_seconds();
        let seconds = if step > 0.0 { step } else { f32::from_bits(MEASURED_S.load(Ordering::Relaxed)) };
        let scale = seconds.clamp(crate::profile::frame_step::MIN_STEP_S, crate::profile::frame_step::MAX_STEP_S) * 60.0;
        FRAME_SCALE.store(scale.to_bits(), Ordering::Relaxed);
        let (as_what, held) = *HELD.lock().unwrap();
        Self::set_held(as_what, held, scale);
    }

    fn set_held(as_what: ControlType, held: Held, scale: f32) {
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
        // The speed is the turns' too; a version without a speed moves them at 1 (its buttons then move a fixed step a
        // frame).
        let speed = held.speed * scale;
        let (turn, go) = match at.speed {
            Some(at_speed) => {
                crate::guest::memory::write_u32(in_main(at_speed), speed.to_bits());
                (held.turn.map(|t| t / held.speed), held.go)
            }
            None => (held.turn.map(|t| t * scale), held.go.map(|g| g * scale)),
        };
        for (stick, [x, y]) in [(at.left_stick, turn), (at.right_stick, go)] {
            set(stick, x.to_bits());
            set(stick + 4, y.to_bits());
        }
        HELD_AS.store(as_what as u32, Ordering::Relaxed);
        HELD_SPEED.store(speed.to_bits(), Ordering::Relaxed);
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

/// What the dev_util program's users (drawPointLight, drawArrow and the other light drawers) draw with and how: agl's
/// program table (a global pointer to it) and dev_util's place in it, the program's activate; PrimitiveShape (a global
/// pointer to it) and the vertex attribute and stream states of a shape drawn with dev_util; setUniformToDevToolsShader_
/// and the light direction drawPointLight gives it (a global pointer to it); the NVN functions vertex state and buffers
/// are bound with, nvnBufferGetAddress and the line width setter drawLineImm uses (global pointers to them).
pub struct DevUtil {
    pub programs: usize,
    pub program_array: u64,
    pub program_count: u64,
    pub program: u64,
    pub activate: usize,
    pub primitive_shape: usize,
    pub attrib_state: u64,
    pub stream_state: u64,
    /// setUniformToDevToolsShader_(DrawContext*, const Matrix34f& world, const Matrix34f& view, const Matrix44f&
    /// projection, const Color4f& diffuse 0, const Color4f& diffuse 1, const Vector3f& light direction): the program
    /// mixes the two diffuse colours by the light on each vertex's normal.
    pub set_uniforms: usize,
    pub light_direction: usize,
    pub bind_vertex_attrib_state: usize,
    pub bind_vertex_stream_state: usize,
    pub bind_vertex_buffer: usize,
    pub buffer_get_address: usize,
    pub set_line_width: usize,
    /// A draw context's command buffer.
    pub command_buffer: u64,
}

pub static DEV_UTIL: Given<DevUtil> = Given::new();

/// NVN's vertex attributes (and streams) a state binds at most.
const VERTEX_STATES: u64 = 16;

/// How the program meshes are drawn with reads a vertex: the stream, its stride, and each attribute's format (an
/// NVNformat) and offset in a vertex: the position and, where the program reads one, the normal.
#[derive(Clone, Copy)]
pub struct MeshLayout {
    pub stream: u32,
    pub stride: u32,
    pub position: (u32, u32),
    pub normal: Option<(u32, u32)>,
}

/// What both mesh programs are drawn with (see Capsule and DevUtil).
struct MeshProgram {
    programs: usize,
    program_array: u64,
    program_count: u64,
    program: u64,
    activate: usize,
    primitive_shape: usize,
    attrib_state: u64,
    stream_state: u64,
    bind_vertex_attrib_state: usize,
    bind_vertex_stream_state: usize,
    bind_vertex_buffer: usize,
    buffer_get_address: usize,
    command_buffer: u64,
}

impl MeshProgram {
    /// draw_capsule's where the version has its data, else dev_util's.
    fn of_version() -> Option<Self> {
        if let Some(c) = CAPSULE.get() {
            return Some(Self {
                programs: c.programs,
                program_array: c.program_array,
                program_count: c.program_count,
                program: c.program,
                activate: c.apply,
                primitive_shape: c.primitive_shape,
                attrib_state: c.attrib_state,
                stream_state: c.stream_state,
                bind_vertex_attrib_state: c.bind_vertex_attrib_state,
                bind_vertex_stream_state: c.bind_vertex_stream_state,
                bind_vertex_buffer: c.bind_vertex_buffer,
                buffer_get_address: c.buffer_get_address,
                command_buffer: c.command_buffer,
            });
        }
        let d = DEV_UTIL.get()?;
        Some(Self {
            programs: d.programs,
            program_array: d.program_array,
            program_count: d.program_count,
            program: d.program,
            activate: d.activate,
            primitive_shape: d.primitive_shape,
            attrib_state: d.attrib_state,
            stream_state: d.stream_state,
            bind_vertex_attrib_state: d.bind_vertex_attrib_state,
            bind_vertex_stream_state: d.bind_vertex_stream_state,
            bind_vertex_buffer: d.bind_vertex_buffer,
            buffer_get_address: d.buffer_get_address,
            command_buffer: d.command_buffer,
        })
    }
}

impl DevTools {
    // Added methods.

    /// The vertex layout meshes are drawn with: draw_capsule's (a position), else dev_util's (a position and a
    /// normal, in one stream).
    pub fn mesh_vertex_layout() -> Option<MeshLayout> {
        // SAFETY: the game's global and the shape it points to for as long as the game runs.
        let read = |a: u64| unsafe { crate::guest::memory::load_ptr(a) };
        let m = MeshProgram::of_version()?;
        let (attribs, streams, normal) = (m.attrib_state, m.stream_state, CAPSULE.get().is_none());
        let shape = read(in_main(m.primitive_shape)).and_then(read)?;
        let attrib = |i: u64| crate::nvn::state::vertex_attrib_decode(unsafe { crate::guest::memory::load(shape + attribs + 4 * i) });
        let (stream, format, offset) = attrib(0);
        let normal = match normal {
            false => None,
            true => {
                let (s, format, offset) = attrib(1);
                if s != stream {
                    return None;
                }
                Some((format, offset))
            }
        };
        let stride = crate::nvn::state::vertex_stream_stride(unsafe { crate::guest::memory::load(shape + streams + 8 * stream as u64) });
        Some(MeshLayout { stream: stream as u32, stride, position: (format, offset), normal })
    }

    /// Sets the mesh program up for draw_mesh, as beginDrawImm does for drawLineImm: activates it, binds the vertex
    /// attribute and stream states its vertices are read with and the lines' width in pixels (draw_capsule: the graphics
    /// driver's width, as drawCapsule sets it; dev_util: the command buffer's, as drawLineImm sets it).
    pub unsafe fn begin_draw_mesh(ctx: u64, width: f32) -> bool {
        let read = |a: u64| crate::guest::memory::read_u64(a);
        let pfn = |o: usize| read(in_main(o)).and_then(read).map(|p| p as usize);
        let Some(m) = MeshProgram::of_version() else { return false };
        let (Some(program), Some(shape), Some(cmd), Some(bind_attribs), Some(bind_streams)) = (
            Self::program(m.programs, m.program_array, m.program_count, m.program),
            read(in_main(m.primitive_shape)).and_then(read),
            read(ctx + m.command_buffer),
            pfn(m.bind_vertex_attrib_state),
            pfn(m.bind_vertex_stream_state),
        ) else {
            return false;
        };
        crate::guest::call(in_main(m.activate) as usize, &[program, ctx]);
        crate::guest::call(bind_attribs, &[cmd, VERTEX_STATES, shape + m.attrib_state]);
        crate::guest::call(bind_streams, &[cmd, VERTEX_STATES, shape + m.stream_state]);
        if let Some(c) = CAPSULE.get() {
            if let Some(driver) = read(in_main(c.graphics_driver)).and_then(read) {
                crate::guest::call_with_f32s(in_main(c.set_line_width) as usize, &[driver, ctx], &[width]);
            }
        } else if let Some(set_line_width) = DEV_UTIL.get().and_then(|d| pfn(d.set_line_width)) {
            crate::guest::call_with_f32s(set_line_width, &[cmd], &[width]);
        }
        true
    }

    /// A mesh of lines, after begin_draw_mesh: `indices` (pairs) of `vertices` in `buffer` laid out as
    /// mesh_vertex_layout says, placed by `world` (row-major 3x4) and seen through `view` and `projection`, in one
    /// colour. With draw_capsule, drawn as drawCapsule draws: its program with both of its matrices the same and no
    /// hemisphere offset, so every vertex goes through that one matrix. With dev_util, drawn as drawPointLight draws:
    /// both diffuse colours the same.
    pub unsafe fn draw_mesh(
        ctx: u64,
        buffer: &mut crate::profile::libs::agl::common::vertex_buffer::VertexBuffer,
        indices: &mut crate::profile::libs::agl::common::index_stream::IndexStream,
        world: &[f32; 12],
        view: *const [f32; 12],
        projection: *const [f32; 16],
        color: &Color,
    ) -> bool {
        let Some(layout) = Self::mesh_vertex_layout() else { return false };
        // The game's own globals and the context it draws with: read as its code reads them, for every mesh of a frame.
        let read = |a: u64| crate::guest::memory::load_ptr(a);
        let f = |o: usize| in_main(o) as usize;
        let pfn = |o: usize| read(in_main(o)).and_then(read).map(|p| p as usize);
        let Some(m) = MeshProgram::of_version() else { return false };
        let (Some(cmd), Some((nvn_buffer, size)), Some(bind_buffer), Some(get_address)) =
            (read(ctx + m.command_buffer), buffer.nvn_buffer(), pfn(m.bind_vertex_buffer), pfn(m.buffer_get_address))
        else {
            return false;
        };
        let address = crate::guest::call(get_address, &[nvn_buffer]);
        crate::guest::call(bind_buffer, &[cmd, u64::from(layout.stream), address, size]);
        if let Some(c) = CAPSULE.get() {
            let Some(program) = Self::program(c.programs, c.program_array, c.program_count, c.program) else { return false };
            let mut view_world = [0.0f32; 12];
            let mut pvw = [0.0f32; 16];
            crate::guest::call(f(c.mul_matrix34), &[view_world.as_mut_ptr() as u64, view as u64, world.as_ptr() as u64]);
            crate::guest::call(f(c.mul_matrix44_34), &[pvw.as_mut_ptr() as u64, projection as u64, view_world.as_ptr() as u64]);
            for slot in [0, 1] {
                crate::guest::call(f(c.set_matrix44), &[program, ctx, slot, pvw.as_ptr() as u64]);
            }
            crate::guest::call(f(c.set_vector4), &[program, ctx, 2, color.as_ptr() as u64]);
            crate::guest::call_with_f32s(f(c.set_float), &[program, ctx, 3], &[0.0]);
        } else if let Some(d) = DEV_UTIL.get() {
            let Some(light) = read(in_main(d.light_direction)) else { return false };
            let c = color.as_ptr() as u64;
            crate::guest::call(f(d.set_uniforms), &[ctx, world.as_ptr() as u64, view as u64, projection as u64, c, c, light]);
        }
        indices.draw(ctx);
        true
    }

    /// The program at byte `index` of agl's program table (a global pointer to it), if the table holds it.
    fn program(programs: usize, array: u64, count: u64, index: u64) -> Option<u64> {
        use crate::guest::memory::{load, load_ptr};
        // SAFETY: the game's global and the table it points to for as long as the game runs.
        unsafe {
            let programs = load_ptr(in_main(programs)).and_then(|p| load_ptr(p))?;
            if u64::from(load::<u32>(programs + count)) <= index / 8 {
                return None;
            }
            load_ptr(programs + array).and_then(|a| load_ptr(a + index))
        }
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

