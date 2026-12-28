// Draws with a geometry stage. Metal has none: the draw runs through a mesh pipeline whose mesh function
// (metalshaderlib geometry_mesh) runs the vertex stage for an input primitive's vertices, then the geometry stage, and
// emits what that appended. The vertex and geometry stages' resources are both bound to the mesh stage: the vertex
// stage's where it has them, the geometry stage's at the free slots the mesh function gives them (`GeometryPipe`).

use super::*;
use nxport_metalshaderlib::geometry_mesh::{self as mesh, Input, Word};
use objc2_metal::MTLGPUFamily;
use sass2spv::ir::IoVariable;
use sass2spv::types::{InputTopology, OutputTopology};

/// A draw's mesh pipeline and where the geometry stage's resources go.
pub(crate) struct GeometryPipe {
    pub(crate) pipe: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    pub(crate) slots: std::sync::Arc<Slots>,
    /// tk_VParams' attribute table.
    pub(crate) attrs: [u32; 64],
    pub(crate) input: Input,
    /// Its output is triangles (culling, polygon mode and offset apply).
    pub(crate) triangles: bool,
}

/// (The geometry stage's binding, the mesh function's), by kind.
pub(crate) struct Slots {
    pub(crate) buffers: Vec<(u32, u32)>,
    pub(crate) textures: Vec<(u32, u32)>,
    pub(crate) samplers: Vec<(u32, u32)>,
}

pub(crate) fn slot(of: &[(u32, u32)], binding: usize) -> Option<usize> {
    of.iter().find(|s| s.0 as usize == binding).map(|s| s.1 as usize)
}

/// A mesh function made for one vertex stage, geometry stage and input primitive.
struct Made {
    lib: Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>,
    slots: std::sync::Arc<Slots>,
    /// The varying locations it writes.
    varyings: Vec<u32>,
    triangles: bool,
}
// SAFETY: Metal libraries are immutable and thread-safe once made.
unsafe impl Send for Made {}
unsafe impl Sync for Made {}

struct Pipe(Retained<ProtocolObject<dyn MTLRenderPipelineState>>);
// SAFETY: as above, for pipeline states.
unsafe impl Send for Pipe {}

/// How primitive mode `mode` feeds a geometry stage. None: quads, quad strips, polygons and triangle strips with
/// adjacency, whose geometry input is not written here.
pub(crate) fn input_of(mode: i32) -> Option<Input> {
    Some(match mode {
        0 => Input::Points,
        1 => Input::Lines,
        2 => Input::LineLoop,
        3 => Input::LineStrip,
        4 => Input::Triangles,
        5 => Input::Strip,
        6 => Input::Fan,
        10 => Input::LinesAdjacency,
        11 => Input::LineStripAdjacency,
        12 => Input::TrianglesAdjacency,
        _ => return None,
    })
}

fn topology(input: Input) -> InputTopology {
    match input {
        Input::Points => InputTopology::Points,
        Input::Lines | Input::LineStrip | Input::LineLoop => InputTopology::Lines,
        Input::Triangles | Input::Strip | Input::Fan => InputTopology::Triangles,
        Input::LinesAdjacency | Input::LineStripAdjacency => InputTopology::LinesAdjacency,
        Input::TrianglesAdjacency => InputTopology::TrianglesAdjacency,
    }
}

fn words(record: &[sass2spv::translation::geometry_mesh::RecordWord]) -> Option<Vec<Word>> {
    record
        .iter()
        .map(|w| {
            Some(match w.io {
                IoVariable::Position => Word::Position(w.component as u32),
                IoVariable::PointSize => Word::PointSize,
                IoVariable::ClipDistance => Word::ClipDistance(w.component as u32),
                IoVariable::Layer => Word::Layer,
                IoVariable::ViewportIndex => Word::ViewportIndex,
                IoVariable::UserDefined => Word::User(w.location as u32, w.component as u32),
                _ => return None,
            })
        })
        .collect()
}

