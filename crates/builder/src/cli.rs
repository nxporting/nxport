// The builder's commands (`nxport-builder <command>`): shader caches, app bundles, lifted code and frame-dump
// conversion, one step at a time, for development and the release workflow.

use nxport_builderlib::{extract_shaders, ppm2png, tiny_kernels, vulkan_precompile};
// App bundles, signed images and Metal shader caches are built on macOS hosts.
#[cfg(target_os = "macos")]
use nxport_builderlib::{msl_specialize, pack};
// The shader cache build translates on Windows too (its Metal compile needs Apple's compiler).
#[cfg(any(target_os = "macos", windows))]
use nxport_builderlib::{shader_cache_build, translation};
#[cfg(any(target_os = "macos", windows))]
use nxport_builderlib::{ipa, macho};

use std::path::PathBuf;

use clap::Subcommand;

#[derive(Subcommand)]
pub enum Command {
    #[cfg(target_os = "macos")]
    /// Package a macOS .app with a game dump, its mods and its shader cache
    Pack(PackArgs),
    /// Shader stages and caches
    #[command(subcommand)]
    Shaders(Shaders),
    /// Build the engine for iOS from this checkout, without Apple's tools (needs LLVM and the Rust target)
    #[cfg(windows)]
    IosEngine,
    /// Build the engine for macOS from this checkout, without Apple's tools (needs LLVM and the Rust target)
    #[cfg(windows)]
    MacosEngine,
    #[cfg(any(target_os = "macos", windows))]
    /// Build an iOS app (.ipa) for a game dump
    Ipa {
        /// Game dump (ExeFS/ and RomFS/)
        #[arg(long)]
        dump: PathBuf,
        /// Mods (Ryujinx layout) to put into the app
        #[arg(long)]
        mods: Option<PathBuf>,
        /// The iOS shader cache (shaders build-ios); without it the app translates shaders as the game loads them
        #[arg(long)]
        cache: Option<PathBuf>,
        /// The settings the app starts with (a preset file)
        #[arg(long)]
        settings: Option<PathBuf>,
        /// Where the .ipa goes
        #[arg(long, short, default_value = "target")]
        out: PathBuf,
        /// Put the game files into the app (large) instead of the app's Documents/Game
        #[arg(long)]
        bundle_game: bool,
        /// Request no entitlements (for signing setups that refuse them)
        #[arg(long)]
        no_entitlements: bool,
        /// Bundle identifier (default: com.nxport.<game> for games with a profile, else com.nxport.t<program id>)
        #[arg(long)]
        bundle_id: Option<String>,
    },
    #[cfg(any(target_os = "macos", windows))]
    /// The signed guest code image an iOS app runs: the game's code patched as the app patches it at startup
    GuestImage {
        /// Game dump (ExeFS/ and RomFS/)
        #[arg(long)]
        dump: PathBuf,
        /// Mods (Ryujinx layout); none without it
        #[arg(long)]
        mods: Option<PathBuf>,
        /// The app's settings (a preset file)
        #[arg(long)]
        settings: Option<PathBuf>,
        /// The dylib to write
        #[arg(long, short)]
        out: PathBuf,
        /// A macOS dylib (to test the image on the Mac) instead of the iOS framework binary
        #[arg(long)]
        macos: bool,
    },
    #[cfg(any(target_os = "macos", windows))]
    /// Run a frame capture (nxport --capture-frame) on a GPU backend and check it against its references, pass by
    /// pass; --record writes the references
    GpuReplay {
        /// The capture directory
        capture: PathBuf,
        /// Record the references instead of checking against them
        #[arg(long)]
        record: bool,
        /// Check every pass instead of stopping at the first that differs
        #[arg(long)]
        all: bool,
        /// Where diff images go (default: the capture's diff/)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Where the references are (default: the capture's ref/)
        #[arg(long)]
        refs: Option<PathBuf>,
        /// Also write every target read back as a PNG (to --out)
        #[arg(long)]
        images: bool,
        /// The backend: metal or vulkan (default: metal where there is Metal, else vulkan)
        #[arg(long, default_value = "")]
        backend: String,
        /// Print the commands of these passes
        #[arg(long, value_delimiter = ',')]
        trace_pass: Vec<usize>,
        /// PASS:K: run pass PASS only up to its K-th draw and stop (bisecting where two backends part)
        #[arg(long, value_parser = parse_cut)]
        cut_draw: Option<(usize, u32)>,
        /// Then run the whole frame N more times as one submit and report the time per run (steady state)
        #[arg(long, default_value_t = 0)]
        repeat: usize,
        /// Print each pass's GPU time, slowest first (backends that measure it)
        #[arg(long)]
        profile: bool,
        /// List the capture's GPU-only textures (storage, description, subresource, content hash) and exit
        #[arg(long)]
        list_textures: bool,
        /// Engine options (as nxport takes them, e.g. --shader-cache=DIR), after --
        #[arg(last = true)]
        engine: Vec<String>,
    },
    #[cfg(any(target_os = "macos", windows))]
    /// Write a synthetic frame capture (short NVN sequences with hand-encoded shaders) for gpu-replay
    GpuScenario {
        /// Scenario name (or "list")
        name: String,
        /// The capture directory to write
        out: Option<PathBuf>,
    },
    /// Convert a frame dump (PPM) to PNG
    Ppm2png {
        input: PathBuf,
        output: PathBuf,
        /// Downscale factor
        #[arg(default_value_t = 1)]
        downscale: usize,
    },
    /// Lift a module (NSO) to C for hosts without the native runtime
    Lift {
        /// The module (e.g. ExeFS/main)
        nso: PathBuf,
        /// Output directory for the C files
        #[arg(long, short)]
        out: PathBuf,
        /// Name prefix of the generated files and tables
        #[arg(long, default_value = "main")]
        name: String,
        /// Guest address the module is loaded at (hex)
        #[arg(long, default_value = "7000100000", value_parser = parse_hex)]
        base: u64,
    },
    /// Lift a game to C as the runtime loads and patches it (every module), for hosts without the native runtime
    LiftGame {
        /// Game dump (ExeFS/ and RomFS/)
        dump: PathBuf,
        /// Output directory for the C files
        #[arg(long, short)]
        out: PathBuf,
        /// Mods directory (one folder per mod) to load and lift with the game
        #[arg(long)]
        mods: Option<PathBuf>,
        /// With plugin mods: the image a run of a first lift dumped (nxport --aot-dump), whose code holds their patches
        #[arg(long)]
        patched_image: Option<PathBuf>,
    },
    /// Write the game's code as lift-game would lift it without mods, for lift-overlay (base_code.bin beside the library)
    #[cfg(windows)]
    BaseCode {
        /// Game dump (ExeFS/ and RomFS/)
        dump: PathBuf,
        /// The file to write
        #[arg(long, short)]
        out: PathBuf,
    },
    /// Lift only what mods change against a guest library of the game without them
    #[cfg(windows)]
    LiftOverlay {
        /// Game dump (ExeFS/ and RomFS/)
        dump: PathBuf,
        /// The base guest library (its base_code.bin beside it)
        #[arg(long)]
        base: PathBuf,
        /// Output directory for the C files
        #[arg(long, short)]
        out: PathBuf,
        /// Mods directory
        #[arg(long)]
        mods: PathBuf,
        /// The image a run with a first overlay dumped (nxport --aot-dump)
        #[arg(long)]
        patched_image: Option<PathBuf>,
    },
    /// Compile lifted C (lift / lift-game) into the guest library
    CompileGuest {
        /// The directory of the C files
        c_dir: PathBuf,
        /// The library to write (e.g. guest.dll)
        #[arg(long, short)]
        out: PathBuf,
        /// The C compiler command (clang, or "zig cc")
        #[arg(long, default_value = "clang")]
        cc: String,
        /// Files compiled at once (default: the CPU count)
        #[arg(short)]
        j: Option<usize>,
        /// An LLVM profile to optimise by (made by llvm-profdata merge of this compiler's LLVM or older)
        #[arg(long)]
        profile: Option<PathBuf>,
    },
}

