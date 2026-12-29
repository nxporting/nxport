// Lookup side of the AOT shader cache built by `nxport-builder shaders build` (crates/builderlib/src/shaders/shader_cache_build.rs).
//
// <cache>/index.txt maps a stage's code bytes to a translated Metal function (`s_<hash>` in
// <cache>/shaders_NNNN.metallib) plus the resource bindings the translated function expects. A stage is
// identified by a two-level hash: a weak hash of its first WEAK_LEN bytes selects candidate sizes, then
// the exact `size` bytes are hashed and compared (the stage's real length isn't known to the engine, and
// whatever follows it in memory must not influence the key).
//
// The cache directory comes from --shader-cache (default: the app's, else the game's data directory's shader_cache/).
// A stage it lacks is looked up in the source set, then among the stages translated on earlier starts, then translated
// here (graphics.dynamic_shaders, on by default; off, its draws are skipped).

use objc2_foundation::NSString;
use objc2_metal::MTLDevice;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const WEAK_LEN: usize = 0x130;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageKind {
    Vertex,
    TessControl,
    TessEval,
    Geometry,
    Fragment,
    Compute,
    Other,
}

#[derive(Clone, Debug)]
pub struct TexBinding {
    /// Its Metal texture / sampler slot (an array's element i is at the array's binding + i).
    pub binding: u32,
    /// Word index of the handle within that constant buffer (packed with a separate sampler's offset and the handle
    /// type, as the translator's TextureHandle::PackOffsets).
    pub handle_index: u32,
    /// Where the handle is: -1 (or 2) the bound texture table, else the stage's constant buffer of that slot (the game
    /// keeps texture handles in its own uniform buffers); a separate sampler's slot + 1 in the high 16 bits.
    pub cbuf_slot: i32,
    /// Element of an indexed texture array (its handle 8 bytes after the previous element's), and the array's length.
    pub element: u32,
    pub count: u32,
    pub ty: String,
    /// `ty` declares a depth-compare sampler ("+Shadow"), precomputed (checked for every binding of every draw).
    pub shadow: bool,
    /// Texture type `ty` declares (MTLTextureType raw value), precomputed for the same reason.
    pub declared: usize,
}

impl TexBinding {
    /// The bindings of a texture the translator declared `count` long (one per array element).
    pub fn expand(binding: u32, cbuf_slot: i32, handle_index: u32, ty: &str, count: u32) -> impl Iterator<Item = TexBinding> + '_ {
        let count = count.max(1);
        (0..count).map(move |element| TexBinding {
            binding: binding + element,
            handle_index,
            cbuf_slot,
            element,
            count,
            ty: ty.to_string(),
            shadow: ty.contains("Shadow"),
            declared: declared_texture_type(ty),
        })
    }

    /// Whether the handle is in the bound texture table (cbuf 2) rather than one of the game's uniform buffers.
    pub fn in_table(&self) -> bool {
        self.cbuf_slot < 0 || self.cbuf_slot & 0xffff == 2
    }

    /// Its handle's key in the per-stage handle lists: the bound table entry, or (handles from uniform buffers) a key
    /// of its own per binding.
    pub fn handle_key(&self) -> i32 {
        if self.in_table() && self.handle_index >> 14 == 0 {
            (self.handle_index.wrapping_sub(8) / 2) as i32 + self.element as i32
        } else {
            0x4000_0000 | self.binding as i32
        }
    }
}


#[derive(Clone, Debug)]
pub struct CachedStage {
    pub kind: StageKind,
    pub entry: String,
    /// Bytes from the start of the stage data (0x30 preamble + 0x50 SPH + code) to the end of the code.
    pub code_end: usize,
    /// Vertex attribute locations the stage reads (function constant id == location).
    pub attrs: Vec<u32>,
    /// Fragment color outputs the stage writes (function constant id == 32 + location).
    pub colors: Vec<u32>,
    /// Varying (user(locnN)) locations a vertex stage writes / a fragment stage reads. A fragment input the paired
    /// vertex stage does not write is switched off with function constant 48 + N (it reads zero).
    pub varyings: Vec<u32>,
    /// (Metal buffer index, guest constant buffer slot)
    pub cbuffers: Vec<(u32, u32)>,
    /// (Metal buffer index, bytes): constant buffers the stage reads only at literal offsets below `bytes` (index
    /// line `cx`). Others may be read anywhere in their declared 64 KB.
    pub cbuf_extent: Vec<(u32, u32)>,
    pub textures: Vec<TexBinding>,
    pub images: Vec<TexBinding>,
    /// Storage buffers: (Metal buffer index, storage slot, cbuf holding the descriptor, descriptor offset in words).
    pub sbuffers: Vec<(u32, u32, u32, u32)>,
    /// Metal buffer indices of storage buffers the stage never writes (index line `sr`; spirv-cross's `const device`).
    /// Caches built before the line existed have none: every storage buffer then counts as written.
    pub sb_readonly: Vec<u32>,
    /// The stage clamps computed constant buffer reads to the bound sizes the engine writes into the driver cbuf (index
    /// line `cl`; msl_specialize.bound_cbuf_reads): it needs binding 17 even when it reads nothing else there.
    pub cbuf_limits: bool,
    /// The stage has the sampler border emulation (index line `nb`; function constant 80) and, for a fragment stage, the
    /// colour logic operation (index line `nl`; function constant 82). Caches built before them have neither: such a
    /// stage is drawn with Metal's own borders and no shader logic operation.
    pub border_code: bool,
    pub logic_code: bool,
    /// A fragment stage with flat inputs (index line `fl`): NVN takes their value from the provoking vertex.
    pub flat_inputs: bool,
    /// Sampled textures of the bound texture table come from the descriptor heaps (index line `th`): the engine
    /// writes heap addresses and handles into the driver cbuf (binding 17) instead of binding textures.
    pub texture_heap: bool,
    /// A heap stage whose tiny kernels take their samplers as parameters (index line `tks`).
    pub tiny_samplers: bool,
    /// The stage has a compute version for the tiny-pass path (index line `tk`): tkv_<entry> for a
    /// vertex stage, tkf_<entry> for a fragment stage.
    pub tiny_kernel: bool,
    /// Fragment kernels: Metal texture bindings sampled with implicit LOD (index `tk <list>`; `-` none). None: unknown
    /// (older caches), every sampled texture must then have one level.
    pub tiny_implicit: Option<Vec<u32>>,
    /// Fragment kernels that apply folded clears (index line `tkc`).
    pub tiny_clears: bool,
    /// The stage has a batched variant tb_<entry> (index line `tb`, crates/builderlib/src/shaders/batch_kernels.rs): the constant
    /// buffer bindings its address table holds, in order.
    pub batch_cbufs: Option<Vec<u32>>,
    /// The stage has an argument-buffer variant ab_<entry> (index line `ab`, crates/builderlib/src/shaders/arg_kernels.rs): its
    /// struct's members in order, (class, original binding) with class b'c' constant buffer, b'b' device buffer,
    /// b't' texture, b's' sampler.
    pub args: Option<Vec<(u8, u32)>>,
    /// The stage as drawn with early fragment tests (index line `et`): the same but for `ft_<entry>` as its function.
    pub early: Option<Box<CachedStage>>,
    /// This is such a twin.
    pub tests_early: bool,
    /// Compute workgroup size (the kernel does not declare it; Metal takes it at dispatch).
    pub local_size: [u32; 3],
    /// Fragment stage only: its SPH says it can discard (KillsPixels), writes depth or sample mask, or stores to
    /// memory. Read from the stage's own header at lookup (the hash covers it, so it is fixed per entry).
    pub fs_effects: OnceLock<bool>,
}

