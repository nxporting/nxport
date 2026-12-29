// The interface between the NVN frontend (crate::nvn) and a GPU backend (crate::gpu::metal, crate::gpu::vulkan). The
// frontend records command lists and hands them over at submit; the backend executes them, signals fences by serial and
// presents. The backend also keeps guest memory coherent with the GPU's view of it, through page guards consulted by the fault handler and
// by write tracking.

pub mod history;
#[cfg(nx_native)]
pub mod metal;
pub mod frame_breakdown;
// The null backend: frame capture scenarios (which record commands without running them) and CPU-side measurements.
pub mod null;
pub mod packed_vertex;
pub mod pipeline_list;
pub mod queue_state;
#[cfg(nx_native)]
pub mod report_guard;
pub mod restart;
pub mod scale;
pub mod vulkan;


/// How wide the editor's selection outline is at thickness 1, in pixels of the picture shown.
pub const OUTLINE_WIDTH: f32 = 2.5;
static LINE_THICKNESS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// The factor on the width of every debug line and outline the editor draws.
pub fn line_thickness() -> f32 {
    f32::from_bits(LINE_THICKNESS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_line_thickness(t: f32) {
    LINE_THICKNESS.store(t.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// The selection outline's width in pixels of the picture shown.
pub fn outline_width() -> f32 {
    OUTLINE_WIDTH * line_thickness()
}
static PICTURE_WIDTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The width of the picture last shown with an outline, in pixels.
pub fn picture_width() -> Option<u32> {
    Some(PICTURE_WIDTH.load(std::sync::atomic::Ordering::Relaxed)).filter(|&w| w != 0)
}

pub fn set_picture_width(width: u32) {
    PICTURE_WIDTH.store(width, std::sync::atomic::Ordering::Relaxed);
}
#[cfg(not(nx_native))]
#[path = "report_guard_lifted.rs"]
pub mod report_guard;

use std::sync::OnceLock;

/// A guest memory access that faulted on a protected page.
#[derive(Clone, Copy, Debug)]
pub struct Fault {
    pub addr: usize,
    pub pc: usize,
    pub lr: usize,
    pub fp: usize,
    pub write: bool,
    /// The faulting thread's machine context (Darwin arm64 mcontext), 0 when there is none to resume through.
    pub ctx: usize,
}

/// One stage of a program as the guest gave it (nvnProgramSetShaders): its code and its compiler control section.
#[derive(Clone, Copy, Debug)]
pub struct ShaderStage {
    pub data: u64,
    pub control: u64,
}

/// How many bytes from a stage's start translation may need: the code (its size is not passed through NVN, so at least
/// 64 KiB) and the constant bank the control section places after it (offset +0x700, size +0x6fc), which holds the
/// jump tables of indirect branches. Large stages put that bank past 64 KiB.
///
/// # Safety
/// `control` is 0 or points at a readable control section.
pub unsafe fn stage_extent(control: u64) -> usize {
    const MIN: usize = 0x10000;
    if control < 0x1_0000_0000 || *(control as *const u32) != 0x9876_1234 || *((control + 0x20) as *const u32) < 0x708 {
        return MIN;
    }
    let off = *((control + 0x700) as *const u32) as usize;
    let size = *((control + 0x6fc) as *const u32) as usize;
    if off == 0 || off > 0x10_0000 {
        return MIN;
    }
    (off + size.min(0x10000)).max(MIN)
}

/// One level / layer of a texture in the guest's texel encoding (its NVN format), rows tightly packed.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Texels {
    pub width: u32,
    pub height: u32,
    pub format: i32,
    pub data: Vec<u8>,
}

/// A texture level / layer whose contents only the backend holds: GPU work wrote it and guest memory does not have it.
pub struct GpuOnlyTexture {
    pub storage: usize,
    pub params: crate::nvn::layout::TextureParams,
    pub level: u32,
    pub layer: u32,
    pub texels: Texels,
    /// Frame it was last rendered in (0: unknown); of textures sharing memory, the latest one is what memory holds.
    pub last_written: u64,
}

pub trait Backend: Send + Sync {
    /// Whether it draws render targets above the game's resolution (gpu::scale, Graphics > Resolution).
    fn scales_render_targets(&self) -> bool {
        false
    }
    /// The stages of program object `program` (its guest address) changed.
    fn set_program(&self, program: usize, stages: &[ShaderStage]);
    /// Executes recorded command lists (nvnQueueSubmitCommands) in order.
    fn submit(&self, lists: &[u64]);
    /// Shows a window texture (the guest address of its NVN texture object), cropped to `crop` (x, y, w, h; 0 = whole).
    fn present(&self, texture: usize, crop: [i32; 4]);
    /// Serial of the newest submitted GPU work. Fences record it when they are placed.
    fn submitted_serial(&self) -> u64;
    /// Waits until all work up to `serial` has completed; false on timeout. A timeout of 0 polls.
    fn wait_serial(&self, serial: u64, timeout_ns: u64) -> bool;
    /// The guest's fence wait (nvnSyncWait). May return before `wait_serial` would, when the backend overlaps frames
    /// and keeps guest memory coherent by other means.
    fn wait_fence(&self, serial: u64, timeout_ns: u64) -> bool;
    /// Frames presented so far.
    fn presented_frames(&self) -> u64;
    /// Whether an early-fence guard holds `page` read-only now.
    fn early_fence_holds(&self, _page: usize) -> bool {
        false
    }
    /// Reprotects backing for discrete textures when a held page is reopened.
    fn disc_reprotect(&self, _addr: usize, _len: usize) {}

    /// A fault on a page the backend protects for GPU coherence, consulted before write tracking. True if handled:
    /// the access is retried.
    fn access_fault(&self, _f: &Fault) -> bool {
        false
    }
    /// Diagnostic traps, consulted after write tracking.
    fn late_access_fault(&self, _f: &Fault) -> bool {
        false
    }
    /// Which of the backend's page guards know `addr` (crash reports).
    fn describe_page(&self, _addr: usize) -> String {
        String::new()
    }
    /// Write tracking changed the protection of these pages; guards that need them unreadable reapply theirs.
    fn pages_reprotected(&self, _addr: usize, _len: usize) {}
    /// The engine is about to write guest memory itself (file reads, HLE output).
    fn before_host_write(&self, _addr: usize, _len: usize) {}
    /// GPU work will write this range: guards that hold it must let go.
    fn release_for_gpu(&self, _addr: usize, _len: usize) {}
    /// The game invalidated a CPU-cached mapping (nvnMemoryPoolInvalidateMappedRange / nvnBufferInvalidateMappedRange)
    /// to read GPU results from it: GPU work still writing the range must finish first.
    fn invalidate_mapped_range(&self, _addr: usize, _len: usize) {}

    /// Level `level`, layer `layer` of the texture a recorded reference names (`texture` with its snapshot generation
    /// `gen`, as RtRef / TexRef hold them), after all submitted work has completed. None when the backend cannot read
    /// that texture or format back.
    fn read_texture(&self, _texture: usize, _gen: u32, _level: u32, _layer: u32) -> Option<Texels> {
        None
    }
    /// Every texture level / layer whose contents only the backend holds, after all submitted work has completed. A
    /// frame capture writes them into its copy of guest memory, where the Switch's GPU would have left them. Returns
    /// how many it skipped (formats or kinds it cannot read back).
    fn gpu_only_textures(&self, _f: &mut dyn FnMut(GpuOnlyTexture)) -> usize {
        0
    }
    /// Looks for the object drawn at a place of the game's picture (x right, y down, from 0 to 1), of those the recorded
    /// commands name (Cmd::Object); false if the backend cannot.
    /// `named_from`: the frame naming began; lists recorded before it (the game reuses lists) name no objects, so a frame
    /// that draws from one is not looked at.
    fn pick_object(&self, _at: [f32; 2], _named_from: u64) -> bool {
        false
    }
    /// What `pick_object` found, once it has: the object, or 0, the depth left at the place (0 to 1, as stored), and the
    /// uniform buffers that draw bound.
    fn picked_object(&self) -> Option<(u64, f32, Vec<u64>)> {
        None
    }
    /// Where the texture of the view of the world's depth target lies (its storage), and that view's viewport (x, y,
    /// width, height), as the game names them: what is picked and outlined is tested against that target's depth, in that
    /// viewport (other views drawn into the same target, such as a smaller one every few frames, are not the picture's).
    fn main_depth(&self, _storage: u64, _viewport: Option<(i32, i32, i32, i32)>) {}
    /// Outlines what the recorded commands name as `objects` (Cmd::Object) where it is seen, of those draws only the ones
    /// that bind a uniform buffer at one of `blocks` if any are given (one copy of a model drawn many times at once);
    /// none: no outline. False if the backend cannot.
    fn outline_objects(&self, _objects: Vec<u64>, _blocks: Vec<u64>, _color: [f32; 4]) -> bool {
        false
    }
    /// The GPU's own time for the last completed submit, in ns, where the backend measures it.
    fn last_submit_gpu_ns(&self) -> Option<u64> {
        None
    }
    /// Turns per-pass GPU timing of whole submits on or off; returns the last profiled submit's passes (GPU ns,
    /// description), for backends that measure it.
    fn profile_passes(&self, _on: bool) -> Option<Vec<(u64, String)>> {
        None
    }
    /// CPU time of the last submit, in ns: recording it, then waiting for the GPU (backends that measure it).
    fn last_submit_cpu_ns(&self) -> Option<(u64, u64)> {
        None
    }
}

static BACKEND: OnceLock<&'static dyn Backend> = OnceLock::new();

/// Installs the backend; called once, before the guest starts (it may submit before the backend has a device or
/// window, and the backend must then queue or drop that work itself).
pub fn install(b: &'static dyn Backend) {
    if BACKEND.set(b).is_err() {
        panic!("GPU backend installed twice");
    }
}

/// The backend, if one is installed yet.
pub fn try_backend() -> Option<&'static dyn Backend> {
    BACKEND.get().copied()
}

/// The backend, installed before any guest code runs.
pub fn backend() -> &'static dyn Backend {
    *BACKEND
        .get()
        .expect("GPU backend used before it was installed")
}

/// Graphics > Anisotropic filtering as set now (the setting at start; the menu changes it while the game runs).
static ANISOTROPY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The anisotropic filtering setting in samples (1: the game's own).
pub fn anisotropy() -> u32 {
    match ANISOTROPY.load(std::sync::atomic::Ordering::Relaxed) {
        0 => crate::settings::get().graphics.anisotropy.clamp(1, 16),
        n => n,
    }
}

/// Sets the anisotropic filtering setting; samplers made from then on use it.
pub fn set_anisotropy(samples: u32) {
    ANISOTROPY.store(samples.clamp(1, 16), std::sync::atomic::Ordering::Relaxed);
}

/// The anisotropy a sampler draws with, in whole samples (1-16, as the hardware takes them): the game's own, raised to
/// the setting for samplers that filter linearly within mip levels and have several to choose from (minification
/// linear, between levels nearest or linear, as Ryujinx forces it; magnification linear; a LOD range of at least half a
/// level): the samplers of mip-mapped surfaces, which are the ones seen at an angle. Others keep the game's: nearest or
/// unmipmapped sampling (HUD, lookup tables), samplers clamped to one level (BotW reads its bloom and blur chains that
/// way) and depth compares (shadows). `plain`: the draw keeps the game's whatever the sampler: textures with one mip
/// level (BotW reads its render targets with samplers allowing a whole chain; widened, they put stepped light outlines
/// along edges) and blended draws (particles, effects, decals: their quads' square edges show). These are Savage
/// Wind's findings in BotW (MIT, runtime/nvn/vulkan/textures.c). Backends substitute it into the description before
/// looking a sampler up, so a change makes new samplers.
pub fn sampler_anisotropy(d: &crate::nvn::api::SamplerDesc, plain: bool) -> f32 {
    /// NVN_MIN_FILTER_LINEAR_MIPMAP_NEAREST / _LINEAR_MIPMAP_LINEAR.
    const LINEAR_MIPMAP_NEAREST: i32 = 3;
    const LINEAR_MIPMAP_LINEAR: i32 = 5;
    let game = d.max_anisotropy.round().clamp(1.0, 16.0);
    let mipmapped = matches!(d.min_filter, LINEAR_MIPMAP_NEAREST | LINEAR_MIPMAP_LINEAR) && d.lod_max - d.lod_min >= 0.5;
    if plain || !mipmapped || d.mag_filter == 0 || d.compare_mode != 0 {
        return game;
    }
    game.max(anisotropy() as f32)
}

/// A page guard gave up waiting (2 s) for the GPU work it holds a page for, and the access goes on without it: a stuck
/// GPU or a completion that never arrived, so it is logged. Signal-safe (a stack buffer and write(2)): guards wait in
/// the fault handler.
/// `serial`: the command buffer waited for, 0 when the guard does not know it.
pub(crate) fn note_guard_timeout(guard: &[u8], addr: usize, serial: u64) {
    struct Buf {
        b: [u8; 192],
        n: usize,
    }
    impl Buf {
        fn put(&mut self, s: &[u8]) {
            for &c in s {
                if self.n < self.b.len() {
                    self.b[self.n] = c;
                    self.n += 1;
                }
            }
        }
        fn hex(&mut self, v: u64) {
            self.put(b"0x");
            let mut started = false;
            for i in (0..16).rev() {
                let d = ((v >> (i * 4)) & 0xF) as u8;
                if d != 0 || started || i == 0 {
                    started = true;
                    self.put(&[if d < 10 { b'0' + d } else { b'a' + d - 10 }]);
                }
            }
        }
    }
    let mut b = Buf { b: [0; 192], n: 0 };
    b.put(b"[!] ");
    b.put(guard);
    b.put(b": waited 2 s for GPU work");
    if serial != 0 {
        b.put(b" (command buffer ");
        b.hex(serial);
        b.put(b")");
    }
    b.put(b" on ");
    b.hex(addr as u64);
    b.put(b"; the access goes on without it\n");
    unsafe { libc::write(2, b.b.as_ptr() as *const libc::c_void, b.n as _) };
}
