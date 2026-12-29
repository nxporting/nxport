// Runtime settings. `Settings` holds the resolved values; `SettingsPatch` (all fields optional) is one layer of them:
// the platform's profile, the game's, the game's on this platform, a preset file, the command line or a front end.
// Layers are applied in that order onto the defaults, so each overrides the ones before it.

// The settings editor (Dear ImGui), for the builder and the overlay: on the hosts with a builder window.
#[cfg(any(target_os = "macos", windows))]
pub mod edit;
pub mod profiles;
pub mod values;

use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use struct_patch::Patch;

pub use values::*;

/// Declares a settings group: the resolved struct, its defaults and its patch (a clap argument group and a preset
/// table). Doc comments become the command-line help. Booleans are switches: `--name` turns one on, `--name=false`
/// off. `Option` fields stay single-level in the patch (`None`: not set by that layer).
macro_rules! group {
    ($(#[doc = $gd:expr])* $name:ident $heading:literal $([$($user:ident),* $(,)?])? { $($body:tt)* }) => {
        $crate::settings::group!(@munch [$($gd)*] $name $heading [$($($user)*)?] [] $($body)*);
    };
    (@munch $gd:tt $name:ident $heading:literal $users:tt [$($acc:tt)*]) => {
        $crate::settings::group!(@emit $gd $name $heading $users $($acc)*);
    };
    (@munch $gd:tt $name:ident $heading:literal $users:tt [$($acc:tt)*]
        $(#[doc = $d:expr])* $(#[arg($($a:tt)*)])* $f:ident : bool = $def:expr, $($rest:tt)*) => {
        $crate::settings::group!(@munch $gd $name $heading $users [$($acc)* { [$($d)*] $f bool = $def;
            [long, num_args = 0..=1, require_equals = true, default_missing_value = "true",
             value_parser = clap::builder::BoolishValueParser::new(), value_name = "true|false", hide_possible_values = true
             $(, $($a)*)*] [] }] $($rest)*);
    };
    (@munch $gd:tt $name:ident $heading:literal $users:tt [$($acc:tt)*]
        $(#[doc = $d:expr])* $(#[arg($($a:tt)*)])* $f:ident : Option<$t:ty> = $def:expr, $($rest:tt)*) => {
        $crate::settings::group!(@munch $gd $name $heading $users [$($acc)* { [$($d)*] $f Option<$t> = $def; [long $(, $($a)*)*] [skip_wrap] }] $($rest)*);
    };
    (@munch $gd:tt $name:ident $heading:literal $users:tt [$($acc:tt)*]
        $(#[doc = $d:expr])* $(#[arg($($a:tt)*)])* $f:ident : Vec<$t:ty> = $def:expr, $($rest:tt)*) => {
        $crate::settings::group!(@munch $gd $name $heading $users [$($acc)* { [$($d)*] $f Vec<$t> = $def; [long, value_delimiter = ',' $(, $($a)*)*] [] }] $($rest)*);
    };
    (@munch $gd:tt $name:ident $heading:literal $users:tt [$($acc:tt)*]
        $(#[doc = $d:expr])* $(#[arg($($a:tt)*)])* $f:ident : $t:ty = $def:expr, $($rest:tt)*) => {
        $crate::settings::group!(@munch $gd $name $heading $users [$($acc)* { [$($d)*] $f $t = $def; [long $(, $($a)*)*] [] }] $($rest)*);
    };
    (@emit [$($gd:expr)*] $name:ident $heading:literal [$($user:ident)*]
        $({ [$($d:expr)*] $f:ident $t:ty = $def:expr; [$($arg:tt)*] [$($pa:tt)*] })*) => {
        $(#[doc = $gd])*
        #[derive(Clone, Debug, PartialEq, ::serde::Serialize, ::struct_patch::Patch)]
        #[serde(rename_all = "kebab-case")]
        #[patch(attribute(derive(Clone, Debug, Default, PartialEq, ::clap::Args, ::serde::Serialize, ::serde::Deserialize)))]
        #[patch(attribute(command(next_help_heading = $heading)))]
        #[patch(attribute(group(skip)))]
        #[patch(attribute(serde(default, rename_all = "kebab-case", deny_unknown_fields)))]
        pub struct $name {
            $(
                $(#[doc = $d])*
                $(#[patch(attribute(doc = $d))])*
                #[patch(attribute(arg($($arg)*)))]
                #[patch(attribute(serde(skip_serializing_if = "Option::is_none")))]
                $(#[patch($pa)])*
                pub $f: $t,
            )*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $($f: $def),* }
            }
        }

        #[cfg(any(target_os = "macos", windows))]
        impl $crate::settings::edit::EditGroup for $name {
            const HEADING: &'static str = $heading;
            const USER: &'static [&'static str] = &[$(stringify!($user)),*];
            const FIELDS: usize = [$(stringify!($f)),*].len();
            fn edit_fields(&mut self, ui: &::dear_imgui_rs::Ui, audience: $crate::settings::edit::Audience) -> bool {
                let mut changed = false;
                $(
                    if audience.shows(Self::USER.contains(&stringify!($f))) {
                        changed |= $crate::settings::edit::field(ui, &mut self.$f, stringify!($f), &[$($d),*]);
                    }
                )*
                changed
            }
        }
    };
}

group! {
    /// How the console behaves.
    System "System" [fps, handheld] {
        /// Frame rate pacing: Unlocked (up to 60+ fps, interval 1) or Stock (30 fps, interval 2)
        fps: FpsMode = FpsMode::Unlocked,
        /// Handheld mode (720p) instead of docked (1080p)
        handheld: bool = false,
        /// Online: games see an internet connection and may contact their servers
        online: bool = false,
        /// A file holding the network-service-account ID token exported from your own Switch, for games that sign in
        /// with a Nintendo account (also turns on `online`). The token is short-lived; export a fresh one.
        nsa_token: Option<PathBuf> = None,
        /// The game's online schedules (battle stages, Salmon Run shifts, season, Splatfest) from this file instead of
        /// its servers, for games whose profile reads one (Splatoon 3); content the schedules name is served from
        /// the game data directory's bcat/
        schedule_file: Option<PathBuf> = None,
    }
}

group! {
    /// Where the game, its mods, saves and shader cache are, and the libraries the engine loads.
    Files "Files" {
        /// Game dump: a directory with ExeFS/ and RomFS/
        game_dir: Option<PathBuf> = None,
        /// Another game's dump (ExeFS/ and RomFS/) whose code names the editor's agl parameters, for labels the running
        /// game's own code no longer holds
        editor_labels_dir: Option<PathBuf> = None,
        /// The game an app was built for (16 hex digits): without its files, the app asks for them and remembers them
        title_id: Option<String> = None,
        /// Mods in Ryujinx layout (romfs/, exefs/) (default: the game's data directory's mods/)
        mods_dir: Option<PathBuf> = None,
        /// Load no mods
        no_mods: bool = false,
        /// Mods not loaded, by the names the Mods menu lists them under (the menu's check marks; a change applies at
        /// the next launch)
        disabled_mods: Vec<String> = Vec::new(),
        /// Apply no ExeFS code patches (IPS / pchtxt) from mods
        no_exefs_patches: bool = false,
        /// Leave out mods' code modules (exefs/subsdkN, exlaunch plugins); their other files still apply
        no_plugin_mods: bool = false,
        /// Save data directory (default: the platform's application data directory)
        save_dir: Option<PathBuf> = None,
        /// Shader cache directory (default: the app's, else the game's data directory's shader_cache/)
        shader_cache: Option<PathBuf> = None,
        /// Where shader stages the cache lacks are written, for the next cache build (default: the game's data
        /// directory's shader_dump_missing/)
        miss_dump_dir: Option<PathBuf> = None,
        /// Write no missing shader stages
        no_miss_dump: bool = false,
        /// Render pipelines to compile when the game starts drawing, and where new ones are added (default: the game's
        /// data directory's pipelines.txt)
        pipeline_list: Option<PathBuf> = None,
        /// The game's lifted code, where guest code does not run natively (nxport-builder lift-game, then compile-guest
        /// with the same settings); its modules.txt beside it
        guest_library: Option<PathBuf> = None,
        /// Code the mods changed, lifted against that library (nxport-builder lift-overlay); its modules.txt beside it
        guest_overlay: Option<PathBuf> = None,
        /// System data archives from the console's firmware, one directory per archive named by its id (16 hex digits),
        /// for games that mount them (default: the data directory's system_data/)
        system_data_dir: Option<PathBuf> = None,
        /// The delivery cache (data distribution): one directory per delivery directory, the files in <dir>/files/ and
        /// their list in <dir>/files.meta, as the console stores it (default: the game's data directory's bcat/)
        bcat_dir: Option<PathBuf> = None,
        /// The system's shared fonts (FontStandard.ttf, FontKorean.ttf, ...), for games that use them
        shared_fonts: Option<PathBuf> = None,
        /// Mods see a network; what they send is printed (nifm answers for the whole process, so the game sees a
        /// network too)
        mod_log_socket: bool = false,
    }
}

group! {
    /// The window and presentation.
    Window "Display" [no_vsync, low_latency, frame_limit, present_mode, perf_overlay, shader_indicator, fps_in_title, launch_aspect, stretch] {
        /// No window (frame dumps still work)
        headless: bool = false,
        /// VSync off: frames go to the screen without waiting for its refresh (lower latency, possible tearing)
        no_vsync: bool = false,
        /// With VSync: at most one finished frame waits for the screen (about a frame or two less input lag; a frame
        /// that misses a refresh waits for the next, so the frame rate drops sooner when the PC can barely keep up)
        low_latency: bool = false,
        /// Frame-rate limit (fps) where the title may run faster than 30: 60, 90, 120 or 144. With vsync, the display's
        /// refresh rate also limits it
        frame_limit: u32 = 60,
        /// How frames reach the screen: standard, adaptive (variable-refresh displays in full screen) or display-link
        present_mode: PresentMode = PresentMode::Standard,
        /// Show the performance overlay from the start (Windows: F10 toggles it)
        perf_overlay: bool = false,
        /// While shaders compile, a line in the screen's bottom-left corner says how many are done
        shader_indicator: bool = true,
        /// The window's title shows the frame rate
        fps_in_title: bool = true,
        /// Launch aspect ratio (W:H): initial window aspect ratio when the application launches
        #[arg(alias = "aspect")]
        launch_aspect: Option<Aspect> = None,
        /// Fill the window edge to edge
        stretch: bool = false,
        /// The editor's windows can be dragged out of the game window and become windows of their own (macOS and Windows; the
        /// game's picture stays in the game window).
        editor_viewports: bool = true,
    }
}

group! {
    /// Controllers, keyboard, touch and rumble.
    Input "Input" [swap_ab, swap_xy, no_touch, no_rumble, rumble_scale, direct_keyboard, direct_mouse, mouse_look, mouse_look_speed, stick_tilt] {
        /// Controls file (default: the application data directory's controls.cfg)
        controls_file: Option<PathBuf> = None,
        /// Physical controllers: A and B by position, as on a Switch controller
        swap_ab: bool = false,
        /// Physical controllers: X and Y by position, as on a Switch controller
        swap_xy: bool = false,
        /// Ignore touch input
        no_touch: bool = false,
        /// No rumble
        no_rumble: bool = false,
        /// Rumble strength factor
        rumble_scale: f32 = 1.0,
        /// Direct keyboard access: games and mods that read a USB keyboard see this one, as well as its bindings
        direct_keyboard: bool = false,
        /// Direct mouse access: games and mods that read a USB mouse see this one, and the mouse stops being the touch screen
        direct_mouse: bool = false,
        /// Mouse look: the mouse, captured by the window, moves the right stick (the camera in most games); F8 frees it
        /// (it is then the touch screen, for menus) and captures it again. Direct mouse access takes precedence
        mouse_look: bool = false,
        /// How far the right stick moves for a mouse movement in mouse look (1 = default)
        mouse_look_speed: f32 = 1.0,
        /// Stick tilt: the right stick's up and down also tilt the controller, for games that aim up and down by motion
        stick_tilt: bool = false,
        /// Text the software keyboard returns (default: the game's initial text, else "Player"; "<cancel>" cancels)
        keyboard_text: Option<String> = None,
    }
}

group! {
    /// Audio output and its diagnostics.
    Audio "Audio" [audio, volume] {
        /// Audio output
        audio: bool = true,
        /// Output volume, percent
        volume: u32 = 100,
        /// Write the output as a stereo WAV file (AudioOut streams beside it, as <name>_audioout.wav)
        audio_wav: Option<PathBuf> = None,
    }
}

group! {
    /// How the game's code is loaded and run.
    Guest "Guest code" {
        /// Signed guest code image to map over the patched modules
        aot_image: Option<PathBuf> = None,
        /// Write the patched guest code as an image to this file, then exit
        aot_dump: Option<PathBuf> = None,
        /// Presented frame at which the image is written (with mods that patch code at run time)
        aot_dump_frame: u64 = 300,
        /// Where guest code is lifted: code mods patch while the game runs is interpreted and compiled as they patch it (on for an app built with code mods)
        live_patches: bool = false,
        /// Check that no anonymous executable memory exists
        aot_audit: bool = false,
        /// Rewrite x18 uses into stubs (default: when the OS does not preserve x18)
        x18_trampolines: Option<bool> = None,
        /// Load the guest at the fixed base address
        fixed_guest_base: bool = false,
        /// The game's main memory block in an unlinked sparse file instead of anonymous memory (memory limits on iOS)
        file_backed_memory: bool = false,
        /// SDK releases without a layer of their own get the nearest older layer's values unchanged (for testing what
        /// layers are missing). Off, a value the game checks against its own headers (the NVN API version) is estimated
        /// so that it is accepted, and the log says so
        sdk_strict: bool = false,
        /// Run one guest thread per core at a time, as the console does (game code only; engine calls lend the core).
        /// Games whose threads on one core share data without locks need it
        guest_cores: bool = false,
    }
}

group! {
    /// Unity games: Unity's own quality settings, changed while the game runs (profile/engines/unity.rs).
    Unity "Unity games" [unity_texture_size, unity_frame_rate, unity_lod_bias] {
        /// Texture size: 0 full size, 1 half, 2 a quarter, 3 an eighth of each texture's width and height (Unity's
        /// texture mipmap limit; Silver Pines' own is a quarter); -1 the game's own. Full size takes up to 16x the
        /// texture memory of a quarter
        unity_texture_size: i32 = -1,
        /// Frame rate: 30 or 60 (Unity's vSyncCount 2 or 1), another rate (vSyncCount 0 and Application.targetFrameRate)
        /// or 4294967295 as fast as it can; 0 the game's own
        unity_frame_rate: u32 = 0,
        /// LOD bias in percent of the game's own: how far detailed versions of models are kept (100: the game's)
        unity_lod_bias: u32 = 100,
    }
}

group! {
    /// GPU execution.
    Graphics "Graphics" [async_pipelines, fetch_pipelines, share_pipelines] {
        /// Draw with the translated shader cache
        translated_shaders: bool = false,
        /// Attempt runtime in-process compilation of missing shaders
        dynamic_shaders: bool = true,
        /// Decode movies on the video hardware where the system has a decoder for them (VP9 on Apple GPUs)
        hw_video: bool = true,
        /// Movie frames go to the game at their presentation time instead of as decoded: for games that take one frame
        /// per draw and draw faster than the movie (Tears of the Kingdom with its frame rate unlocked). Others time the
        /// frames themselves, as on the console (Unity polls for the next frame while its main thread waits)
        movie_frame_pacing: bool = false,
        /// Anisotropic filtering: samples for mip-mapped textures seen at an angle, such as the ground and paths
        /// (1: the game's own; 2, 4, 8 or 16)
        anisotropy: u32 = 1,
        /// Render the game's scene at this multiple of its own resolution (1-4; games whose profile knows their scene
        /// size; applies at launch)
        resolution_scale: u32 = 1,
        /// Compile new shaders in the background instead of pausing the game. Smoother, but for now everything
        /// waiting on a compile is skipped until it is ready, which can cause visual glitches (missing objects or
        /// passes, flashes) the first time something is drawn.
        async_pipelines: bool = false,
        /// Microseconds per frame draws may wait for pipeline compiles
        async_wait_us: u64 = 2000,
        /// Pipeline compile threads
        pipeline_threads: usize = 4,
        /// Compile the pipeline list's pipelines when the game starts drawing
        precompile_pipelines: bool = true,
        /// Add new pipelines to the pipeline list
        record_pipelines: bool = true,
        /// Keep the shared pipeline list up to date: download it when the game starts (when it changed) and prepare
        /// the pipelines other players' games used, to avoid stutter the first time something is drawn.
        fetch_pipelines: bool = true,
        /// Create pipelines from the shader cache's binary archives (precompiled GPU code) when they have them
        pipeline_archive: bool = true,
        /// Compile the shader cache's pipeline list into binary archives in this directory, then exit
        build_pipeline_archive: Option<PathBuf> = None,
        /// With --build-pipeline-archive: archives that keep their function names plus a pipeline script
        /// (pipelines.mtlp-json) for compiling them for another GPU with metal-tt
        pipeline_archive_script: bool = false,
        /// Where the shared pipeline lists are downloaded from
        fetch_pipelines_url: Option<String> = None,
        /// Help other players avoid stutter: send the render pipelines this game used that the shared list lacks.
        /// Only shader names (hashes) and draw settings are sent, nothing about you or your files.
        share_pipelines: bool = false,
        /// Where shared pipelines are sent
        share_pipelines_url: Option<String> = None,
        /// Overlap a frame's GPU work with the next frame's CPU work
        early_fence: bool = true,
        /// Write-protect memory running GPU work reads, under the early fence
        early_fence_guard: bool = true,
        /// Wait for all GPU results before the game reads any
        early_fence_strict: bool = false,
        /// Occlusion report pages unreadable by the game until written
        report_guard: ReportGuard = ReportGuard::On,
        /// Command buffers on the GPU at once (1-4)
        frames_in_flight: usize = 2,
        /// Encode draws on a worker thread
        encode_worker: bool = true,
        /// Make the render-encoder calls on the encoding thread
        no_issuer: bool = false,
        /// Draws per render encoder before it is cut (0: never)
        split_draws: u32 = 600,
        /// From this presented frame on, every draw gets its own encoder (GPU profiling)
        split_draws_from: Option<u64> = None,
        /// Encoders per committed command buffer (0: one per submit)
        split_encoders: usize = 24,
        /// Commit between passes after this many ms of encoding (0: off)
        split_ms: f64 = 1.0,
        /// Run tiny render passes as compute kernels
        tiny_compute: bool = true,
        /// Draws that sample their own pass's colour targets at their own pixel read the tile instead of ending the pass
        tile_feedback: bool = false,
        /// Unlocked frame rates (present interval 0): start frames on the display's refresh
        display_pacing: bool = true,
        /// Largest tiny-pass rectangle, in pixels
        tiny_max_px: u64 = 640 * 360,
        /// Draw runs that differ only in their uniforms as one instanced draw
        batch: bool = false,
        /// Draws bind their resources through one argument buffer per stage (the stages' ab_ variants)
        arg_buffers: bool = false,
        /// Guest pages under textures that live in Metal
        tex_backing: TexBacking = TexBacking::Off,
        /// Free textures unused for 600 frames even if their memory is not shared
        tex_sweep_unshared: bool = false,
        /// Entries of the binding-view cache
        view_cache_cap: usize = 4096,
        /// Bind uniform buffers zero-copy where no update of the submit writes them
        ubo_zero_copy: bool = false,
        /// Vulkan: graphics stages sample textures through global descriptor arrays indexed by push constants (where the device has descriptor indexing)
        vk_bindless_textures: bool = true,
        /// Which work the GPU executor does
        gfx_mode: GfxMode = GfxMode::All,
        /// The GPU backend
        gpu: GpuBackend = GpuBackend::Metal,
        /// Do not copy rarely drawn render targets back into guest memory (a workaround: the CPU reads of
        /// GPU-written memory are not trapped)
        no_rt_writeback: bool = false,
        /// Render targets in CPU-visible memory pools are copied into guest memory when the CPU touches them (off: the
        /// older copy of rarely drawn targets one frame later)
        rt_guard: bool = true,
        /// A texture made to be rendered into, over memory whose earlier GPU writers' output was given up when that
        /// memory was released and pooled again, starts without the older guest bytes (as Ryujinx's texture cache)
        repooled_memory_zero: bool = true,
    }
}

group! {
    /// Frame replay: re-executing one frame's submits with the scene held still (same-frame A/B measurements).
    FrameReplay "Frame replay" {
        /// F[:K[:M]]: at presented frame F (and every M frames after) run its submits K more times
        replay: Option<ReplaySpec> = None,
        /// Alternate side A and side B between repetitions
        replay_ab: bool = false,
        /// Compare each repetition's image with the previous one; dump those with more differing pixels
        replay_diff: Option<u64> = None,
        /// The image each side rendered last (1); also side A's repetition before (2)
        replay_dump: u8 = 0,
        /// Also dump cached textures of these sizes
        replay_dump_tex: Vec<Size> = Vec::new(),
        /// Side B: draws of these shaders dropped (or "all")
        replay_ab_skip: Vec<String> = Vec::new(),
        /// Side B: draws of these shaders get a 1x1 scissor (or "all")
        replay_ab_scissor: Vec<String> = Vec::new(),
        /// Replay side B draws through argument buffers (--arg-buffers)
        replay_ab_args: bool = false,
        /// Side B: no draw calls (1); none on either side (2)
        replay_ab_null_draws: u8 = 0,
        /// Side B: render encoders cut every N draws
        replay_ab_split: Option<u32> = None,
        /// Replay side B reads feedback from the tile (--tile-feedback), side A ends the pass as without it
        replay_ab_tile: bool = false,
        /// Replay side B renders tiny passes as render passes (side A as compute kernels, --tiny-compute)
        replay_ab_tiny: bool = false,
        /// Replay side B: an inline uniform update drops every cached uniform copy and decision (side A only those over
        /// the bytes it writes)
        replay_ab_ubo_wipe: bool = false,
        /// Capture presented frame N for GPU backend tests: its NVN commands, the memory they reach and the textures only
        /// the GPU holds
        capture_frame: Option<u64> = None,
        /// With --capture-frame: every presented frame up to this one too, each in its own frame_N directory
        capture_last: Option<u64> = None,
        /// Where --capture-frame writes (default: the game's data directory's captures/frame_N)
        capture_dir: Option<PathBuf> = None,
        /// Exit once the capture is written
        capture_exit: bool = false,
    }
}

group! {
    /// Tracing: per-draw traces, code trace points and watchpoints.
    Trace "Tracing" {
        /// Trace every draw of these presented frames
        trace_frame: Vec<u64> = Vec::new(),
        /// Arm tracing when this frame is presented
        trace_from_frame: Option<u64> = None,
        /// Trace the frames after one using this shader
        trace_on_shader: Option<String> = None,
        /// Frames traced after a --trace-on-shader trigger
        trace_trigger_frames: u64 = 1,
        /// Floats of each uniform buffer printed in frame traces
        trace_ubo_floats: usize = 24,
        /// Guest code addresses to log registers at: 0xREL[:xN[>OFF]]
        trace: Vec<TracePoint> = Vec::new(),
        /// Also log x6..x28 at trace points
        trace_all_regs: bool = false,
        /// Trace the rest of the frame after a watch hit
        watch_trace: bool = false,
        /// Executor trace verbosity
        gfx_trace: u64 = 0,
        /// Log texel operations and render-target writes on textures of this size
        watch_size: Option<Size> = None,
        /// Follow this guest storage address through binds, copies and resolution
        watch_storage: Option<Addr> = None,
        /// Write watchpoint at this address
        watch_addr: Option<Addr> = None,
    }
}

group! {
    /// Dumps: frames, textures, memory, shader stages and the frame history.
    Dump "Dumps" {
        /// Write these presented frames as PPM files
        dump_frame: Vec<u64> = Vec::new(),
        /// Without a window, dumped frames show the overlays and the workspace too
        dump_overlay: bool = false,
        /// Only the final presented image (no per-pass dumps)
        dump_final_only: bool = false,
        /// Exit after the last dumped frame
        exit_on_dump: bool = false,
        /// Dump N frames after a triggered (traced) frame
        dump_on_trigger: Option<u64> = None,
        /// Keep alpha in frame dumps
        dump_alpha: bool = false,
        /// Dump every cached texture of these sizes with the frame
        dump_tex_size: Vec<Size> = Vec::new(),
        /// Print guest memory as floats after the frame: 0xADDR:LEN
        dump_mem: Vec<MemRange> = Vec::new(),
        /// Write guest memory to files after the frame: 0xADDR:LEN:PATH
        dump_mem_raw: Vec<MemDump> = Vec::new(),
        /// Write the main module's code as it is in memory: PATH[:FRAME]
        dump_main_image: Option<FrameFile> = None,
        /// Write shader stages the game uses into this directory
        dump_shaders: Option<PathBuf> = None,
        /// Write the stages' control sections into this directory
        dump_ctrl: Option<PathBuf> = None,
        /// Hexdump 512 bytes at this address on a crash
        dump_at_crash: Option<Addr> = None,
        /// Bytes of stack dumped on a crash
        crash_stackdump: Option<Addr> = None,
        /// Copy the color targets of these encoders when they end
        snapshot_enc: Vec<String> = Vec::new(),
        /// Snapshot only targets of this size
        snapshot_size: Option<Size> = None,
        /// Snapshot only targets of this Metal pixel format
        snapshot_fmt: Option<usize> = None,
        /// Also snapshot the depth attachment
        snapshot_depth: bool = false,
        /// Frames snapshotted after a --trace-on-shader trigger (with --snapshot-enc=trigger)
        snapshot_trigger_frames: u64 = 30,
        /// Frame captures for diagnosing glitches: F9, space (when no game input uses it) and Tools > Capture Frame
        /// History write the frame being shown, its per-draw trace and (with frame_history) the last frames. Off: those
        /// keys reach the game
        captures: bool = false,
        /// Ring of the last N presented frames, written with the engine journal on a capture (with captures on)
        frame_history: usize = 0,
        /// Write the frame history at this presented frame
        history_dump_at: Option<u64> = None,
        /// Also keep full render targets of this size in the history
        history_targets: Option<Size> = None,
        /// Frames of render targets kept
        history_targets_n: usize = 12,
    }
}

group! {
    /// Logging and verification.
    Log "Logging" {
        /// Every nn::socket call and its result (network bring-up)
        net: bool = false,
        /// GPU time per pass of one frame every N frames (0: off)
        gpu_pass_profile: u64 = 0,
        /// Commands recorded but dropped, at this presented frame
        cmd_stats_at: Option<u64> = None,
        /// HLE call history at this presented frame
        hle_history_at: Option<u64> = None,
        /// GPU passes of frames N and N+1 in order: attachments, bound textures, blits (data flow)
        log_pass_graph: Option<u64> = None,
        /// NVN commands the game records in frame N, with the recording thread and call chain
        log_frame_map: Option<u64> = None,
        /// Frames slower than this many ms: what happened in them
        log_hitch: Option<f64> = None,
        /// Draws by the game's call chain, frames N..N+60
        log_draw_callers: Option<u64> = None,
        /// Each NVN command call chain of the game's the first time it is recorded, with the frame (all session)
        log_new_nvn_callers: bool = false,
        /// Executor time per command kind, frames N..N+60
        log_cmd_time: Option<u64> = None,
        /// Call chains of render-target binds of this size
        log_rt_caller_size: Option<Size> = None,
        /// Every render-target bind in these frames
        log_rt_frames: Option<Span> = None,
        /// Vertex layouts of the first draws using these vertex shaders
        log_shader_draws: Vec<String> = Vec::new(),
        /// Each texture resolved as a view of another (root, level, slice)
        log_alias: bool = false,
        /// Alias views created, with the views of the same shape that exist (twice every 300 frames)
        log_alias_new: bool = false,
        /// Recorded NVN commands by name, every 600 frames
        log_cmd_histogram: bool = false,
        /// Runs of draws in one pass that differ only in per-draw resources (with log_draw_reuse)
        log_batchable: bool = false,
        /// Why texture binding memos miss (no memo, object, view, epoch, dirty, generation, alias root)
        log_bind_miss: bool = false,
        /// Write-tracking events, and large tracked textures whose contents changed without a tracked write
        log_dirty_track: bool = false,
        /// How each draw plan differs from the same persistent list's previous run
        log_draw_reuse: bool = false,
        /// Early versus full fence waits and the write guard's statistics
        log_early_fence: bool = false,
        /// Each distinct HID read the game makes (function, npad id, count), once; stick positions when they change
        log_hid: bool = false,
        /// Npad button and attribute states the game reads, with its call chain
        log_hid_buttons: bool = false,
        /// Bytes a mod writes into AOT-image code that differ from the image
        log_image_mismatch: bool = false,
        /// Movie decoding: extractor reads and the movie textures' copies
        log_movie: bool = false,
        /// SAMPLES_PASSED reports whose draws did not all reach a counting encoder
        log_occl: bool = false,
        /// The inputs of the game's frame-pacing decision
        log_pacing: bool = false,
        /// Per frame: start, present and on-screen times, and whether display pacing was on
        log_frame_pacing: bool = false,
        /// Editor clicks: the place, what the picture's pick returned (drawn object, depth) and what it resolved to
        log_picks: bool = false,
        /// Time per section of encoding a draw (textures, raster state, vertex buffers, resources, pipeline)
        log_phases: bool = false,
        /// Texture pool registrations (slot, object, generation, size, format, storage)
        log_pool_reg: bool = false,
        /// Each full hash of a CPU-written texture's guest memory
        log_refresh_hash: bool = false,
        /// The most-hashed CPU-writable texture shapes
        log_refresh_stats: bool = false,
        /// Per 100 frames: draws from lists recorded earlier and how many repeat the previous frame's inputs
        log_replay: bool = false,
        /// SetRenderTargets call chains and which slots were null
        log_rt_callers: bool = false,
        /// Render targets written back to guest memory
        log_rt_writeback: bool = false,
        /// Sizes of the executor's caches and the NVN tables every 50 frames (to find what grows)
        log_sizes: bool = false,
        /// The first call of each HLE function: its name, the frame and the thread (which engine functions an action in
        /// the game reaches)
        log_hle_first: bool = false,
        /// Main's function imports and their GOT slots, at load (which SDK function a lifted PLT stub calls)
        log_imports: bool = false,
        /// Supervisor calls and LookupSymbol requests
        log_svc: bool = false,
        /// Each distinct texture swizzle a call sets or reads, and out-of-range SetSwizzle arguments
        log_swizzle: bool = false,
        /// Which submit each nvnSyncWait waited for
        log_sync: bool = false,
        /// The first wait on each system event, with its call chain
        log_sysevent_waits: bool = false,
        /// Every 50th frame: per command buffer, commit time, GPU start and end, encoder range
        log_tail: bool = false,
        /// Each texture initialization and Metal texture created (size, flags, storage)
        log_tex_init: bool = false,
        /// Texture memory by kind every 600 frames
        log_tex_mem: bool = false,
        /// Buffer copies whose destination overlaps a texture's storage
        log_texcopy: bool = false,
        /// Texture references as recorded into command lists (generation, size, storage, level, layer)
        log_texref: bool = false,
        /// CPU time per thread
        log_threads: bool = false,
        /// Where each frame's time goes: the game's main thread's CPU and waits by kind, our encode, the GPU (slow
        /// frames and a summary every 300 frames)
        log_frame_breakdown: bool = false,
        /// Per frame: encode time, gaps between submits, guest waits, GPU tail
        log_timeline: bool = false,
        /// TIMESTAMP counter reports with their submit, guest-main GPU waits and sleeps, on one clock
        log_timestamps: bool = false,
        /// Buffers bound to draws run as tiny compute passes
        log_tiny_bufs: bool = false,
        /// Per frame: uniform bindings and bytes read, and how many contents the previous frame also had
        log_ubo_content: bool = false,
        /// The guest code that wrote each frame's uniform pages
        log_ubo_writers: bool = false,
        /// Texture views that need a pixel-format-view texture
        log_view_formats: bool = false,
        /// Jump tables found behind rewritten br x18 instructions
        log_x18_jt: bool = false,
        /// Every import, SDK reference and interposed function bound to the engine, at load
        list_hle_imports: bool = false,
        /// Render pass and clear statistics
        enc_stats: bool = false,
        /// Hash write-tracked textures anyway and report changes tracking missed
        dt_verify: bool = false,
        /// Per bound texture in the frame trace: whether the Metal contents match guest memory
        verify_tex: bool = false,
        /// Search alias roots over 1 GiB as well and report where the result differs
        alias_check: bool = false,
        /// Texture-backing verification failures
        tex_backing_log: bool = false,
    }
}

group! {
    /// Diagnostics that change what runs: validation, shader replacement, bisection aids, input scripts.
    Debug "Debugging" {
        /// Metal shader validation (invalid GPU memory accesses are reported instead of faulting); the Vulkan backend's
        /// validation layer
        validate: bool = false,
        /// Give the game's agl library a debug heap (retail gives it none): the editor's free camera needs it
        agl_debug_heap: bool = false,
        /// Vulkan backend: checkpoints around render passes, uploads and copies (VK_NV_device_diagnostic_checkpoints,
        /// where the device has it), so a lost device reports the work the GPU was running
        gpu_checkpoints: bool = true,
        /// Vulkan backend: also a checkpoint before every command and draw (costs GPU time: the driver orders work
        /// around each)
        gpu_checkpoints_each: bool = false,
        /// Vulkan on MoltenVK: its queue submits and presents on the calling thread (MoltenVK's default) instead of its
        /// own (A/B for presentation races)
        mvk_sync_submits: bool = false,
        /// Vulkan backend: no guest memory imported as GPU buffers (VK_EXT_external_memory_host); everything the GPU
        /// reads or writes of guest memory is a copy (bisection aid)
        no_host_import: bool = false,
        /// Vulkan backend: write each translated stage's SPIR-V and manifest here (<code address>_<state>.spv / .json)
        dump_spirv: Option<PathBuf> = None,
        /// Per-draw debug groups and binding details in GPU error reports
        draw_details: bool = false,
        /// Encoder labels with attachment shapes
        enc_labels: bool = false,
        /// Draw only every EVERY-th draw starting at FIRST (bisection aid)
        gfx_draw_mask: Vec<DrawMask> = Vec::new(),
        /// Live single-frame glitch detector: FROM[:COUNT[:MIN_PX]]
        glitch_scan: Option<GlitchScan> = None,
        /// A glitch also writes the frame history
        glitch_dump_history: bool = false,
        /// Trap GPU-written guest memory under the early fence and log early accesses
        early_fence_trap: FenceTrap = FenceTrap::Off,
        /// Testing: write what the run reached (first file opens, shader stages, engine functions, with their frame) to
        /// this file, for coverage-guided input
        coverage_log: Option<PathBuf> = None,
        /// Testing: keep the engine's last writes to guest memory and print them when the game stops itself or crashes
        log_guest_writes: bool = false,
        /// Testing: hold each GPU submit's completion back by 0 to this many microseconds (Vulkan; the same delays for
        /// the same submits in every run), to shake out game behaviour that depends on GPU timing
        gpu_complete_delay_us: u32 = 0,
        /// Testing: one in this many calls from lifted game code into the engine returns 1 ms late (0: none), to change
        /// how the game's threads interleave around its waits and signals
        hle_jitter: u32 = 0,
        /// Testing: --hle-jitter delays only calls of engine functions whose name contains this (to find the one whose
        /// timing matters)
        hle_jitter_only: Option<String> = None,
        /// Log why textures of this size are re-uploaded
        debug_refresh: Option<Size> = None,
        /// Clamp every sampler's maximum LOD
        debug_max_lod: Option<f32> = None,
        /// Draw these fragment shaders without depth test or write
        debug_no_depth_fs: Vec<String> = Vec::new(),
        /// Draw this fragment shader solid red
        debug_red_fs: Option<String> = None,
        /// Replace fragment functions with the ones these MSL files define
        debug_fs_file: Vec<PathBuf> = Vec::new(),
        /// Replace vertex functions with the ones these MSL files define
        debug_vs_file: Vec<PathBuf> = Vec::new(),
        /// Shared buffer at buffer index 26 for edited shaders to record values into
        debug_vpos: bool = false,
        /// Frame after which the value buffer is written
        debug_vpos_dump_at: u64 = 4800,
        /// Size of the value buffer, MiB
        debug_vpos_mb: usize = 16,
        /// Click the window's close button after this many seconds
        debug_close_after: Option<f64> = None,
        /// Hold keys in frame ranges: A-B:KEY[+KEY][,..]
        debug_input_script: Vec<HeldKeys> = Vec::new(),
        /// Turn a code mod's live code on or off at a presented frame, as the Mods menu does but without remembering it:
        /// NAME:FRAME[,..], each one flipping it (Vulkan, live patches)
        debug_toggle_mod: Vec<FrameFile> = Vec::new(),
        /// Drive key events through the window system and check the pad state
        debug_input_selftest: bool = false,
        /// Fill new GPU-only textures with all-ones bytes (2: also CPU-writable ones)
        poison_new_tex: u32 = 0,
        /// Drop draws using these shaders
        skip_shader: Vec<String> = Vec::new(),
        /// Sample the guest's main thread for this many seconds
        sample_main: Option<u64> = None,
        /// Seconds before the main-thread sampler starts
        sample_delay: u64 = 25,
    }
}

pub(crate) use group;

use crate::profile::games::botw::{Options as BotwOptions, OptionsPatch as BotwOptionsPatch};
use crate::profile::games::mk8d::{Options as Mk8dOptions, OptionsPatch as Mk8dOptionsPatch};
use crate::profile::games::totk::{Options as TotkOptions, OptionsPatch as TotkOptionsPatch};

/// Every setting.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Patch)]
#[serde(rename_all = "kebab-case")]
#[patch(attribute(derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    clap::Parser,
    Serialize,
    Deserialize
)))]
#[patch(attribute(command(name = "nxport", version, about = "Runs a Nintendo Switch game")))]
#[patch(attribute(serde(default, rename_all = "kebab-case")))]
pub struct Settings {
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub system: System,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub files: Files,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub display: Window,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub input: Input,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub audio: Audio,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub guest: Guest,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub graphics: Graphics,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub replay: FrameReplay,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub trace: Trace,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub dump: Dump,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub log: Log,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub debug: Debug,
    /// The Legend of Zelda: Tears of the Kingdom.
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub totk: TotkOptions,
    /// The Legend of Zelda: Breath of the Wild.
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub botw: BotwOptions,
    /// Mario Kart 8 Deluxe.
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub mk8d: Mk8dOptions,
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub unity: Unity,
}

/// unity.unity_frame_rate for a Unity game running as fast as it can.
pub const UNITY_UNLIMITED: u32 = u32::MAX;

static CURRENT: OnceLock<Settings> = OnceLock::new();

/// The settings of this run. Installed once, before the game starts.
pub fn get() -> &'static Settings {
    CURRENT
        .get()
        .expect("settings read before they were installed")
}

/// The settings of this run, if installed.
pub fn try_get() -> Option<&'static Settings> {
    CURRENT.get()
}

