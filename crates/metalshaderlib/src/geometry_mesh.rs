//! Draws with a geometry stage on Metal, which has none: a mesh function `gsm_<vertex entry>` made of the draw's
//! vertex and geometry stages. A threadgroup is one input primitive: it runs the vertex body for the primitive's
//! vertices, then the geometry body for each invocation, and emits the vertices that appended as lists.
//!
//! The geometry stage is sass2spv's MSL for it: a function whose `gs_in` holds the input vertices' words and `gs_out` a
//! count, a strip flag and the output records (sass2spv translation/geometry_mesh.rs). Its resources keep their numbers
//! in the text; both stages now bind to one function, so they get free ones here (`Composed::buffers` and the others).
//!
//! Buffers beyond the stages' own: 26 gm_Params, 27 tk_VParams, 28 the index buffer, 30 / 29 vertex streams 0 / 1.

use crate::tiny_kernels::{entry, parse_params, parse_vertex, struct_body, VertexParts, COMMON};

/// Buffers the mesh function uses itself.
const OWN_BUFFERS: std::ops::RangeInclusive<u32> = 26..=30;
/// What one mesh threadgroup can emit.
const MAX_VERTICES: u32 = 256;
const MAX_PRIMITIVES: u32 = 512;
/// Threadgroups along x of the grid: the input primitive is y * GROUPS_X + x, the instance z.
pub const GROUPS_X: usize = 1024;

/// One word of a vertex record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Position(u32),
    PointSize,
    ClipDistance(u32),
    Layer,
    ViewportIndex,
    User(u32, u32),
}

/// The input primitive of a draw. `Strip` and `Fan` are of triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Input {
    Points,
    Lines,
    LineStrip,
    LineLoop,
    Triangles,
    Strip,
    Fan,
    LinesAdjacency,
    LineStripAdjacency,
    TrianglesAdjacency,
}

impl Input {
    pub const ALL: [Input; 10] = [
        Input::Points, Input::Lines, Input::LineStrip, Input::LineLoop, Input::Triangles, Input::Strip, Input::Fan, Input::LinesAdjacency,
        Input::LineStripAdjacency, Input::TrianglesAdjacency,
    ];

    pub fn vertices(self) -> u32 {
        match self {
            Input::Points => 1,
            Input::Lines | Input::LineStrip | Input::LineLoop => 2,
            Input::Triangles | Input::Strip | Input::Fan => 3,
            Input::LinesAdjacency | Input::LineStripAdjacency => 4,
            Input::TrianglesAdjacency => 6,
        }
    }

    /// The primitives of a draw of `count` vertices.
    pub fn primitives(self, count: u32) -> u32 {
        match self {
            Input::Points => count,
            Input::Lines | Input::Triangles | Input::LinesAdjacency | Input::TrianglesAdjacency => count / self.vertices(),
            Input::LineStrip => count.saturating_sub(1),
            Input::LineLoop => if count >= 2 { count } else { 0 },
            Input::Strip | Input::Fan => count.saturating_sub(2),
            Input::LineStripAdjacency => count.saturating_sub(3),
        }
    }

    /// The place in the draw of vertex `v` of primitive `p` (MSL). A strip's odd triangles swap their first two vertices,
    /// so that all wind the same way and the last vertex stays last.
    fn place(self) -> &'static str {
        match self {
            Input::Points => "p",
            Input::Lines => "p * 2u + v",
            Input::LineStrip | Input::LineStripAdjacency => "p + v",
            Input::LineLoop => "(p + v) % count",
            Input::Triangles => "p * 3u + v",
            Input::Strip => "p + ((p & 1u) != 0u && v < 2u ? 1u - v : v)",
            Input::Fan => "v == 0u ? 0u : p + v",
            Input::LinesAdjacency => "p * 4u + v",
            Input::TrianglesAdjacency => "p * 6u + v",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Points,
    LineStrip,
    TriangleStrip,
}

/// The geometry stage: its MSL and record layout.
pub struct Stage<'a> {
    pub msl: &'a str,
    pub input: Vec<Word>,
    pub output: Vec<Word>,
    pub max_output_vertices: u32,
    pub invocations: u32,
    pub output_topology: Output,
}

/// The mesh function's source and where the geometry stage's resources went: (its binding, the mesh function's).
pub struct Composed {
    pub msl: String,
    pub buffers: Vec<(u32, u32)>,
    pub textures: Vec<(u32, u32)>,
    pub samplers: Vec<(u32, u32)>,
}

const PARAMS: &str = r#"
struct gm_Params {
    uint count;          // vertices of the draw
    uint primitives;
    uint order;          // geometry_mesh::Input: which vertices a primitive has
    uint provoke_last;   // flat inputs come from a primitive's last vertex (else its first)
};
"#;