impl CachedStage {
    /// Adds the twin drawn with early fragment tests.
    fn add_early(&mut self) {
        let mut e = self.clone();
        e.tests_early = true;
        self.early = Some(Box::new(e));
    }

    /// The stage for a draw with this depth-stencil state: its early-testing twin where there is one. Not for depth EQUAL:
    /// Metal's early test there fails against the depth a discarding pre-pass left (TotK's foliage loses pixels).
    pub(crate) fn for_tests(&self, depth_stencil: u64) -> &CachedStage {
        const EQUAL: u64 = 3;
        let tested = depth_stencil & 1 != 0 && (depth_stencil >> 2) & 0xF != EQUAL;
        self.early.as_deref().filter(|_| tested).unwrap_or(self)
    }

    /// A fragment stage of the engine's own, which binds nothing of the game's.
    pub(crate) fn fragment_of_engine(entry: &str) -> Self {
        CachedStage {
            kind: StageKind::Fragment,
            entry: entry.to_string(),
            code_end: 0,
            attrs: Vec::new(),
            colors: Vec::new(),
            varyings: Vec::new(),
            cbuffers: Vec::new(),
            cbuf_extent: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            sbuffers: Vec::new(),
            sb_readonly: Vec::new(),
            cbuf_limits: false,
            border_code: false,
            logic_code: false,
            flat_inputs: false,
            texture_heap: false,
            tiny_samplers: false,
            tiny_kernel: false,
            tiny_implicit: None,
            tiny_clears: false,
            batch_cbufs: None,
            args: None,
            early: None,
            tests_early: false,
            local_size: [0; 3],
            fs_effects: OnceLock::new(),
        }
    }

    /// Bytes of the constant buffer at Metal index `binding` the stage can read: its literal-offset extent, else `max`.
    pub fn cbuf_read_len(&self, binding: u32, max: usize) -> usize {
        self.cbuf_extent
            .iter()
            .find(|&&(b, _)| b == binding)
            .map_or(max, |&(_, n)| (n as usize).min(max))
    }
}

struct Candidate {
    size: usize,
    full: u64,
    stage: usize,
}

struct Index {
    weak: HashMap<u64, Vec<Candidate>>,
    stages: Vec<CachedStage>,
}

static INDEX: OnceLock<Option<Index>> = OnceLock::new();

pub fn cache_dir() -> std::path::PathBuf {
    static D: OnceLock<std::path::PathBuf> = OnceLock::new();
    D.get_or_init(|| {
        if let Some(dir) = &crate::settings::get().files.shader_cache {
            return dir.clone();
        }
        crate::profile::data_subdir("shader_cache").unwrap_or_else(|| "shader_cache".into())
    })
    .clone()
}

pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

fn parse_kind(s: &str) -> StageKind {
    match s {
        "Vertex" => StageKind::Vertex,
        "TessellationControl" => StageKind::TessControl,
        "TessellationEvaluation" => StageKind::TessEval,
        "Geometry" => StageKind::Geometry,
        "Fragment" => StageKind::Fragment,
        "Compute" => StageKind::Compute,
        _ => StageKind::Other,
    }
}