/// Installs the resolved settings (first call only).
pub fn install(s: Settings) -> &'static Settings {
    try_install(s).expect("settings");
    get()
}

/// Installs the resolved settings; an error if this process has them already.
pub fn try_install(s: Settings) -> Result<(), String> {
    CURRENT
        .set(s)
        .map_err(|_| "settings are already installed in this process".to_string())
}

/// Settings from `layers`, applied in order onto the defaults.
pub fn resolve(layers: impl IntoIterator<Item = SettingsPatch>) -> Settings {
    let mut s = Settings::default();
    for l in layers {
        s.apply(l);
    }
    s
}

/// A preset file: one layer, in TOML (`[graphics]` / `async-wait-us = 4000`, ...).
/// A setting this build does not know (renamed or removed since the file was written) is left out with a warning: the
/// file's other settings still apply.
pub fn load_preset(path: &std::path::Path) -> Result<SettingsPatch, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut v: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    loop {
        match SettingsPatch::deserialize(toml::Value::Table(v.clone())) {
            Ok(p) => return Ok(p),
            Err(e) => {
                let msg = e.to_string();
                let unknown = msg.split("unknown field `").nth(1).and_then(|s| s.split('`').next()).map(str::to_string);
                let Some(key) = unknown.filter(|k| remove_key(&mut v, k)) else {
                    return Err(format!("{}: {msg}", path.display()));
                };
                println!("[!] {}: unknown setting {key} left out", path.display());
            }
        }
    }
}