/// The words before the first record of `gs_out`.
const OUTPUT_HEADER: u32 = 2;

fn number(attr: &str, kind: &str) -> Option<u32> {
    let at = attr.find(&format!("{kind}("))? + kind.len() + 1;
    attr[at..].split(')').next()?.trim().parse().ok()
}

/// `vs`: the vertex stage's specialized MSL. Err says why the pair cannot run as one mesh function.
pub fn compose(vs: &str, gs: &Stage, input: Input) -> Result<Composed, String> {
    let VertexParts { ret, name, body, pass_decls, in_ty, vid_name, iid_name, bv_name, bi_name, attrs, outs, pos } =
        parse_vertex(vs).ok_or("the vertex stage cannot run inside a mesh function")?;
    let vertices = gs.max_output_vertices * gs.invocations;
    let per_vertex = match gs.output_topology {
        Output::Points => 1,
        Output::LineStrip => 2,
        Output::TriangleStrip => 3,
    };
    let primitives = vertices.saturating_sub(gs.invocations * (per_vertex - 1));
    if vertices == 0 || vertices > MAX_VERTICES || primitives > MAX_PRIMITIVES {
        return Err(format!("{vertices} output vertices: a mesh threadgroup emits at most {MAX_VERTICES}"));
    }
    // Clip space conventions apply to what reaches the rasterizer: the geometry stage reads the vertices as written.
    let y_flip = "if (y_negate) out.gl_Position.y = -out.gl_Position.y;";
    let gl_depth = "if (depth_gl) out.gl_Position.z = (out.gl_Position.z + out.gl_Position.w) * 0.5;";
    if !body.contains(y_flip) || !body.contains(gl_depth) {
        return Err("the vertex stage's position is not converted where expected".into());
    }
    let body = body.replace(y_flip, "").replace(gl_depth, "");

    // The geometry stage in a namespace of its own (helpers and structs share the vertex stage's names).
    let (gret, gname, gparams, g0, g1) = entry(gs.msl, "kernel").ok_or("the geometry stage has no entry point")?;
    let start = gs.msl.find("\nkernel ").ok_or("the geometry stage has no entry point")? + 1;
    let used = |kind: &str| -> Vec<u32> { pass_decls.iter().filter_map(|(_, attr, _)| number(attr, kind)).collect() };
    let (mut free_buffers, mut free_textures, mut free_samplers) = {
        let (b, t, s) = (used("buffer"), used("texture"), used("sampler"));
        (
            (0..31u32).filter(move |i| !b.contains(i) && !OWN_BUFFERS.contains(i)).collect::<Vec<_>>().into_iter(),
            (0..128u32).filter(move |i| !t.contains(i)).collect::<Vec<_>>().into_iter(),
            (0..16u32).filter(move |i| !s.contains(i)).collect::<Vec<_>>().into_iter(),
        )
    };
    let own: Vec<&str> = gs.msl[..start].lines().filter_map(|l| l.strip_prefix("struct ")).map(str::trim).collect();
    let mut out = Composed { msl: String::new(), buffers: Vec::new(), textures: Vec::new(), samplers: Vec::new() };
    let (mut gdecls, mut gargs, mut mesh_params) = (Vec::new(), Vec::new(), Vec::new());
    let mut structs = [String::new(), String::new()];
    for p in parse_params(&gparams) {
        if p.name == "gs_in" || p.name == "gs_out" {
            let ty = p.decl.trim_start_matches("thread ").split(['&', ' ']).next().unwrap_or("").to_string();
            structs[(p.name == "gs_out") as usize] = ty;
            gdecls.push(p.decl.clone());
            gargs.push(format!("gm_{}", &p.name[3..]));
            continue;
        }
        if p.decl.contains("array<") {
            return Err(format!("geometry stage parameter {}", p.decl));
        }
        if p.attr.contains("thread_position_in_grid") {
            gdecls.push(p.decl.clone());
            gargs.push("uint3(0u, gm_prim, gm_inv)".into());
            continue;
        }
        let (kind, map, slot) = if let Some(n) = number(&p.attr, "buffer") {
            ("buffer", &mut out.buffers, (n, free_buffers.next()))
        } else if let Some(n) = number(&p.attr, "texture") {
            ("texture", &mut out.textures, (n, free_textures.next()))
        } else if let Some(n) = number(&p.attr, "sampler") {
            ("sampler", &mut out.samplers, (n, free_samplers.next()))
        } else {
            return Err(format!("geometry stage parameter {} {}", p.decl, p.attr));
        };
        let to = slot.1.ok_or_else(|| format!("no {kind} slot left for the geometry stage"))?;
        map.push((slot.0, to));
        // Its type is one of the namespace's; the mesh function names it from outside.
        let outside = qualify(&p.decl, &own);
        gdecls.push(p.decl.clone());
        gargs.push(format!("gm_g_{}", p.name));
        let at = outside.rfind(&p.name).ok_or("geometry stage parameter")?;
        mesh_params.push(format!("{}gm_g_{} [[{kind}({to})]]", &outside[..at], p.name));
    }
    if gret != "void" || structs[1].is_empty() {
        return Err("the geometry stage emits nothing".into());
    }
    let head: String = gs.msl[..start]
        .lines()
        .filter(|l| !l.starts_with("#include") && !l.starts_with("#pragma") && *l != "using namespace metal;")
        .map(|l| format!("{l}\n"))
        .collect();

    let mut k = String::from(vs);
    k.push_str(COMMON);
    k.push_str(PARAMS);
    k.push_str("\nstatic inline uint gm_place(uint order, uint p, uint v, uint count)\n{\n    switch (order)\n    {\n");
    for i in Input::ALL {
        k.push_str(&format!("    case {}u: return {};\n", i as u32, i.place()));
    }
    k.push_str("    default: return p;\n    }\n}\n");
    k.push_str(&format!("\nnamespace nx_gs\n{{\n{head}static inline void {gname}({})\n{}\n}}\n", gdecls.join(", "), &gs.msl[g0..g1]));

    // The vertex body.
    let (mut decls, mut args): (Vec<String>, Vec<String>) = pass_decls.iter().map(|p| (p.0.clone(), p.2.clone())).unzip();
    for (n, value) in [(&vid_name, "tk_vid"), (&iid_name, "tk_iid"), (&bv_name, "uint(tv.base_vertex)"), (&bi_name, "tv.base_instance")] {
        if let Some(n) = n {
            decls.push(format!("uint {n}"));
            args.push(value.into());
        }
    }
    if let Some(t) = &in_ty {
        decls.insert(0, format!("{t} in"));
        args.insert(0, "tk_in".into());
    }
    k.push_str(&format!("\nstatic inline {ret} {name}_gmbody({})\n{body}\n", decls.join(", ")));

    // What the mesh emits.
    let locations: Vec<u32> = gs.output.iter().filter_map(|w| if let Word::User(l, 0) = w { Some(*l) } else { None }).collect();
    let clips = gs.output.iter().filter(|w| matches!(w, Word::ClipDistance(_))).count();
    let word = |w: Word| gs.output.iter().position(|x| *x == w);
    let mut vertex = String::from("    float4 position [[position]];\n");
    if gs.output_topology == Output::Points {
        vertex.push_str("    float point_size [[point_size]];\n");
    }
    if clips > 0 {
        vertex.push_str(&format!("    float clip_distance [[clip_distance]] [{clips}];\n"));
    }
    for l in &locations {
        vertex.push_str(&format!("    float4 loc{l} [[user(locn{l})]];\n"));
    }
    k.push_str(&format!("struct {name}_gmv\n{{\n{vertex}}};\n"));
    let per_primitive: Vec<(&str, &str, usize)> = [("layer", "render_target_array_index", word(Word::Layer)), ("viewport", "viewport_array_index", word(Word::ViewportIndex))]
        .into_iter()
        .filter_map(|(m, a, w)| Some((m, a, w?)))
        .collect();
    let primitive_ty = if per_primitive.is_empty() {
        "void".to_string()
    } else {
        k.push_str(&format!("struct {name}_gmp\n{{\n"));
        for (m, a, _) in &per_primitive {
            k.push_str(&format!("    uint {m} [[{a}]];\n"));
        }
        k.push_str("};\n");
        format!("{name}_gmp")
    };
    let topology = match gs.output_topology {
        Output::Points => "point",
        Output::LineStrip => "line",
        Output::TriangleStrip => "triangle",
    };
    k.push_str(&format!("using {name}_gmmesh = metal::mesh<{name}_gmv, {primitive_ty}, {vertices}, {primitives}, metal::topology::{topology}>;\n"));

    let mut params = vec![format!("{name}_gmmesh m")];
    params.extend(pass_decls.iter().map(|p| format!("{} {}", p.0, p.1)));
    params.extend(mesh_params);
    params.extend(
        [
            "constant tk_VParams& tv [[buffer(27)]]",
            "constant gm_Params& gp [[buffer(26)]]",
            "const device uchar* tk_s0 [[buffer(30)]]",
            "const device uchar* tk_s1 [[buffer(29)]]",
            "const device uchar* gm_index [[buffer(28)]]",
            "uint3 gm_gid [[threadgroup_position_in_grid]]",
        ]
        .map(String::from),
    );
    let in_words = gs.input.len();
    let n_in = input.vertices();
    k.push_str(&format!("\n[[mesh, max_total_threads_per_threadgroup(1)]]\nvoid gsm_{name}({})\n{{\n", params.join(", ")));
    k.push_str(&format!(
        r#"    uint gm_prim = gm_gid.y * {GROUPS_X}u + gm_gid.x;
    if (gm_prim >= gp.primitives) {{ m.set_primitive_count(0); return; }}
    uint tk_iid = tv.base_instance + gm_gid.z;
"#
    ));
    if !structs[0].is_empty() {
        k.push_str(&format!("    nx_gs::{} gm_in = {{}};\n", structs[0]));
    }
    k.push_str(&format!(
        r#"    for (uint v = 0; v < {n_in}u; v++) {{
        uint gm_k = tv.first + gm_place(gp.order, gm_prim, v, gp.count);
        uint tk_vid = gm_k;
        if (tv.index_type != 0) {{
            tk_vid = tv.index_type == 1 ? uint(gm_index[gm_k]) : tv.index_type == 2 ? uint(((const device ushort*)gm_index)[gm_k]) : ((const device uint*)gm_index)[gm_k];
        }}
        tk_vid = uint(int(tk_vid) + tv.base_vertex);
"#
    ));
    if let Some(ty) = &in_ty {
        k.push_str(&format!("        {ty} tk_in;\n"));
        for (aty, member, l, constant) in &attrs {
            let f = if aty.starts_with("uint") { "tk_fetch_u" } else if aty.starts_with("int") { "tk_fetch_i" } else { "tk_fetch_f" };
            let fetch = format!("tk_in.{member} = {f}((tv.attr[{l}].stream == 0 ? tk_s0 : tk_s1) + tv.attr[{l}].offset + tv.attr[{l}].stride * tk_vid, tv.attr[{l}].format);");
            match constant {
                Some(c) => k.push_str(&format!("        if ({c}) {fetch}\n")),
                None => k.push_str(&format!("        {fetch}\n")),
            }
        }
    }
    k.push_str(&format!("        {ret} gm_o = {name}_gmbody({});\n", args.join(", ")));
    // The vertex stage's outputs into the words the geometry stage reads; attributes it does not write read as
    // (0, 0, 0, 1).
    let point_size = struct_body(vs, &ret).is_some_and(|b| b.contains("gl_PointSize"));
    if !structs[0].is_empty() {
        for (i, w) in gs.input.iter().enumerate() {
            let value = match *w {
                Word::Position(c) => Some(format!("as_type<uint>(gm_o.{pos}[{c}])")),
                Word::PointSize => point_size.then(|| "as_type<uint>(gm_o.gl_PointSize)".to_string()),
                Word::User(l, c) => match outs.iter().find(|o| o.2 == l as usize) {
                    Some((ty, member, _)) if ty.starts_with("float") => Some(format!("as_type<uint>(gm_o.{member}[{c}])")),
                    Some((_, member, _)) => Some(format!("uint(gm_o.{member}[{c}])")),
                    None => (c == 3).then(|| "as_type<uint>(1.0f)".to_string()),
                },
                Word::ClipDistance(_) | Word::Layer | Word::ViewportIndex => None,
            };
            if let Some(value) = value {
                k.push_str(&format!("        gm_in._m0[v * {in_words}u + {i}u] = {value};\n"));
            }
        }
    }
    k.push_str("    }\n    uint gm_vertices = 0, gm_primitives = 0;\n");
    let record = gs.output.len() + 1;
    k.push_str(&format!(
        r#"    for (uint gm_inv = 0; gm_inv < {inv}u; gm_inv++) {{
        nx_gs::{out_ty} gm_out;
        gm_out._m0[0] = 0;
        gm_out._m0[1] = 1;
        nx_gs::{gname}({gargs});
        uint gm_n = min(gm_out._m0[0], {max}u);
        uint gm_run = 0;
        for (uint i = 0; i < gm_n; i++) {{
            uint gm_at = {OUTPUT_HEADER}u + i * {record}u;
            gm_run = gm_out._m0[gm_at] != 0 ? 1 : gm_run + 1;
            {name}_gmv gm_v;
"#,
        inv = gs.invocations,
        out_ty = structs[1],
        gargs = gargs.join(", "),
        max = gs.max_output_vertices
    ));
    let float = |w: usize| format!("as_type<float>(gm_out._m0[gm_at + {}u])", w + 1);
    let float4 = |first: usize| format!("float4({})", (0..4).map(|c| float(first + c)).collect::<Vec<_>>().join(", "));
    let at = word(Word::Position(0)).ok_or("the geometry stage has no position")?;
    k.push_str(&format!(
        "            gm_v.position = {};\n            if (y_negate) gm_v.position.y = -gm_v.position.y;\n            if (depth_gl) gm_v.position.z = (gm_v.position.z + gm_v.position.w) * 0.5;\n",
        float4(at)
    ));
    if gs.output_topology == Output::Points {
        k.push_str(&format!("            gm_v.point_size = {};\n", word(Word::PointSize).map_or("1.0".into(), float)));
    }
    for (i, w) in gs.output.iter().enumerate().filter(|(_, w)| matches!(w, Word::ClipDistance(_))).map(|(w, _)| w).enumerate() {
        k.push_str(&format!("            gm_v.clip_distance[{i}] = {};\n", float(w)));
    }
    for l in &locations {
        k.push_str(&format!("            gm_v.loc{l} = {};\n", float4(word(Word::User(*l, 0)).unwrap_or(0))));
    }
    k.push_str("            m.set_vertex(gm_vertices + i, gm_v);\n");
    // A strip as a list. Metal takes flat inputs from a primitive's first index; the other order keeps the winding.
    match gs.output_topology {
        Output::Points => k.push_str("            m.set_index(gm_primitives, uchar(gm_vertices + i));\n            {\n                uint gm_flat = gm_at;\n"),
        Output::LineStrip => k.push_str(&format!(
            r#"            if (gm_run >= 2) {{
                uint b = gm_vertices + i;
                bool last = gp.provoke_last != 0;
                m.set_index(gm_primitives * 2u, uchar(last ? b : b - 1));
                m.set_index(gm_primitives * 2u + 1u, uchar(last ? b - 1 : b));
                uint gm_flat = last ? gm_at : gm_at - {record}u;
"#
        )),
        Output::TriangleStrip => k.push_str(&format!(
            r#"            if (gm_run >= 3) {{
                uint c = gm_vertices + i;
                bool odd = (gm_run & 1u) == 0u;
                // First vertex provoking: (a, b, c), odd ones (a, c, b); last: (c, a, b), odd ones (c, b, a).
                uint3 t = gp.provoke_last != 0 ? (odd ? uint3(c, c - 1, c - 2) : uint3(c, c - 2, c - 1))
                                               : (odd ? uint3(c - 2, c, c - 1) : uint3(c - 2, c - 1, c));
                m.set_index(gm_primitives * 3u, uchar(t.x));
                m.set_index(gm_primitives * 3u + 1u, uchar(t.y));
                m.set_index(gm_primitives * 3u + 2u, uchar(t.z));
                uint gm_flat = gp.provoke_last != 0 ? gm_at : gm_at - {}u;
"#,
            2 * record
        )),
    }
    if !per_primitive.is_empty() {
        k.push_str(&format!("                {name}_gmp gm_p;\n"));
        for (member, _, w) in &per_primitive {
            k.push_str(&format!("                gm_p.{member} = gm_out._m0[gm_flat + {}u];\n", w + 1));
        }
        k.push_str("                m.set_primitive(gm_primitives, gm_p);\n");
    }
    k.push_str("                gm_primitives++;\n            }\n        }\n        gm_vertices += gm_n;\n    }\n    m.set_primitive_count(gm_primitives);\n}\n");
    out.msl = k;
    Ok(out)
}

/// A declaration of the geometry stage as seen from outside its namespace: its `own` structs qualified.
fn qualify(decl: &str, own: &[&str]) -> String {
    let mut out = String::new();
    for part in decl.split_inclusive([' ', '&', '*', '<', '>', ',']) {
        if own.contains(&part.trim_end_matches([' ', '&', '*', '<', '>', ','])) {
            out.push_str("nx_gs::");
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_of_a_draw() {
        assert_eq!(Input::Strip.primitives(5), 3);
        assert_eq!(Input::Strip.primitives(1), 0);
        assert_eq!(Input::Triangles.primitives(7), 2);
        assert_eq!(Input::LineLoop.primitives(4), 4);
        assert_eq!(Input::TrianglesAdjacency.primitives(12), 2);
    }

    #[test]
    fn own_structs_are_qualified() {
        assert_eq!(qualify("constant _1& cb", &["_1"]), "constant nx_gs::_1& cb");
        assert_eq!(qualify("texture2d<float> _tex", &["_1"]), "texture2d<float> _tex");
    }
}