fn parse_index(text: &str) -> Index {
    let mut idx = Index {
        weak: HashMap::new(),
        stages: Vec::new(),
    };
    let mut cur: Option<(u64, usize, u64, CachedStage)> = None;
    let mut early = false;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.as_slice() {
            ["S", weak, size, full, stage, _instance_id] => {
                let (Ok(weak), Ok(size), Ok(full)) = (
                    u64::from_str_radix(weak, 16),
                    size.parse::<usize>(),
                    u64::from_str_radix(full, 16),
                ) else {
                    continue;
                };
                cur = Some((
                    weak,
                    size,
                    full,
                    CachedStage {
                        kind: parse_kind(stage),
                        entry: format!("s_{:016x}", full),
                        code_end: size,
                        attrs: Vec::new(),
                        colors: Vec::new(),
                        varyings: Vec::new(),
                        cbuffers: Vec::new(),
                        cbuf_extent: Vec::new(),
                        textures: Vec::new(),
                        images: Vec::new(),
                        sbuffers: Vec::new(),
                        sb_readonly: Vec::new(),
                        cbuf_limits: false,
                        border_code: false,
                        logic_code: false,
                        flat_inputs: false,
                        texture_heap: false,
                        tiny_samplers: false,
                        tiny_kernel: false,
                        tiny_implicit: None,
                        tiny_clears: false,
                        batch_cbufs: None,
                        args: None,
                        early: None,
                        tests_early: false,
                        local_size: [1, 1, 1],
                        fs_effects: OnceLock::new(),
                    },
                ));
            }
            ["va", locs @ ..] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.attrs = locs.iter().filter_map(|l| l.parse().ok()).collect();
                }
            }
            ["ls", x, y, z] => {
                if let (Some((.., st)), Ok(x), Ok(y), Ok(z)) =
                    (cur.as_mut(), x.parse(), y.parse(), z.parse())
                {
                    st.local_size = [x, y, z];
                }
            }
            ["vy", locs @ ..] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.varyings = locs.iter().filter_map(|l| l.parse().ok()).collect();
                }
            }
            ["co", locs @ ..] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.colors = locs.iter().filter_map(|l| l.parse().ok()).collect();
                }
            }
            ["cl"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.cbuf_limits = true;
                }
            }
            ["nb"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.border_code = true;
                }
            }
            ["nl"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.logic_code = true;
                }
            }
            ["et"] => early = true,
            ["fl"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.flat_inputs = true;
                }
            }
            ["th"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.texture_heap = true;
                }
            }
            ["tks"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.tiny_samplers = true;
                }
            }
            ["tk"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.tiny_kernel = true;
                }
            }
            ["ab", members @ ..] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.args = members
                        .iter()
                        .map(|m| Some((*m.as_bytes().first()?, m.get(1..)?.parse().ok()?)))
                        .collect::<Option<Vec<_>>>();
                }
            }
            ["tb", bindings @ ..] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.batch_cbufs = Some(bindings.iter().filter_map(|b| b.parse().ok()).collect());
                }
            }
            ["tkc"] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.tiny_clears = true;
                }
            }
            ["tk", list] => {
                if let Some((.., st)) = cur.as_mut() {
                    st.tiny_kernel = true;
                    st.tiny_implicit = Some(if *list == "-" {
                        Vec::new()
                    } else {
                        list.split(',').filter_map(|b| b.parse().ok()).collect()
                    });
                }
            }
            ["sr", binding] => {
                if let (Some((.., st)), Ok(b)) = (cur.as_mut(), binding.parse()) {
                    st.sb_readonly.push(b);
                }
            }
            ["sb", binding, slot, cb_slot, cb_off] => {
                if let (Some((.., st)), Ok(b), Ok(s), Ok(c), Ok(o)) = (
                    cur.as_mut(),
                    binding.parse(),
                    slot.parse(),
                    cb_slot.parse(),
                    cb_off.parse(),
                ) {
                    st.sbuffers.push((b, s, c, o));
                }
            }
            ["cx", binding, bytes] => {
                if let (Some((.., st)), Ok(b), Ok(n)) =
                    (cur.as_mut(), binding.parse(), bytes.parse())
                {
                    st.cbuf_extent.push((b, n));
                }
            }
            ["cb", binding, slot] => {
                if let (Some((.., st)), Ok(b), Ok(s)) =
                    (cur.as_mut(), binding.parse(), slot.parse())
                {
                    st.cbuffers.push((b, s));
                }
            }
            [kind @ ("tex" | "img"), binding, cbuf_slot, handle, ty, rest @ ..] => {
                if let (Some((.., st)), Ok(binding), Ok(cbuf_slot), Ok(handle_index)) = (
                    cur.as_mut(),
                    binding.parse(),
                    cbuf_slot.parse::<i32>(),
                    handle.parse(),
                ) {
                    // Optional array length (indexed textures).
                    let count = rest.first().and_then(|n| n.parse().ok()).unwrap_or(1);
                    if *kind == "tex" {
                        st.textures.extend(TexBinding::expand(binding, cbuf_slot, handle_index, ty, count))
                    } else {
                        st.images.extend(TexBinding::expand(binding, cbuf_slot, handle_index, ty, 1))
                    }
                }
            }
            ["E"] => {
                if let Some((weak, size, full, mut st)) = cur.take() {
                    if std::mem::take(&mut early) {
                        st.add_early();
                    }
                    idx.stages.push(st);
                    let stage = idx.stages.len() - 1;
                    idx.weak
                        .entry(weak)
                        .or_default()
                        .push(Candidate { size, full, stage });
                }
            }
            _ => {}
        }
    }
    idx
}

fn index() -> Option<&'static Index> {
    INDEX
        .get_or_init(|| {
            let path = cache_dir().join("index.txt");
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let idx = parse_index(&text);
                    println!(
                        "[+] Shader cache: {} stages from {}",
                        idx.stages.len(),
                        path.display()
                    );
                    Some(idx)
                }
                Err(_) => {
                    println!(
                        "[!] Shader cache: {} not found; {}",
                        path.display(),
                        if crate::settings::get().graphics.dynamic_shaders {
                            "shaders are translated as the game loads them"
                        } else {
                            "nothing is drawn"
                        }
                    );
                    None
                }
            }
        })
        .as_ref()
}

/// Stages translated at run time are kept for later starts in <app support>/translated_shaders/<build>/: index.txt
/// (records in the cache index format) and <entry>.metal (the specialized source, compiled again when the game first uses
/// the stage). <build> is the source hash of everything that shapes a translation (sass2spv, metalshaderlib, this file),
/// so every engine built from the same translator shares the stages, wherever its executable is. owners.txt lists the
/// executables that used a folder; one none of them exists any more is removed.
fn runtime_dir() -> Option<&'static std::path::Path> {
    static D: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    D.get_or_init(|| {
        if !crate::settings::get().graphics.dynamic_shaders {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        let root = crate::profile::data_dir()?.join("translated_shaders");
        // Kept per source hash of what shapes a translation, shared by every executable built from those sources
        // (copies and rebuilds included): a stage is translated once per translator, not once per binary.
        let mut id = Vec::new();
        id.extend(sass2spv::SOURCE_HASH.as_bytes());
        id.extend(nxport_metalshaderlib::SOURCE_HASH.as_bytes());
        id.extend(env!("TRANSLATE_SOURCE_HASH").as_bytes());
        let name = format!("{:016x}", fnv1a64(&id));
        // A folder goes once no executable that used it exists (owners.txt lists them; program.txt names the last, as
        // older engines read it).
        let owners = |dir: &std::path::Path| -> Vec<String> {
            let list = std::fs::read_to_string(dir.join("owners.txt")).unwrap_or_default();
            let last = std::fs::read_to_string(dir.join("program.txt")).unwrap_or_default();
            list.lines().chain(std::iter::once(last.trim_end())).filter(|l| !l.is_empty()).map(str::to_string).collect()
        };
        for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            if e.file_name() == name.as_str() || !e.path().is_dir() {
                continue;
            }
            if !owners(&e.path()).iter().any(|p| std::path::Path::new(p).exists()) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let d = root.join(name);
        std::fs::create_dir_all(&d).ok()?;
        let me = exe.to_string_lossy().into_owned();
        let mut list: Vec<String> = owners(&d).into_iter().filter(|p| std::path::Path::new(p).exists()).collect();
        if !list.contains(&me) {
            list.push(me.clone());
        }
        let _ = std::fs::write(d.join("owners.txt"), list.join("\n") + "\n");
        let _ = std::fs::write(d.join("program.txt"), me);
        Some(d)
    })
    .as_deref()
}

