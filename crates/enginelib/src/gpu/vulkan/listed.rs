// Pipeline list entries (gpu::pipeline_list; the format: crates/pipelines) for this backend: each new pipeline is
// recorded as an entry, and from the first draw the listed entries' pipelines are made on worker threads. An entry is
// turned into the same stage translations and pipeline description a draw with its state makes (draw.rs's state
// functions, target_format as exec.rs resolves targets); entries whose stages this game has not shown yet (no code in
// the stage cache) are skipped.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use ash::vk;
use nxport_pipelines::Entry;
use sass2spv::accessor::GraphicsState;

use super::device::Dev;
use super::exec::{desc_streams, fragment_graphics_state, vertex_graphics_state, vertex_streams};
use super::shader::{self, Stage};
use super::{format, pipelines, stage_cache, state, texture};

/// The shader cache name of a stage.
pub fn name(full: u64) -> String {
    format!("s_{full:016x}")
}

pub fn full_of(name: &str) -> Option<u64> {
    u64::from_str_radix(name.strip_prefix("s_")?, 16).ok()
}

pub fn mtl_pixel_format_to_nvn(pf: u64) -> u32 {
    match pf {
        10 => 1,
        12 => 2,
        13 => 3,
        14 => 4,
        25 => 5,
        20 => 6,
        22 => 7,
        23 => 8,
        24 => 9,
        55 => 10,
        53 => 11,
        54 => 12,
        30 => 13,
        32 => 14,
        33 => 15,
        34 => 16,
        65 => 17,
        60 => 18,
        62 => 19,
        63 => 20,
        64 => 21,
        105 => 22,
        103 => 23,
        104 => 24,
        70 => 37,
        72 => 38,
        73 => 39,
        74 => 40,
        115 => 41,
        110 => 42,
        112 => 43,
        113 => 44,
        114 => 45,
        127 => 46,
        125 => 47,
        126 => 48,
        253 => 49,
        250 => 50,
        252 => 52,
        251 => 53,
        255 => 54,
        71 => 56,
        80 => 37,
        81 => 56,
        42 => 57,
        43 => 59,
        40 => 60,
        90 => 61,
        91 => 62,
        92 => 63,
        93 => 64,
        _ => 0,
    }
}

pub fn ensure_nvn(mut e: Entry) -> Entry {
    if e.nvn.is_none() {
        let mut colors = [(0, 0); 8];
        for (i, &pf) in e.color_pfs.iter().enumerate() {
            colors[i] = (mtl_pixel_format_to_nvn(pf), 0);
        }
        let depth = (mtl_pixel_format_to_nvn(e.depth_pf), 0);
        e.nvn = Some(nxport_pipelines::Nvn {
            colors,
            depth,
            samples: 1,
            mode: 4, // TRIANGLES
            restart: false,
            polygon: 0,
            depth_stencil: state::default_depth_stencil(),
            multisample: 0,
            depth_clamp: false,
        });
    }
    e
}


/// The format a target of NVN format `tex` viewed as `view` (0: its own) renders in, and the NVN format its fragment
/// outputs follow (as exec.rs's target and bc_proxy resolve targets).
pub unsafe fn target_format(dev: &Dev, tex: u32, view: u32) -> Option<(vk::Format, i32)> {
    let (tex, view) = (tex as i32, view as i32);
    if tex == 0 {
        return None;
    }
    if view != 0 {
        if let (Some(i), Some(v)) = (crate::nvn::layout::format_info(tex), crate::nvn::layout::format_info(view)) {
            if i.block_w > 1 && v.block_w == 1 && v.bytes == i.bytes {
                if let Some(f) = texture::device_format(dev, view) {
                    return Some((f, view));
                }
            }
        }
    }
    let own = texture::device_format(dev, tex)?;
    let fmt = if view != 0 && format::view_compatible(tex, view) {
        texture::device_format(dev, view).filter(|f| format::aspects(*f) == format::aspects(own)).unwrap_or(own)
    } else {
        own
    };
    let rendered = if view != 0 && texture::device_format(dev, view) == Some(fmt) { view } else { tex };
    Some((fmt, rendered))
}