fn parse_cut(s: &str) -> Result<(usize, u32), String> {
    let (p, k) = s.split_once(':').ok_or("PASS:K")?;
    Ok((p.parse().map_err(|_| "PASS:K")?, k.parse().map_err(|_| "PASS:K")?))
}

fn parse_hex(s: &str) -> Result<u64, String> {
    u64::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|e| e.to_string())
}

#[derive(clap::Args)]
pub struct PackArgs {
    /// Game dump (ExeFS/ and RomFS/)
    #[arg(short, long)]
    dump: PathBuf,
    /// Mods directory
    #[arg(short, long)]
    mods: Option<PathBuf>,
    /// Shader cache directory
    #[arg(short, long, default_value = "target/shader_cache")]
    cache: PathBuf,
    /// The .app to write (default: target/<game title>.app)
    #[arg(short, long)]
    out: Option<PathBuf>,
    /// Settings the app starts with (a preset file)
    #[arg(long)]
    settings: Option<PathBuf>,
    /// Link the game files instead of copying them
    #[arg(long)]
    symlink: bool,
    /// Leave the game files out: the app's settings name the dump, which must stay where it is
    #[arg(long)]
    no_game: bool,
}

#[derive(Subcommand)]
pub enum Shaders {
    /// Extract every shader stage embedded in a RomFS
    Extract {
        /// The game's RomFS directory
        #[arg(long)]
        romfs: PathBuf,
        /// Output directory
        #[arg(long, default_value = "shader_dump_romfs")]
        out: PathBuf,
        /// RomFS directories to scan (default: the game profile's, else all of RomFS)
        #[arg(long, value_delimiter = ',')]
        dirs: Vec<String>,
        /// Also write each stage's control section by weak hash here (for builds of runtime dumps without them)
        #[arg(long)]
        ctrl_out: Option<PathBuf>,
    },
    #[cfg(any(target_os = "macos", windows))]
    /// Pack a translate-only build's MSL (build --msl-out) as the cache's source: <out>/source.pack and source/index.txt
    PackSource {
        /// The --msl-out folder (index.txt and <entry>.metal)
        msl: PathBuf,
        /// A pipeline list: only the stages it uses go in
        #[arg(long)]
        list: Option<PathBuf>,
        /// The shader cache folder to write into
        #[arg(long, short)]
        out: PathBuf,
    },
    #[cfg(any(target_os = "macos", windows))]
    /// Build the Metal shader cache from stage dumps (incremental: stages translated before are reused)
    Build {
        /// Stage dump directories (*.code)
        #[arg(required_unless_present = "index_only")]
        dumps: Vec<PathBuf>,
        /// Output cache directory
        #[arg(long, short)]
        out: PathBuf,
        /// Shared control sections by weak hash (the engine's --dump-ctrl), for stages without a .ctrl file
        #[arg(long)]
        ctrl_dir: Option<PathBuf>,
        /// Only write each stage's specialized MSL there (s_<hash>.metal) and stop
        #[arg(long)]
        msl_out: Option<PathBuf>,
        /// Only rewrite the index from the last build's state (constant-buffer extents recomputed from the kept MSL)
        #[arg(long)]
        index_only: bool,
        /// Parallel jobs (default: a third of the cores)
        #[arg(short)]
        j: Option<usize>,
        #[command(flatten)]
        translation: translation::Translation,
    },
    #[cfg(target_os = "macos")]
    /// Compile a macOS cache's specialized MSL for iOS 16+
    BuildIos {
        /// The macOS cache (its work/ directory holds the MSL)
        cache: PathBuf,
        /// Output directory
        out: PathBuf,
        /// For the simulator
        #[arg(long)]
        sim: bool,
        /// Parallel jobs
        #[arg(short, default_value_t = 6)]
        j: usize,
        /// Keep the stages' argument-buffer variants (for an app run with --arg-buffers)
        #[arg(long)]
        arg_variants: bool,
    },
    #[cfg(target_os = "macos")]
    /// Specialize one translated MSL file for Metal
    Specialize {
        input: PathBuf,
        output: PathBuf,
        /// Print the index metadata as one JSON line instead of a summary
        #[arg(long)]
        meta: bool,
        #[command(flatten)]
        translation: translation::Translation,
    },
    /// Append the tiny-pass compute kernels to specialized stages
    TinyKernels {
        /// Output directory
        out: PathBuf,
        /// Specialized stages (.metal)
        #[arg(required = true)]
        stages: Vec<PathBuf>,
    },
    /// Precompile Vulkan shaders and pipeline cache offline from a game dump or stage dumps
    PrecompileVulkan {
        /// Game dump directory containing RomFS and ExeFS
        #[arg(long, short)]
        dump: PathBuf,
        /// Explicit RomFS directory if not `<dump_dir>/RomFS`
        #[arg(long)]
        romfs: Option<PathBuf>,
        /// Optional directory of pre-extracted stages (*.code)
        #[arg(long)]
        stages: Option<PathBuf>,
        /// Explicit pipeline list file (e.g. 0100f2c0115b6000.txt)
        #[arg(long)]
        pipeline_list: Option<PathBuf>,
        /// Disable automatic download of shared pipeline list from GitHub
        #[arg(long)]
        no_download: bool,
        /// Output cache directory (default: engine's vulkan_stages cache dir)
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// Parallel worker jobs (default: CPU cores)
        #[arg(short)]
        j: Option<usize>,
    },
}