/// The stages kept from earlier starts (runtime_dir), read once.
fn runtime_index() -> Option<&'static Index> {
    static R: OnceLock<Option<Index>> = OnceLock::new();
    R.get_or_init(|| {
        let text = std::fs::read_to_string(runtime_dir()?.join("index.txt")).ok()?;
        let idx = parse_index(&text);
        println!("[+] Shader cache: {} stages translated on earlier starts", idx.stages.len());
        Some(idx)
    })
    .as_ref()
}

/// Entries whose library has been compiled (from either source); full hashes already written to runtime_dir.
static COMPILED: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
static SAVED: OnceLock<Mutex<std::collections::HashSet<u64>>> = OnceLock::new();

/// Compiles specialized MSL as the cache build does (compiler defaults, -fpreserve-invariance).
fn compile_msl(
    src: &str,
    entry: &str,
) -> Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLLibrary>>> {
    compile_msl_as(src, entry, None)
}

/// compile_msl with a language version (mesh functions need Metal 3).
fn compile_msl_as(
    src: &str,
    entry: &str,
    version: Option<objc2_metal::MTLLanguageVersion>,
) -> Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLLibrary>>> {
    let device = super::device()?;
    let options = objc2_metal::MTLCompileOptions::new();
    options.setPreserveInvariance(true);
    // Texture atomics (member functions of the texture) exist from Metal 3.1.
    let version = version.or_else(|| src.contains(".atomic_").then_some(objc2_metal::MTLLanguageVersion::Version3_1));
    if let Some(v) = version {
        options.setLanguageVersion(v);
    }
    match device.newLibraryWithSource_options_error(&NSString::from_str(src), Some(&options)) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("[dynamic-shader] Metal compile error for {entry}: {}", e.localizedDescription());
            None
        }
    }
}

/// The shader cache as source: <cache>/source/index.txt and <cache>/source.pack (source_pack), the stages' specialized
/// MSL. An app built without Apple's Metal compiler (an .ipa built on Windows) ships this instead of compiled
/// libraries: a stage is compiled from it the first time the game uses it, without translating it.
fn source_set() -> Option<&'static (Index, super::source_pack::Pack)> {
    static R: OnceLock<Option<(Index, super::source_pack::Pack)>> = OnceLock::new();
    R.get_or_init(|| {
        let text = std::fs::read_to_string(cache_dir().join("source").join("index.txt")).ok()?;
        let pack = super::source_pack::Pack::open(&cache_dir().join("source.pack"))?;
        let idx = parse_index(&text);
        println!("[+] Shader cache: {} stages as source ({} in the pack), compiled on first use", idx.stages.len(), pack.len());
        Some((idx, pack))
    })
    .as_ref()
}

/// A stage kept from an earlier start, with its library compiled on first use.
fn runtime_stage(st: &'static CachedStage) -> Option<&'static CachedStage> {
    let dir = runtime_dir()?;
    compiled_stage(st, || std::fs::read_to_string(dir.join(format!("{}.metal", st.entry))).ok())
}

/// `st` with its library compiled from `source` on first use.
fn compiled_stage(st: &'static CachedStage, source: impl FnOnce() -> Option<String>) -> Option<&'static CachedStage> {
    let compiled = COMPILED.get_or_init(Default::default);
    if compiled.lock().unwrap().contains(&st.entry) {
        return Some(st);
    }
    let src = source()?;
    // Shader work like a translation: the compile indicator counts it.
    crate::gpu::pipeline_list::stage_queued();
    let lib = compile_msl(&src, &st.entry);
    crate::gpu::pipeline_list::stage_done();
    let lib = lib?;
    super::translated::register_dynamic_library(&st.entry, lib);
    compiled.lock().unwrap().insert(st.entry.clone());
    Some(st)
}

/// Writes a stage translated at run time to runtime_dir: its source, then its index record (in that order, so a record
/// never names a missing source).
fn save_runtime_stage(weak: u64, full: u64, st: &CachedStage, msl: &str) {
    use std::fmt::Write;
    let Some(dir) = runtime_dir() else { return };
    let saved = SAVED.get_or_init(|| {
        Mutex::new(runtime_index().map_or_else(Default::default, |i| {
            i.weak.values().flatten().map(|c| c.full).collect()
        }))
    });
    let mut saved = saved.lock().unwrap();
    if !saved.insert(full) || std::fs::write(dir.join(format!("{}.metal", st.entry)), msl).is_err() {
        return;
    }
    let nums = |v: &[u32]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
    let mut r = format!("S {weak:016x} {} {full:016x} {} 0\n", st.code_end, stage_kind_str(st.kind));
    for (tag, v) in [("va", &st.attrs), ("co", &st.colors), ("vy", &st.varyings)] {
        if !v.is_empty() {
            let _ = writeln!(r, "{tag} {}", nums(v));
        }
    }
    if st.kind == StageKind::Compute {
        let _ = writeln!(r, "ls {}", nums(&st.local_size));
    }
    for (b, slot) in &st.cbuffers {
        let _ = writeln!(r, "cb {b} {slot}");
    }
    for (b, n) in &st.cbuf_extent {
        let _ = writeln!(r, "cx {b} {n}");
    }
    if st.cbuf_limits {
        r.push_str("cl\n");
    }
    if st.border_code {
        r.push_str("nb\n");
    }
    if st.logic_code {
        r.push_str("nl\n");
    }
    if st.early.is_some() {
        r.push_str("et\n");
    }
    if st.flat_inputs {
        r.push_str("fl\n");
    }
    if st.texture_heap {
        r.push_str("th\n");
    }
    if st.tiny_samplers {
        r.push_str("tks\n");
    }
    if st.tiny_kernel {
        match &st.tiny_implicit {
            Some(l) if l.is_empty() => r.push_str("tk -\n"),
            Some(l) => {
                let _ = writeln!(r, "tk {}", l.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(","));
            }
            None => r.push_str("tk\n"),
        }
        if st.tiny_clears {
            r.push_str("tkc\n");
        }
    }
    for b in &st.sb_readonly {
        let _ = writeln!(r, "sr {b}");
    }
    for (b, s, c, o) in &st.sbuffers {
        let _ = writeln!(r, "sb {b} {s} {c} {o}");
    }
    for (tag, list) in [("tex", &st.textures), ("img", &st.images)] {
        for t in list.iter().filter(|t| t.element == 0) {
            let n = if t.count > 1 { format!(" {}", t.count) } else { String::new() };
            let _ = writeln!(r, "{tag} {} {} {} {}{n}", t.binding, t.cbuf_slot, t.handle_index, t.ty);
        }
    }
    r.push_str("E\n");
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("index.txt")) {
        let _ = f.write_all(r.as_bytes());
    }
}

pub static DYNAMIC_STAGES: OnceLock<Mutex<HashMap<u64, &'static CachedStage>>> = OnceLock::new();
static DYNAMIC_STAGES_BY_HASH: OnceLock<Mutex<HashMap<u64, &'static CachedStage>>> =
    OnceLock::new();

/// The stage translated here for the code at `data`, if that code is still there. Games unload shader archives and load
/// others into the same memory; the address alone would keep the old stage for a different program.
unsafe fn dynamic_at(data: u64) -> Option<&'static CachedStage> {
    let st = *DYNAMIC_STAGES.get()?.lock().unwrap().get(&data)?;
    let full = u64::from_str_radix(st.entry.strip_prefix("s_")?, 16).ok()?;
    let len = st.code_end;
    if len == 0 || crate::guest::exec::crash_handler::readable_len(data as usize, len) < len {
        return None;
    }
    (fnv1a64(std::slice::from_raw_parts(data as *const u8, len)) == full).then_some(st)
}