/// An entry's color target formats (unbound slots after the last target left out), the NVN formats they render in
/// by slot, and its depth format.
unsafe fn targets(dev: &Dev, n: &nxport_pipelines::Nvn) -> (Vec<vk::Format>, Vec<(usize, i32)>, vk::Format) {
    let mut colors = Vec::new();
    let mut rendered = Vec::new();
    for (i, &(t, v)) in n.colors.iter().enumerate() {
        match target_format(dev, t, v) {
            Some((f, r)) => {
                colors.push(f);
                rendered.push((i, r));
            }
            None => colors.push(vk::Format::UNDEFINED),
        }
    }
    while colors.last() == Some(&vk::Format::UNDEFINED) {
        colors.pop();
    }
    let depth = target_format(dev, n.depth.0, n.depth.1).map_or(vk::Format::UNDEFINED, |f| f.0);
    (colors, rendered, depth)
}

/// The vertex stage's translation state for an entry (`inputs`: the stage's input locations), with the point size of a
/// draw of points as a draw gives it (draw.rs vertex_state).
pub fn vertex_state(e: &Entry, inputs: &[u32]) -> GraphicsState {
    let mut s = vertex_graphics_state(inputs.iter().zip(&e.attr_bits).filter_map(|(&l, b)| b.map(|b| (l as usize, b))), e.depth_gl);
    let size = f32::from_bits(e.point_size);
    if e.nvn.as_ref().is_some_and(|n| n.mode == 0) && size != 1.0 {
        s.point_size = size;
    }
    s
}

/// The fragment stage's translation state for an entry and whether its discarding fragments write depth.
pub unsafe fn fragment_state(dev: &Dev, e: &Entry, prep: &shader::Prep) -> Option<(GraphicsState, bool)> {
    let e = ensure_nvn(e.clone());
    let n = e.nvn.as_ref()?;
    let (_, rendered, depth) = targets(dev, n);
    let discard = dev.discard_writes_depth && depth != vk::Format::UNDEFINED && format::aspects(depth).contains(vk::ImageAspectFlags::DEPTH);
    let mut s = fragment_graphics_state(rendered.into_iter());
    s.early_z_force = prep.tests_early(dev, n.depth_stencil);
    Some((s, discard))
}

/// The pipeline description of an entry with these stages.
pub unsafe fn desc(dev: &Dev, e: &Entry, v: &Stage, f: Option<&Stage>) -> Option<pipelines::Desc> {
    let e = ensure_nvn(e.clone());
    let n = e.nvn.as_ref()?;
    // The draw's NVN mode as recorded (0: points); entries from lists without one take triangles (ensure_nvn).
    let topology = state::topology(n.mode as i32)?;
    let restart = n.restart && matches!(topology, vk::PrimitiveTopology::LINE_STRIP | vk::PrimitiveTopology::TRIANGLE_STRIP | vk::PrimitiveTopology::TRIANGLE_FAN);
    let attribs = v.known.inputs.iter().zip(&e.attr_bits).filter_map(|(&l, b)| b.map(|b| (l, b)));
    let vl = vertex_streams(dev, attribs, &e.streams);
    let (colors, _, depth) = targets(dev, n);
    let (blend, color_state, channel_mask, depth_stencil) =
        pipelines::normalize(&e.blends, e.color_state, Some(e.channel_mask), Some(n.depth_stencil), &colors, depth);
    Some(pipelines::Desc {
        vs: v.id,
        gs: None,
        fs: f.map(|f| f.id),
        topology: topology.as_raw(),
        restart,
        streams: desc_streams(&vl),
        blend,
        color_state,
        channel_mask,
        depth_stencil,
        polygon: n.polygon,
        multisample: n.multisample,
        depth_clamp: n.depth_clamp,
        first_provokes: false,
        colors: colors.iter().map(|f| f.as_raw()).collect(),
        depth: depth.as_raw(),
        samples: super::texture::samples(dev, n.samples.max(1) as i32).as_raw(),
        upper_left: !e.y_negate,
        gl_depth: e.depth_gl,
        rasterizer_discard: false,
        sample_mask: u32::MAX,
        logic_op: if dev.logic_op { (e.color_state >> 8) & 0x1F } else { 3 },
        depth_bounds: false,
        several_viewports: false,
    })
}