/// Translates both stages again (the geometry stage for its input primitive) and compiles their mesh function.
unsafe fn make(vs: CodeRef, vs_entry: &str, gs: CodeRef, gs_entry: &str, input: Input) -> Result<Made, String> {
    let v = shader_cache::translate_runtime(vs.data, vs.control, 0).ok_or("the vertex stage does not translate")?;
    if v.entry != vs_entry {
        return Err(format!("the vertex stage's code is {} now", v.entry));
    }
    let g = shader_cache::translate_geometry(gs.data, gs.control, topology(input)).ok_or("the geometry stage does not translate")?;
    if g.entry != gs_entry {
        return Err(format!("the geometry stage's code is {} now", g.entry));
    }
    let layout = g.geometry.as_ref().ok_or("not a geometry stage")?;
    let stage = mesh::Stage {
        msl: &g.specialized,
        input: words(&layout.input).ok_or("an input the mesh function does not have")?,
        output: words(&layout.output).ok_or("an output the mesh function does not have")?,
        max_output_vertices: layout.max_output_vertices as u32,
        invocations: layout.invocations as u32,
        output_topology: match layout.output_topology {
            OutputTopology::PointList => mesh::Output::Points,
            OutputTopology::LineStrip => mesh::Output::LineStrip,
            OutputTopology::TriangleStrip => mesh::Output::TriangleStrip,
        },
    };
    let made = mesh::compose(&v.specialized, &stage, input)?;
    let lib = shader_cache::compile_mesh(&made.msl, vs_entry).ok_or("its mesh function does not compile")?;
    if stage.output.iter().any(|w| matches!(w, Word::Layer)) {
        // The pass attaches one layer of its targets.
        warn_once(format!("geometry-layer-{gs_entry}"), format!("geometry stage {gs_entry} picks the layer it draws to: only the bound layer is drawn"));
    }
    let mut varyings: Vec<u32> = stage.output.iter().filter_map(|w| if let Word::User(l, 0) = w { Some(*l) } else { None }).collect();
    varyings.sort_unstable();
    Ok(Made {
        lib,
        slots: std::sync::Arc::new(Slots { buffers: made.buffers, textures: made.textures, samplers: made.samplers }),
        varyings,
        triangles: stage.output_topology == mesh::Output::TriangleStrip,
    })
}

impl Gfx {
    /// The mesh pipeline that draws this packet's geometry stage. None: it cannot be drawn (said once per pair).
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn geometry_pipe(
        &self,
        p: &DrawPacket,
        vs: &CachedStage,
        gs: &CachedStage,
        fs: Option<&CachedStage>,
        layout: &Layout,
        depth_gl: bool,
        point_size: f32,
        blends: &[u64; 8],
    ) -> Option<GeometryPipe> {
        type Key = (String, String, Input);
        static MADE: Mutex<Option<HashMap<Key, Option<std::sync::Arc<Made>>>>> = Mutex::new(None);
        static PIPES: Mutex<Option<HashMap<Vec<u64>, Option<Pipe>>>> = Mutex::new(None);
        let lib = self.shader_lib.as_ref()?;
        let refuse = |why: &str| {
            warn_once(format!("geometry-{}-{}", vs.entry, gs.entry), format!("draws of {} with geometry stage {} are skipped: {why}", vs.entry, gs.entry));
        };
        if !self.device.supportsFamily(MTLGPUFamily::Metal3) {
            refuse("they need mesh shaders (Metal 3)");
            return None;
        }
        let Some(input) = input_of(p.mode) else {
            refuse(&format!("primitive mode {} into a geometry stage", p.mode));
            return None;
        };
        let Some(attrs) = wide_line::mesh_attributes(&layout.attr_descs, &layout.streams_eff) else {
            refuse("its vertex streams (more than two, or stepped by instance)");
            return None;
        };
        let key = (vs.entry.clone(), gs.entry.clone(), input);
        let known = MADE.lock().unwrap().get_or_insert_with(Default::default).get(&key).cloned();
        let made = match known {
            Some(m) => m,
            None => {
                let m = match make(p.vs_code, &vs.entry, p.gs_code?, &gs.entry, input) {
                    Ok(m) => Some(std::sync::Arc::new(m)),
                    Err(why) => {
                        refuse(&why);
                        None
                    }
                };
                MADE.lock().unwrap().get_or_insert_with(Default::default).insert(key, m.clone());
                m
            }
        }?;
        // The fragment stage sees the geometry stage's varyings, not the vertex stage's.
        let shown = CachedStage { varyings: made.varyings.clone(), ..vs.clone() };
        let mut key = pipeline_key(
            point_size, vs, fs, depth_gl, p.color_state, p.channel_mask, p.depth_pf, &p.color_pfs, blends, &layout.attr_descs,
            &layout.streams_used, &layout.streams_eff, p.nvn_targets.2, p.alpha_ref, [0, 0],
        );
        key.push(gs as *const CachedStage as u64);
        key.push(input as u64);
        let known = PIPES.lock().unwrap().get_or_insert_with(Default::default).get(key.as_slice()).map(|x| x.as_ref().map(|s| s.0.clone()));
        let pipe = match known {
            Some(x) => x,
            None => {
                let desc = pipeline_descriptor(
                    &self.device, lib, &shown, fs, &layout.attr_descs, &layout.streams_used, &layout.streams_eff, &p.color_pfs, p.depth_pf,
                    depth_gl, y_negate(), point_size, p.alpha_ref, blends, p.color_state, p.channel_mask, p.nvn_targets.2, false, false, [0, 0],
                );
                let built = desc.and_then(|d| {
                    self.mesh_pipeline(&d, &made.lib, &format!("gsm_{}", vs.entry), &layout.attr_descs, depth_gl, point_size)
                });
                PIPES.lock().unwrap().get_or_insert_with(Default::default).insert(key.to_vec(), built.clone().map(Pipe));
                built
            }
        }?;
        Some(GeometryPipe { pipe, slots: made.slots.clone(), attrs, input, triangles: made.triangles })
    }