/// Resolves a stage by the code bytes at `data` (a host pointer to the NVN stage data).
///
/// # Safety
/// `data` must point at readable guest memory covering at least the stage's real size (the executor
/// already reads a 64 KB window there for dumping).
pub unsafe fn lookup(data: u64) -> Option<&'static CachedStage> {
    lookup_as(data, true)
}

/// As lookup, but a stage whose library is still to be compiled from source (source set, stages of earlier starts)
/// gives None instead of being compiled here: programs register many stages at once while the game loads, and those
/// compiles belong on the translation threads (metal/programs.rs), not on the game's thread.
pub unsafe fn lookup_compiled(data: u64) -> Option<&'static CachedStage> {
    lookup_as(data, false)
}

unsafe fn lookup_as(data: u64, compile: bool) -> Option<&'static CachedStage> {
    if let Some(st) = dynamic_at(data) {
        return Some(st);
    }
    if data < 0x1_0000_0000 {
        return None;
    }
    let weak = fnv1a64(std::slice::from_raw_parts(data as *const u8, WEAK_LEN));
    let find = |idx: &'static Index| -> Option<&'static CachedStage> {
        idx.weak.get(&weak)?.iter().find_map(|c| {
            let bytes = std::slice::from_raw_parts(data as *const u8, c.size);
            (fnv1a64(bytes) == c.full).then(|| &idx.stages[c.stage])
        })
    };
    let st = match index().and_then(find) {
        Some(st) => st,
        // A stage the source set lacks, or whose source fails to compile, goes on to the stages of earlier starts and
        // then to translation (the caller's lookup_or_translate_dynamic).
        None if !compile => {
            let st = source_set().and_then(|(idx, _)| find(idx)).or_else(|| runtime_index().and_then(find))?;
            COMPILED.get_or_init(Default::default).lock().unwrap().contains(&st.entry).then_some(st)?
        }
        None => match source_set().and_then(|(idx, pack)| compiled_stage(find(idx)?, || pack.source(&find(idx)?.entry))) {
            Some(st) => st,
            None => runtime_stage(runtime_index().and_then(find)?)?,
        },
    };
    if st.kind == StageKind::Fragment {
        st.fs_effects.get_or_init(|| fragment_effects(data));
    }
    Some(st)
}

/// The compute stages of the cache index (entry names, each once): their pipelines need no draw state, so all of them
/// can be made before the game dispatches them (translated::queue_compute).
pub fn compute_entries() -> Vec<&'static str> {
    let Some(idx) = index() else { return Vec::new() };
    let mut seen = std::collections::HashSet::new();
    idx.stages.iter().filter(|s| s.kind == StageKind::Compute && seen.insert(s.entry.as_str())).map(|s| s.entry.as_str()).collect()
}

/// A stage of the cache index by its entry name (`s_<hash>`).
pub fn by_entry(entry: &str) -> Option<&'static CachedStage> {
    // The first of duplicate entries, as lookup finds it (pipeline keys hold the stage's address).
    fn first(idx: &'static Index, map: &'static OnceLock<HashMap<&'static str, usize>>, entry: &str) -> Option<&'static CachedStage> {
        let m = map.get_or_init(|| {
            let mut m = HashMap::new();
            for (i, s) in idx.stages.iter().enumerate() {
                m.entry(s.entry.as_str()).or_insert(i);
            }
            m
        });
        m.get(entry).map(|&i| &idx.stages[i])
    }
    static M: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    static S: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    static R: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    if let Some(st) = index().and_then(|idx| first(idx, &M, entry)) {
        return Some(st);
    }
    // As lookup goes on: the source set, then the stages translated on earlier starts, their libraries compiled here, so
    // listed pipelines that use them are made ahead too (else they would be left out as missing shaders and compiled
    // again at every start where the game first draws them).
    if let Some((idx, pack)) = source_set() {
        if let Some(st) = first(idx, &S, entry) {
            return compiled_stage(st, || pack.source(&st.entry));
        }
    }
    runtime_stage(first(runtime_index()?, &R, entry)?)
}