/// The translation keys an entry gives its stages (Stage::id.key), for checking recorded entries.
pub unsafe fn stage_keys(dev: &Dev, e: &Entry, v: &Stage, f: Option<&Stage>) -> Option<(u64, Option<u64>)> {
    let vk_ = shader::translation_key(dev, &v.known.prep, v.known.full, &Some(vertex_state(e, &v.known.inputs)), 0, 0, None, false, &[]);
    let fk = match f {
        Some(f) => {
            let (fs, discard) = fragment_state(dev, e, &f.known.prep)?;
            let varyings = dev.link_varyings.then_some(v.outputs);
            Some(shader::translation_key(dev, &f.known.prep, f.known.full, &Some(fs), 0, shader::FRAGMENT_BINDING_BASE, varyings, discard, &[]))
        }
        None => None,
    };
    Some((vk_, fk))
}

/// The stages of an entry, translated as a draw with its state would have them (from the stage cache's code).
pub unsafe fn stages(dev: &Dev, e: &Entry) -> Option<(Stage, Option<Stage>)> {
    let get = |name: &str, state: &GraphicsState, base: u32, inputs: Option<u32>, discard: bool| -> Option<Stage> {
        let k = stage_cache::by_name(full_of(name)?)?;
        let code = stage_cache::code(k.full)?;
        shader::get(dev, &code, k.prep, Some(k.clone()), &|_| Some(state.clone()), 0, base, inputs, discard, &[]).ok()
    };
    let vk_ = stage_cache::by_name(full_of(&e.vs)?)?;
    let v = get(&e.vs, &vertex_state(e, &vk_.inputs), 0, None, false)?;
    let f = match &e.fs {
        Some(fs) => {
            let known = stage_cache::by_name(full_of(fs)?)?;
            let (state, discard) = fragment_state(dev, e, &known.prep)?;
            Some(get(fs, &state, shader::FRAGMENT_BINDING_BASE, dev.link_varyings.then_some(v.outputs), discard)?)
        }
        None => None,
    };
    Some((v, f))
}

static TARGET: OnceLock<(Arc<Dev>, vk::PipelineCache)> = OnceLock::new();

/// Hands the list to the workers (once, at the first draw).
pub fn start(dev: Arc<Dev>, cache: vk::PipelineCache) {
    if TARGET.set((dev, cache)).is_ok() {
        crate::gpu::pipeline_list::precompile(compile);
    }
}

pub fn compile(entries: Vec<Entry>) {
    let Some((dev, cache)) = TARGET.get().cloned() else { return };
    let entries: Vec<Entry> = entries.into_iter().map(ensure_nvn).collect();
    let total = entries.len();
    crate::gpu::pipeline_list::listed_queued(total);
    let queue = Arc::new(Mutex::new(entries));
    let built = Arc::new(AtomicUsize::new(0));
    let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 3).clamp(1, 4));
    let running = Arc::new(AtomicUsize::new(threads));
    let t0 = std::time::Instant::now();
    for i in 0..threads {
        let (dev, queue, built, running) = (dev.clone(), queue.clone(), built.clone(), running.clone());
        let _ = std::thread::Builder::new().name(format!("vk-pipe-compile{i}")).spawn(move || unsafe {
            loop {
                let Some(e) = queue.lock().unwrap().pop() else { break };
                // Done whichever way it ends (made, or its stages not in this game yet).
                let _done = Done;
                let Some((v, f)) = stages(&dev, &e) else { continue };
                let Some(d) = desc(&dev, &e, &v, f.as_ref()) else { continue };
                let Some(lay) = pipelines::made_layout(v.id, None, f.as_ref().map(|f| f.id)).or_else(|| {
                    let l = pipelines::layout(&dev, &v, None, f.as_ref())?;
                    Some(pipelines::put_layout(v.id, None, f.as_ref().map(|f| f.id), l))
                }) else {
                    continue;
                };
                if let Ok(p) = pipelines::create(&dev, &d, &v, None, f.as_ref(), lay.1, cache) {
                    pipelines::put(super::exec::hash_of(&d), p, lay.1);
                    built.fetch_add(1, Ordering::Relaxed);
                }
            }
            if running.fetch_sub(1, Ordering::AcqRel) == 1 {
                println!(
                    "[vulkan] pipeline list: made {} of {total} entries' pipelines in {:.1} s (the others name stages not seen in this game yet)",
                    built.load(Ordering::Relaxed),
                    t0.elapsed().as_secs_f64()
                );
            }
        });
    }
}

/// Counts a listed entry done for the shader progress bar (gpu::pipeline_list) when it goes out of scope.
struct Done;

impl Drop for Done {
    fn drop(&mut self) {
        crate::gpu::pipeline_list::listed_done();
    }
}