/// Removes `key` from the first table of `t` (or `t` itself) that has it.
fn remove_key(t: &mut toml::Table, key: &str) -> bool {
    if t.remove(key).is_some() {
        return true;
    }
    t.iter_mut().any(|(_, v)| v.as_table_mut().is_some_and(|sub| remove_key(sub, key)))
}

pub fn save_preset(path: &std::path::Path, p: &SettingsPatch) -> Result<(), String> {
    let mut v = toml::Value::try_from(p).map_err(|e| e.to_string())?;
    prune_empty(&mut v);
    let text = toml::to_string(&v).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes tables left empty (groups without a set value), nested ones included.
pub fn prune_empty(v: &mut toml::Value) {
    if let toml::Value::Table(t) = v {
        for (_, g) in t.iter_mut() {
            prune_empty(g);
        }
        t.retain(|_, g| !g.as_table().is_some_and(|g| g.is_empty()));
    }
}

/// The command line: `--preset FILE` (a layer below the other arguments) and the settings.
#[derive(clap::Parser)]
#[command(name = "nxport", version, about = "Runs a Nintendo Switch game")]
struct Cli {
    /// Settings from a preset file (TOML), below the other arguments
    #[arg(long, value_name = "FILE")]
    preset: Option<PathBuf>,
    /// Game dump (same as --game-dir)
    #[arg(value_name = "GAME_DIR")]
    game: Option<PathBuf>,
    #[command(flatten)]
    settings: SettingsPatch,
}

/// The layers a command line gives: a preset file (if any), then the arguments. Errors (and --help / --version) are
/// clap's, ready to print.
pub fn from_args(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Vec<SettingsPatch>, clap::Error> {
    use clap::{CommandFactory, FromArgMatches};
    let mut cmd = with_defaults_in_help(Cli::command());
    let matches = cmd.try_get_matches_from_mut(args)?;
    let mut cli = Cli::from_arg_matches(&matches)?;
    if cli.settings.files.game_dir.is_none() {
        cli.settings.files.game_dir = cli.game;
    }
    let mut layers = Vec::new();
    if let Some(p) = &cli.preset {
        layers.push(load_preset(p).map_err(|e| cmd.error(clap::error::ErrorKind::Io, e))?);
    }
    layers.push(cli.settings);
    Ok(layers)
}

/// Appends each setting's default to its help line (taken from `Settings::default()`).
fn with_defaults_in_help(mut cmd: clap::Command) -> clap::Command {
    let Ok(toml::Value::Table(groups)) = toml::Value::try_from(Settings::default()) else {
        return cmd;
    };
    let defaults: Vec<(String, String)> = groups
        .values()
        .filter_map(|g| g.as_table())
        .flat_map(|t| t.iter())
        .map(|(k, v)| {
            (
                k.clone(),
                match v {
                    toml::Value::String(s) => s.clone(),
                    v => v.to_string(),
                },
            )
        })
        .collect();
    for (key, value) in defaults {
        if value.is_empty() || value == "[]" || value == "false" {
            continue;
        }
        let id = key.replace('-', "_");
        if cmd.get_arguments().any(|a| a.get_id() == id.as_str()) {
            cmd = cmd.mut_arg(id, |a| {
                let help = a.get_help().map(|h| h.to_string()).unwrap_or_default();
                a.help(format!("{help} [default: {value}]"))
            });
        }
    }
    cmd
}

#[cfg(test)]
mod tests {
    #[test]
    fn spaced_option_value_parses_from_cli() {
        let args = ["nxport", "--native-render-lists", "--compare-port=cubemap steps"]
            .iter()
            .map(std::ffi::OsString::from);
        let layers = super::from_args(args).unwrap();
        let s = super::resolve(layers);
        assert!(s.totk.diagnostics.native_render_lists);
        assert_eq!(s.totk.diagnostics.compare_port.as_deref(), Some("cubemap steps"));
    }

    #[test]
    fn unknown_settings_are_left_out() {
        let path = std::env::temp_dir().join(format!("nxport-settings-{}.toml", std::process::id()));
        std::fs::write(&path, "[display]\nno-vsync = true\n\n[graphics]\nno-such-setting = true\n").unwrap();
        let p = super::load_preset(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(p.display.no_vsync, Some(true));
    }
}