fn stage_kind_str(k: StageKind) -> &'static str {
    match k {
        StageKind::Vertex => "Vertex",
        StageKind::Fragment => "Fragment",
        StageKind::Compute => "Compute",
        _ => "Other",
    }
}

/// A guest stage translated at run time as the cache build translates it: its stage, manifest, bytes of stage data up to
/// the end of its code, full hash, entry name `s_<full>` and specialized MSL (with attributes, colours and varyings).
pub(super) struct RuntimeStage {
    pub stage: sass2spv::ShaderStage,
    pub info: sass2spv::manifest::ShaderManifest,
    pub compute_fields: Option<[i32; 4]>,
    /// The stage's guest code (readable bytes from its start, up to 64 KiB).
    pub code_slice: &'static [u8],
    pub total: usize,
    pub full: u64,
    pub entry: String,
    pub specialized: String,
    pub attrs: Vec<u32>,
    pub colors: Vec<u32>,
    pub varyings: Vec<u32>,
    /// A geometry stage's vertex arrays.
    pub geometry: Option<sass2spv::translation::geometry_mesh::GeometryMesh>,
}

/// Translates the guest stage at `data` (control section `control`; `stage_index` 1 = fragment when its header does not
/// say) to specialized MSL.
pub(super) unsafe fn translate_runtime(data: u64, control: u64, stage_index: usize) -> Option<RuntimeStage> {
    translate_for(data, control, stage_index, None, false, &[])
}

/// translate_runtime of a fragment stage with the alpha test (alpha_test.rs).
pub(super) unsafe fn translate_alpha_tested(data: u64, control: u64) -> Option<RuntimeStage> {
    translate_for(data, control, 1, None, true, &[])
}

/// translate_runtime of a geometry stage for the primitives it is given.
pub(super) unsafe fn translate_geometry(data: u64, control: u64, input: sass2spv::types::InputTopology) -> Option<RuntimeStage> {
    let state = sass2spv::accessor::GraphicsState { topology: input, ..sass2spv::accessor::GraphicsState::engine() };
    translate_for(data, control, 2, Some(state), false, &[])
}

/// GLSLC control section +0x718 bit 0: the stage asks for early fragment tests.
unsafe fn asks_early_tests(control: u64) -> bool {
    control >= 0x1_0000_0000
        && *(control as *const u32) == 0x9876_1234
        && *((control + 0x20) as *const u32) >= 0x71c
        && *((control + 0x718) as *const u32) & 1 != 0
}

unsafe fn translate_for(
    data: u64,
    control: u64,
    stage_index: usize,
    state: Option<sass2spv::accessor::GraphicsState>,
    alpha_tested: bool,
    buffer_textures: &[sass2spv::accessor::BufferTexture],
) -> Option<RuntimeStage> {
    let magic = *(data as *const u32);
    // Compute stages: TotK's carry a 0x12345679 preamble; older GLSLC output has none and is told apart by its control
    // section's workgroup size, as in the cache build.
    let workgroup = control >= 0x1_0000_0000
        && *(control as *const u32) == 0x9876_1234
        && *((control + 0x20) as *const u32) >= 0x74c
        && *((control + 0x748) as *const u32) > 0;
    let stage = if magic == 0x12345679 || (magic != 0x12345678 && workgroup) {
        sass2spv::ShaderStage::Compute
    } else if magic == 0x12345678 {
        let sph_word0 = *((data + 0x30) as *const u32);
        let sph_type = (sph_word0 >> 10) & 0xF;
        sass2spv::ShaderStage::from_sph_type(sph_type).unwrap_or(if stage_index == 1 {
            sass2spv::ShaderStage::Fragment
        } else {
            sass2spv::ShaderStage::Vertex
        })
    } else if stage_index == 1 {
        sass2spv::ShaderStage::Fragment
    } else {
        sass2spv::ShaderStage::Vertex
    };

    let cb1 = if control >= 0x1_0000_0000 && *(control as *const u32) == 0x9876_1234 {
        let ctrl_size = *((control + 0x20) as *const u32) as u64;
        if ctrl_size >= 0x708 {
            let off = *((control + 0x700) as *const u32) as i32;
            if off > 0 && off <= 0x10_0000 {
                off
            } else {
                -1
            }
        } else {
            -1
        }
    } else {
        -1
    };

    // Compute stages: workgroup size and shared memory from the control section, as the cache build reads them (which of
    // +0x754 / +0x760 / +0x710 is shared and which local memory is not pinned down: both get the largest).
    let ctrl_u32 = |off: u64| *((control + off) as *const u32);
    let compute_fields = (stage == sass2spv::ShaderStage::Compute
        && control >= 0x1_0000_0000
        && ctrl_u32(0) == 0x9876_1234
        && ctrl_u32(0x20) >= 0x764)
        .then(|| {
            let mem = (ctrl_u32(0x754).max(ctrl_u32(0x760)).max(ctrl_u32(0x710)) + 15) & !15;
            [ctrl_u32(0x748) as i32, ctrl_u32(0x74c) as i32, ctrl_u32(0x750) as i32, mem as i32]
        });

    let stage_hint = match stage {
        sass2spv::ShaderStage::Compute => 3,
        sass2spv::ShaderStage::Fragment => 1,
        sass2spv::ShaderStage::Vertex => 2,
        sass2spv::ShaderStage::Geometry => 4,
        _ => 0,
    };

    // Stages near the end of a mapping: a fixed window would read past it.
    let code_slice = std::slice::from_raw_parts(data as *const u8, crate::guest::exec::crash_handler::readable_len(data as usize, crate::gpu::stage_extent(control)));
    let target = sass2spv::Target::Msl(sass2spv::MSL_ENTRY_PLACEHOLDER.into());
    let (msl, info, size, geometry) = match sass2spv::pipeline::translate_stage_for(
        code_slice,
        stage_hint,
        cb1,
        compute_fields,
        &target,
        state,
        sass2spv::accessor::Host { buffer_textures: buffer_textures.to_vec(), ..Default::default() },
    ) {
        Ok(p) if !p.msl.is_empty() => {
            let info = p.manifest();
            (p.msl, info, p.size as usize, p.geometry)
        }
        Ok(_) => {
            eprintln!("[dynamic-shader] sass2spv produced no MSL at 0x{data:x}");
            return None;
        }
        Err(e) => {
            eprintln!("[dynamic-shader] sass2spv error at 0x{data:x}: {e}");
            return None;
        }
    };

    let total = if magic == 0x12345679 {
        0x100 + size
    } else if magic == 0x12345678 {
        0x30 + size
    } else {
        size
    };
    let full = fnv1a64(&code_slice[..total.min(code_slice.len())]);

    // A stage translated for buffer textures is a function of its own.
    let entry = if buffer_textures.is_empty() { format!("s_{full:016x}") } else { format!("s_{full:016x}_b{:x}", fnv1a64(format!("{buffer_textures:?}").as_bytes())) };
    let msl_raw = msl.replace(sass2spv::MSL_ENTRY_PLACEHOLDER, &entry);
    let (specialized, attrs, colors, varyings) = super::msl_specialize::specialize_for(&msl_raw, alpha_tested);

    Some(RuntimeStage { stage, info, compute_fields, code_slice, total, full, entry, specialized, attrs, colors, varyings, geometry })
}