    /// The draw of a packet with a geometry stage, its mesh pipeline and resources bound.
    pub(crate) unsafe fn draw_geometry(&self, env: &mut EncodeEnv, p: &DrawPacket, g: &GeometryPipe) -> Option<Op> {
        // tk_VParams: count, first, index type (bytes), base vertex, base instance, 3 pad, then the attribute table.
        let mut vp = Box::new([0u32; 72]);
        vp[8..].copy_from_slice(&g.attrs);
        let (count, instances, base_instance, index) = match p.call {
            DrawKind::Indirect { .. } => {
                warn_once("indirect-geometry".into(), "indirect draw with a geometry stage: its vertices are assembled on the CPU, which does not know their count: skipped".into());
                return None;
            }
            DrawKind::Arrays { first, count, base_instance, instances } => {
                vp[1] = first.max(0) as u32;
                (count, instances, base_instance, None)
            }
            DrawKind::Elements { index_type, count, index_addr, base_vertex, base_instance, instances } => {
                let v = crate::gpu::restart::input_elements(p.mode, index_type, index_addr, count, p.prim_restart);
                let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 4);
                vp[2] = 4;
                vp[3] = base_vertex as u32;
                if v.is_empty() {
                    return None;
                }
                (v.len() as i32, instances, base_instance, Some(env.cx.arena.alloc(&self.device, bytes)?))
            }
        };
        // Strips and loops with restarts come back as lists.
        let input = match (g.input, p.prim_restart.is_some() && index.is_some()) {
            (Input::LineStrip | Input::LineLoop, true) => Input::Lines,
            (Input::Strip | Input::Fan, true) => Input::Triangles,
            (Input::LineStripAdjacency, true) => Input::LinesAdjacency,
            (i, _) => i,
        };
        let primitives = input.primitives(count.max(0) as u32);
        if primitives == 0 || instances <= 0 {
            return None;
        }
        vp[0] = count as u32;
        vp[4] = base_instance as u32;
        let x = (primitives as usize).min(mesh::GROUPS_X);
        Some(Op::MeshDraw {
            vertex: vp,
            // gm_Params: vertices, primitives, the input's order, provoking vertex last.
            params: [count as u32, primitives, input as u32, p.provoking_last as u32],
            index,
            groups: MTLSize { width: x, height: (primitives as usize).div_ceil(mesh::GROUPS_X), depth: instances as usize },
        })
    }
}