pub fn run(command: Command) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        #[cfg(target_os = "macos")]
        Command::Pack(a) => {
            let mods = a.mods.or_else(|| {
                let dump_mods = a.dump.join("mods");
                dump_mods.is_dir().then_some(dump_mods)
            });
            pack::pack_app(&pack::PackOptions {
                dump_dir: &a.dump,
                mods_dir: mods.as_deref().filter(|p| p.is_dir()),
                shader_cache_dir: a.cache.is_dir().then_some(a.cache.as_path()),
                out_app: a.out.as_deref(),
                settings: a.settings.as_deref(),
                symlink_assets: a.symlink,
                bundle_game: !a.no_game,
            })?;
        }
        Command::Shaders(Shaders::Extract { romfs, out, dirs, ctrl_out }) => {
            let dirs = if dirs.is_empty() { extract_shaders::default_dirs(&romfs) } else { dirs };
            let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
            extract_shaders::extract_all(&romfs, &out, &dirs, ctrl_out.as_deref(), None)?;
        }
        #[cfg(any(target_os = "macos", windows))]
        Command::Shaders(Shaders::PackSource { msl, list, out }) => {
            let (n, bytes) = shader_cache_build::pack_source(&msl, list.as_deref(), &out, true)?;
            println!("[+] {n} stages packed: {} ({} KB)", out.join("source.pack").display(), bytes / 1024);
        }
        #[cfg(any(target_os = "macos", windows))]
        Command::Shaders(Shaders::Build { dumps, out, ctrl_dir, msl_out, index_only, j, translation }) => {
            translation::install(translation);
            // A third of the cores by default: the build is thousands of short tool launches.
            let jobs = j.unwrap_or_else(|| (std::thread::available_parallelism().map_or(6, |n| n.get()) / 3).max(2));
            shader_cache_build::build(&shader_cache_build::Options { dump_dirs: dumps, out_dir: out, ctrl_dir, jobs, msl_out, index_only, on_progress: None })?;
        }
        #[cfg(target_os = "macos")]
        Command::Shaders(Shaders::BuildIos { cache, out, sim, j, arg_variants }) => shader_cache_build::build_ios(&cache, &out, j, sim, arg_variants, None)?,
        #[cfg(target_os = "macos")]
        Command::Shaders(Shaders::Specialize { input, output, meta, translation }) => {
            translation::install(translation);
            let text = std::fs::read_to_string(&input)?;
            let (specialized, attrs, colors, varyings) = msl_specialize::specialize(&text);
            std::fs::write(&output, &specialized)?;
            if meta {
                println!("{}", serde_json::json!({
                    "attrs": attrs, "colors": colors, "varyings": varyings,
                    "cl": msl_specialize::uses_cbuf_limits(&specialized),
                    "cbext": shader_cache_build::cbuf_extents(&specialized),
                    "sbro": shader_cache_build::readonly_sbuffers(&specialized),
                }));
            } else {
                println!("[+] Specialized {}: attrs={:?}, colors={:?}, varyings={:?}", input.display(), attrs, colors, varyings);
            }
        }
        Command::Shaders(Shaders::TinyKernels { out, stages }) => {
            std::fs::create_dir_all(&out)?;
            let (mut f_ok, mut v_ok) = (0, 0);
            for f in &stages {
                let text = std::fs::read_to_string(f)?;
                let k = if text.contains("\nfragment ") {
                    tiny_kernels::fragment_kernel(&text).inspect(|_| f_ok += 1)
                } else if text.contains("\nvertex ") {
                    tiny_kernels::vertex_kernel(&text).inspect(|_| v_ok += 1)
                } else {
                    None
                };
                if let (Some(k), Some(name)) = (k, f.file_name()) {
                    std::fs::write(out.join(name), format!("{}\n{}", text, k))?;
                }
            }
            println!("[+] {} stages: {} fragment kernels, {} vertex kernels", stages.len(), f_ok, v_ok);
        }
        Command::Shaders(Shaders::PrecompileVulkan {
            dump,
            romfs,
            stages,
            pipeline_list,
            no_download,
            out,
            j,
        }) => {
            let options = vulkan_precompile::VulkanPrecompileOptions {
                dump_dir: dump,
                romfs_dir: romfs,
                stages_dir: stages,
                out_cache_dir: out,
                pipeline_list,
                download_shared: !no_download,
                jobs: j,
                on_progress: Some(std::sync::Arc::new(|phase, done, total| {
                    match phase {
                        vulkan_precompile::VulkanPrecompilePhase::ExtractingStages => {
                            if total > 0 {
                                eprintln!("[vulkan-precompile] RomFS extraction: {}/{}", done, total);
                            } else {
                                eprintln!("[vulkan-precompile] RomFS extraction started...");
                            }
                        }
                        vulkan_precompile::VulkanPrecompilePhase::TranslatingShaders => {
                            if done % 500 == 0 || done == total {
                                eprintln!("[vulkan-precompile] Translating shaders: {}/{}", done, total);
                            }
                        }
                        vulkan_precompile::VulkanPrecompilePhase::CompilingPipelines => {
                            if done % 500 == 0 || done == total {
                                eprintln!("[vulkan-precompile] Compiling pipelines: {}/{}", done, total);
                            }
                        }
                    }
                })),
            };
            let stats = vulkan_precompile::precompile(&options)?;
            println!("[+] Precompile complete:");
            println!("    Stages extracted: {}", stats.stages_extracted);
            println!("    Stages translated: {} ({} failed)", stats.stages_translated, stats.stages_failed);
            println!("    Pipelines compiled: {} ({} skipped)", stats.pipelines_compiled, stats.pipelines_skipped);
            println!("    Pipeline cache: {} bytes", stats.vkcache_bytes);
            println!("    Output cache directory: {}", stats.cache_dir.display());
        }
        #[cfg(windows)]
        Command::IosEngine | Command::MacosEngine => {
            use nxport_builderlib::apple_engine::{build, Os};
            let os = if matches!(command, Command::IosEngine) { Os::Ios } else { Os::MacOs };
            let toolchains = nxport_enginelib::config::support_dir().ok_or("no data directory")?.join("toolchains");
            println!("[+] {}", build(os, &toolchains, &|name| println!("  compiling {name}"))?.display());
        }
        #[cfg(any(target_os = "macos", windows))]
        Command::Ipa { dump, mods, cache, settings, out, bundle_game, no_entitlements, bundle_id } => {
            let edits = settings.as_deref().map(nxport_enginelib::settings::load_preset).transpose()?.unwrap_or_default();
            std::fs::create_dir_all(&out)?;
            let ipa = ipa::build(
                &ipa::Options {
                    dump: &dump,
                    mods: mods.as_deref(),
                    cache: cache.as_deref(),
                    out_dir: &out,
                    edits,
                    bundle_game,
                    entitlements: !no_entitlements,
                    bundle_id,
                },
                &|step| println!("[+] {step}"),
            )?;
            println!("[+] Wrote {}", ipa.display());
        }
        #[cfg(any(target_os = "macos", windows))]
        Command::GuestImage { dump, mods, settings, out, macos } => {
            let edits = settings.as_deref().map(nxport_enginelib::settings::load_preset).transpose()?.unwrap_or_default();
            let s = ipa::app_settings(&dump, mods.as_deref(), edits);
            #[cfg(target_os = "macos")]
            let img = nxport_enginelib::guest_image(s)?;
            #[cfg(windows)]
            let img = nxport_enginelib::guest_image_for_native(s)?;
            let (platform, name) = if macos {
                (macho::Platform::MacOS, "@rpath/libnxport_guest.dylib")
            } else {
                (macho::Platform::IOS, ipa::GUEST_INSTALL_NAME)
            };
            macho::write_guest_dylib(&img, &out, platform, name)?;
        }
        #[cfg(any(target_os = "macos", windows))]
        Command::GpuScenario { name, out } => match out {
            Some(out) if name != "list" => nxport_enginelib::write_scenario(&name, &out)?,
            _ => println!("{}", nxport_enginelib::capture::scenarios::NAMES.join("\n")),
        },
        #[cfg(any(target_os = "macos", windows))]
        Command::GpuReplay { capture, list_textures: true, .. } => nxport_enginelib::capture::replay::list_gpu_textures(&capture)?,
        #[cfg(any(target_os = "macos", windows))]
        Command::GpuReplay { capture, record, all, out, refs, images, backend, trace_pass, cut_draw, repeat, profile, engine, .. } => {
            let layers = nxport_enginelib::settings::from_args(std::iter::once("nxport".into()).chain(engine.into_iter().map(Into::into)))
                .map_err(|e| e.to_string())?;
            let opts = nxport_enginelib::capture::replay::Options { record, out, all, refs, images, backend, trace_passes: trace_pass, cut_draw, repeat, profile };
            let report = nxport_enginelib::replay_capture(&capture, &opts, layers)?;
            if report.first_failure.is_some() {
                std::process::exit(1);
            }
        }
        Command::Ppm2png { input, output, downscale } => ppm2png::convert_ppm_to_png(&input, &output, downscale)?,
        Command::Lift { nso, out, name, base } => {
            let r = nxport_builderlib::lift::lift_nso(&nso, &name, base, &out)?;
            nxport_builderlib::lift::report(&nso.display().to_string(), &r);
        }
        Command::LiftGame { dump, out, mods, patched_image } => {
            let s = nxport_builderlib::lift::game_settings(&dump, Default::default(), mods.as_deref());
            for (name, r) in nxport_builderlib::lift::lift_game(s, patched_image.as_deref(), &out, &|_, _, _| {})? {
                nxport_builderlib::lift::report(&name, &r);
            }
        }
        #[cfg(windows)]
        Command::BaseCode { dump, out } => {
            let s = nxport_builderlib::lift::game_settings(&dump, Default::default(), None);
            nxport_builderlib::lift::write_base_code(s, &out)?;
            println!("[+] {}", out.display());
        }
        #[cfg(windows)]
        Command::LiftOverlay { dump, base, out, mods, patched_image } => {
            let s = nxport_builderlib::lift::game_settings(&dump, Default::default(), Some(&mods));
            for (name, r) in nxport_builderlib::lift::lift_overlay(s, patched_image.as_deref(), &base, &out)? {
                nxport_builderlib::lift::report(&name, &r);
            }
        }
        Command::CompileGuest { c_dir, out, cc, j, profile } => {
            let cc: Vec<String> = cc.split_whitespace().map(String::from).collect();
            let jobs = j.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
            nxport_builderlib::lift::compile(&c_dir, &out, &cc, jobs, profile.as_deref(), None, &|_, _| {})?;
            println!("[+] {}", out.display());
        }
    }
    Ok(())
}