/// A library with the wide-line mesh function (`wlm_<entry>`, tiny_kernels::wide_line_mesh) of the vertex stage whose
/// guest code is at `data`: the stage is translated again here, and only draws of wide lines need it. None when the
/// stage cannot run as a mesh function or translates to another entry than the cache's.
pub(super) unsafe fn wide_line_library(
    data: u64,
    control: u64,
    entry: &str,
) -> Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLLibrary>>> {
    let rs = translate_runtime(data, control, 0)?;
    if rs.stage != sass2spv::ShaderStage::Vertex || rs.entry != entry {
        return None;
    }
    let mesh = nxport_metalshaderlib::tiny_kernels::wide_line_mesh(&rs.specialized)?;
    compile_msl_as(&format!("{}{}", rs.specialized, mesh), entry, Some(objc2_metal::MTLLanguageVersion::Version3_0))
}

/// Compiles the mesh function of a draw with a geometry stage (translated/geometry.rs).
pub(super) fn compile_mesh(src: &str, entry: &str) -> Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLLibrary>>> {
    compile_msl_as(src, entry, Some(objc2_metal::MTLLanguageVersion::Version3_0))
}

/// Compiles a variant of a stage (metal/tile_feedback.rs) from MSL.
pub(super) fn compile_variant(src: &str, entry: &str) -> Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLLibrary>>> {
    compile_msl(src, entry)
}

/// Translates and compiles a missing guest shader stage synchronously into a Metal library.
pub unsafe fn lookup_or_translate_dynamic(
    data: u64,
    control: u64,
    stage_index: usize,
) -> Option<&'static CachedStage> {
    if data < 0x1_0000_0000 || !crate::settings::get().graphics.dynamic_shaders {
        return None;
    }
    if let Some(st) = dynamic_at(data) {
        return Some(st);
    }
    translate_dynamic(data, control, stage_index, &[])
}

/// A stage translated for the buffer textures bound to its bindings (not registered for lookups by address: the caller
/// keeps it, translated::buffer_texture).
pub(super) unsafe fn translate_buffer_variant(
    data: u64,
    control: u64,
    stage_index: usize,
    buffer_textures: &[sass2spv::accessor::BufferTexture],
) -> Option<&'static CachedStage> {
    translate_dynamic(data, control, stage_index, buffer_textures)
}

