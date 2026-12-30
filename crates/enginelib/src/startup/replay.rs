// Runs without a game: frame captures replayed, and the synthetic ones recorded.

use super::*;

/// Runs the frame capture in `dir` (capture::replay) on the backend `opts` names (Metal or Vulkan), headless, with the
/// settings from `layers`. Once per process: it maps the capture's memory at its addresses and installs its frontend
/// state.
pub fn replay_capture(
    dir: &std::path::Path,
    opts: &capture::replay::Options,
    layers: Vec<settings::SettingsPatch>,
) -> Result<capture::replay::Report, String> {
    let vulkan = match opts.backend.as_str() {
        #[cfg(nx_native)]
        "" | "metal" => false,
        #[cfg(not(nx_native))]
        "" => true,
        "vulkan" => true,
        b => return Err(format!("no backend {b} here (vulkan{})", if cfg!(nx_native) { ", metal" } else { "" })),
    };
    capture::replay::map_early(dir)?;
    if vulkan {
        gpu::install(&vulkan::VULKAN);
    } else {
        #[cfg(nx_native)]
        gpu::install(&metal::backend::METAL);
    }
    let mut s = resolve_settings(layers);
    s.display.headless = true;
    s.graphics.early_fence = false;
    s.graphics.report_guard = settings::ReportGuard::Off;
    // No game code runs to read GPU output, and nothing would open a held page: the replay's own reads of guest
    // memory fault (SIGBUS in memmove).
    s.graphics.rt_guard = false;
    s.graphics.async_pipelines = false;
    s.graphics.precompile_pipelines = false;
    s.graphics.record_pipelines = false;
    s.files.no_miss_dump = true;
    let s = settings::install(s);
    if vulkan {
        vulkan::init(s.debug.validate)?;
        let r = capture::replay::run(dir, opts);
        let (record, wait, gpu, flushes) = vulkan::timing();
        println!("[gpu-replay] vulkan: recording {record:.1} ms, GPU wait {wait:.1} ms, GPU {gpu:.1} ms (all passes), {flushes} overlap flushes");
        return r;
    }
    #[cfg(nx_native)]
    {
        if s.debug.validate {
            std::env::set_var("MTL_SHADER_VALIDATION", "1");
            std::env::set_var("MTL_SHADER_VALIDATION_REPORT_TO_STDERR", "1");
        }
        let device = objc2_metal::MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        metal::init(device, None);
    }
    capture::replay::run(dir, opts)
}

/// Records synthetic capture scenario `name` (capture::scenarios) and writes it to `dir`. Once per process.
pub fn write_scenario(name: &str, dir: &std::path::Path) -> Result<(), String> {
    gpu::install(&gpu::null::NULL);
    let mut s = settings::Settings::default();
    s.display.headless = true;
    settings::install(s);
    capture::scenarios::write(name, dir)
}