unsafe fn translate_dynamic(
    data: u64,
    control: u64,
    stage_index: usize,
    buffer_textures: &[sass2spv::accessor::BufferTexture],
) -> Option<&'static CachedStage> {
    let variant = !buffer_textures.is_empty();
    let RuntimeStage { stage, info, compute_fields, code_slice, total, full, entry, specialized, attrs, colors, varyings, geometry: _ } =
        translate_for(data, control, stage_index, None, false, buffer_textures)?;
    if variant {
        // Below: only the stage itself.
    } else if let Some(by_hash) = DYNAMIC_STAGES_BY_HASH.get() {
        if let Some(&existing) = by_hash.lock().unwrap().get(&full) {
            DYNAMIC_STAGES
                .get_or_init(|| Mutex::new(HashMap::new()))
                .lock()
                .unwrap()
                .insert(data, existing);
            return Some(existing);
        }
    }

    // Compute versions for the tiny-pass path, as the cache builder appends them; a stage whose kernels do not compile is
    // compiled without them.
    let tiny = match stage {
        sass2spv::ShaderStage::Fragment => nxport_metalshaderlib::tiny_kernels::fragment_kernel(&specialized),
        sass2spv::ShaderStage::Vertex => nxport_metalshaderlib::tiny_kernels::vertex_kernel(&specialized),
        _ => None,
    };
    let early = (stage == sass2spv::ShaderStage::Fragment && asks_early_tests(control))
        .then(|| super::msl_specialize::early_variant(&specialized))
        .flatten();
    let has_early = early.is_some();
    let specialized = specialized + early.as_deref().unwrap_or("");
    // A geometry stage is no function of its own: it is compiled into a mesh function at its first draw.
    let is_geometry = stage == sass2spv::ShaderStage::Geometry;
    let (specialized, lib, tiny) = match tiny.and_then(|k| {
        let text = format!("{specialized}{k}");
        let lib = compile_msl(&text, &entry)?;
        Some((text, lib, k))
    }) {
        Some((text, lib, k)) => (text, Some(lib), Some(k)),
        None if is_geometry => (specialized, None, None),
        None => {
            let lib = compile_msl(&specialized, &entry)?;
            (specialized, Some(lib), None)
        }
    };
    if let Some(lib) = lib {
        super::translated::register_dynamic_library(&entry, lib);
    }
    COMPILED.get_or_init(Default::default).lock().unwrap().insert(entry.clone());

    let cbuffers: Vec<(u32, u32)> = info
        .cbuffers
        .iter()
        .map(|c| (c.binding, c.slot.max(0) as u32))
        .collect();
    let textures: Vec<TexBinding> = info
        .textures
        .iter()
        .flat_map(|t| {
            let ty = t.texture_type.replace(", ", "+").replace(',', "+").replace(' ', "");
            TexBinding::expand(t.binding, t.cbuf_slot, t.handle_index.max(0) as u32, &ty, t.array_length.max(1) as u32)
                .collect::<Vec<_>>()
        })
        .collect();
    let images: Vec<TexBinding> = info
        .images
        .iter()
        .map(|im| {
            let ty = im.texture_type.replace(", ", "+").replace(',', "+").replace(' ', "");
            TexBinding {
                binding: im.binding,
                handle_index: im.handle_index.max(0) as u32,
                cbuf_slot: im.cbuf_slot,
                element: 0,
                count: 1,
                shadow: false,
                declared: declared_texture_type(&ty),
                ty,
            }
        })
        .collect();
    let sbuffers: Vec<(u32, u32, u32, u32)> = info
        .sbuffers
        .iter()
        .map(|sb| {
            (
                sb.binding,
                sb.slot.max(0) as u32,
                sb.cb_slot.max(0) as u32,
                sb.cb_offset.max(0) as u32,
            )
        })
        .collect();

    let p = regex::Regex::new(r"const device _\w+& \w+ \[\[buffer\((\d+)\)\]\]").unwrap();
    let mut sb_readonly: Vec<u32> = p
        .captures_iter(&specialized)
        .map(|c| c[1].parse().unwrap())
        .collect();
    sb_readonly.sort_unstable();

    let cbuf_limits = super::msl_specialize::uses_cbuf_limits(&specialized);
    let flat_inputs = nxport_metalshaderlib::flat_inputs::has_flat_inputs(&specialized);
    let cbuf_extent: Vec<(u32, u32)> = super::msl_specialize::cbuf_extents(&specialized)
        .into_iter()
        .map(|(b, sz)| (b, sz as u32))
        .collect();

    let stage_kind = match stage {
        sass2spv::ShaderStage::Vertex => StageKind::Vertex,
        sass2spv::ShaderStage::Geometry => StageKind::Geometry,
        sass2spv::ShaderStage::Fragment => StageKind::Fragment,
        sass2spv::ShaderStage::Compute => StageKind::Compute,
        _ => StageKind::Other,
    };

    let mut cached = CachedStage {
        kind: stage_kind,
        entry,
        code_end: total,
        attrs,
        colors,
        varyings,
        cbuffers,
        cbuf_extent,
        textures,
        images,
        sbuffers,
        sb_readonly,
        cbuf_limits,
        border_code: specialized.contains("nx_border_fc"),
        logic_code: specialized.contains("logic_op_fc"),
        flat_inputs,
        texture_heap: specialized.contains("nx_heaps["),
        tiny_samplers: tiny.as_deref().is_some_and(nxport_metalshaderlib::tiny_kernels::kernels_bind_samplers),
        tiny_kernel: tiny.is_some(),
        tiny_implicit: tiny.as_deref().and_then(nxport_metalshaderlib::tiny_kernels::implicit_tag).map(|l| {
            l.split(',').filter_map(|b| b.parse().ok()).collect()
        }),
        tiny_clears: tiny.as_deref().is_some_and(nxport_metalshaderlib::tiny_kernels::applies_clears),
        batch_cbufs: None,
        args: None,
        early: None,
        tests_early: false,
        local_size: compute_fields.map_or([1, 1, 1], |c| [c[0].max(1) as u32, c[1].max(1) as u32, c[2].max(1) as u32]),
        fs_effects: OnceLock::new(),
    };
    if has_early {
        cached.add_early();
    }
    let cached: &'static CachedStage = Box::leak(Box::new(cached));

    if cached.kind == StageKind::Fragment {
        cached.fs_effects.get_or_init(|| fragment_effects(data));
    }
    if variant {
        return Some(&*cached);
    }
    if code_slice.len() >= WEAK_LEN && !is_geometry {
        save_runtime_stage(fnv1a64(&code_slice[..WEAK_LEN]), full, cached, &specialized);
    }

    let static_ref: &'static CachedStage = &*cached;
    DYNAMIC_STAGES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(data, static_ref);
    DYNAMIC_STAGES_BY_HASH
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(full, static_ref);
    println!(
        "[dynamic-shader] Registered dynamic {} stage 0x{:x} -> {}",
        stage_kind_str(stage_kind),
        data,
        static_ref.entry
    );
    Some(static_ref)
}

/// Whether a fragment stage does more than write colors, from its shader program header (0x30 past the stage data's
/// preamble; bit layout as Ryujinx ShaderHeader.cs): common word 0 bit 15 KillsPixels, bit 16 DoesGlobalStore, bit 26
/// DoesLoadOrStore; PS word 19 bit 0 OmapSampleMask, bit 1 OmapDepth.
unsafe fn fragment_effects(data: u64) -> bool {
    let sph = (data + 0x30) as *const u32;
    let (w0, omap) = (*sph, *sph.add(19));
    w0 & (1 << 15 | 1 << 16 | 1 << 26) != 0 || omap & 3 != 0
}

/// MTLTextureType raw value of a shader texture declaration ("Texture2D+Array", "TextureCube", ...).
pub fn declared_texture_type(ty: &str) -> usize {
    // MTLTextureType: 1D 0, 1DArray 1, 2D 2, 2DArray 3, 2DMultisample 4, Cube 5, CubeArray 6, 3D 7, 2DMultisampleArray 8.
    let norm = ty.replace(", ", "+").replace(',', "+").replace(' ', "");
    let base = norm.split('+').next().unwrap_or("Texture2D");
    let array = norm.contains("Array");
    let ms = norm.contains("Multisample");
    match (base, array, ms) {
        ("TextureBuffer", ..) => 9,
        ("Texture1D", false, _) => 0,
        ("Texture1D", true, _) => 1,
        ("Texture3D", ..) => 7,
        ("TextureCube", false, _) => 5,
        ("TextureCube", true, _) => 6,
        (_, false, true) => 4,
        (_, true, true) => 8,
        (_, true, false) => 3,
        _ => 2,
    }
}
