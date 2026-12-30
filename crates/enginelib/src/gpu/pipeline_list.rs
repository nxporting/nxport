// Render pipelines by the draw state that selects them (the format: crates/pipelines), kept per game (<data
// dir>/pipelines.txt, --pipeline-list) and handed to the GPU backend once the game starts drawing: a pipeline seen in
// an earlier session, or listed by someone else, costs no compile when it is first drawn. The shared list is
// downloaded at startup (<data dir>/pipelines_shared.txt, also the builder's copy) and its new entries compiled too.
// Each backend derives its own pipeline from an entry as it does for a draw.

use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub use nxport_pipelines::Entry;
use nxport_pipelines::header;

fn path() -> Option<PathBuf> {
    let s = crate::settings::get();
    s.files.pipeline_list.clone().or_else(|| crate::profile::data_subdir("pipelines.txt"))
}

fn shared_path() -> Option<PathBuf> {
    crate::profile::data_subdir("pipelines_shared.txt")
}

struct List {
    seen: HashSet<Entry>,
    /// The entries precompile() is to take.
    entries: Vec<Entry>,
    file: Option<std::fs::File>,
    /// precompile() has taken `entries`: those added later are queued as they arrive.
    precompiling: bool,
}

impl List {
    /// Adds the entries not seen yet; returns them.
    fn add(&mut self, text: &str) -> Vec<Entry> {
        let mut new = Vec::new();
        for e in text.lines().filter_map(Entry::parse) {
            if self.seen.insert(e.clone()) {
                if !self.precompiling {
                    self.entries.push(e.clone());
                }
                new.push(e);
            }
        }
        new
    }
}

fn list_state() -> &'static Mutex<List> {
    static L: OnceLock<Mutex<List>> = OnceLock::new();
    L.get_or_init(|| {
        let mut l = List { seen: HashSet::new(), entries: Vec::new(), file: None, precompiling: false };
        // The list the app ships with its shader cache (the shared one at build time), the last download of the shared
        // list, then this player's own.
        let s = crate::settings::get();
        let shipped = s.files.shader_cache.clone().or_else(|| crate::profile::data_subdir("shader_cache")).map(|d| d.join("pipelines.txt"));
        for p in [shipped, shared_path(), path()].into_iter().flatten() {
            if let Ok(text) = std::fs::read_to_string(&p) {
                l.add(&text);
            }
        }
        Mutex::new(l)
    })
}

/// Adds a pipeline the game drew with to the list (once).
pub fn record(e: Entry) {
    if !crate::settings::get().graphics.record_pipelines || !e.names_cache_stages() {
        return;
    }
    let mut l = list_state().lock().unwrap();
    if !l.seen.insert(e.clone()) {
        return;
    }
    if l.file.is_none() {
        let Some(p) = path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let new = !p.exists();
        match std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            Ok(mut f) => {
                if new {
                    let _ = writeln!(
                        f,
                        "{}",
                        header(
                            crate::game::title_id().unwrap_or(0),
                            crate::profile::main_build_id().unwrap_or("-")
                        )
                    );
                }
                l.file = Some(f);
            }
            Err(err) => {
                eprintln!("[!] Pipelines: {}: {err}", p.display());
                return;
            }
        }
    }
    let line = e.line();
    if let Some(f) = l.file.as_mut() {
        let _ = writeln!(f, "{line}");
    }
}

/// How the backend compiles listed entries (on a thread of their own).
pub type Compile = fn(Vec<Entry>);

static COMPILE: OnceLock<Compile> = OnceLock::new();

/// Hands the list's pipelines to `compile` (once, when the game first draws: the window origin and depth mode the
/// entries were recorded with are known by then).
pub fn precompile(compile: Compile) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = COMPILE.set(compile);
        if !crate::settings::get().graphics.precompile_pipelines {
            return;
        }
        if crate::settings::get().graphics.share_pipelines {
            std::thread::Builder::new()
                .name("pipe-share".into())
                .spawn(share)
                .expect("spawn pipeline share thread");
        }
        let entries = {
            let mut l = list_state().lock().unwrap();
            l.precompiling = true;
            std::mem::take(&mut l.entries)
        };
        queue(entries);
    });
}

/// Hands entries to the backend on a thread of their own.
fn queue(entries: Vec<Entry>) {
    let Some(&compile) = COMPILE.get() else { return };
    if entries.is_empty() {
        return;
    }
    std::thread::Builder::new().name("pipe-precompile".into()).spawn(move || compile(entries)).expect("spawn pipeline precompile thread");
}

/// Where the shared lists are published (<url>/<title id>.txt).
const FETCH_URL: &str = "https://github.com/nxporting/pipelines/releases/latest/download";

/// Downloads the shared list in the background (when it changed since the last download) and adds its new entries.
pub fn fetch() {
    let s = crate::settings::get();
    if !s.graphics.fetch_pipelines || !s.graphics.precompile_pipelines {
        return;
    }
    let (Some(title), Some(dest)) = (crate::game::title_id(), shared_path()) else { return };
    let url = format!("{}/{title:016x}.txt", s.graphics.fetch_pipelines_url.as_deref().unwrap_or(FETCH_URL));
    std::thread::Builder::new()
        .name("pipe-fetch".into())
        .spawn(move || {
            let tag_path = dest.with_extension("etag");
            let tag = std::fs::read_to_string(&tag_path).ok().filter(|_| dest.exists());
            let r = match request("GET", &url, None, tag.as_deref()) {
                Ok(r) => r,
                Err(e) => return println!("[!] Pipelines: no shared list ({e}); using the last one"),
            };
            if r.status == 304 {
                return println!("[+] Pipelines: shared list unchanged");
            }
            let text = String::from_utf8_lossy(&r.body).into_owned();
            let ours = text
                .lines()
                .next()
                .and_then(nxport_pipelines::parse_header)
                .is_some_and(|(t, _)| t == title);
            if !(200..300).contains(&r.status) || !ours {
                return println!("[!] Pipelines: no shared list (HTTP {})", r.status);
            }
            let tmp = dest.with_extension("download");
            if std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &dest)).is_ok() {
                match &r.etag {
                    Some(t) => drop(std::fs::write(&tag_path, t)),
                    None => drop(std::fs::remove_file(&tag_path)),
                }
            }
            let (new, queue_now) = {
                let mut l = list_state().lock().unwrap();
                let new = l.add(&text);
                (new, l.precompiling)
            };
            println!(
                "[+] Pipelines: shared list downloaded ({} entries, {} not listed before)",
                text.lines().filter(|l| l.starts_with("p1 ") || l.starts_with("p2 ")).count(),
                new.len()
            );
            if queue_now {
                queue(new);
            }
        })
        .expect("spawn pipeline fetch thread");
}

/// The shared list's submission endpoint.
const SHARE_URL: Option<&str> = Some("https://nxport-pipelines.greenlord.workers.dev/submit");
/// Entries per submission (the endpoint refuses more).
const SHARE_MAX: usize = 4000;

/// Sends the entries of this player's list not sent before (<list>.sent counts them) to the shared list.
fn share() {
    let s = crate::settings::get();
    let Some(url) = s.graphics.share_pipelines_url.as_deref().or(SHARE_URL) else {
        return;
    };
    let Some(list) = path() else { return };
    let sent_path = list.with_extension("sent");
    let Ok(text) = std::fs::read_to_string(&list) else { return };
    let mut sent: usize = std::fs::read_to_string(&sent_path).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    let lines: Vec<&str> = text.lines().filter(|l| Entry::parse(l).is_some()).collect();
    let head = header(crate::game::title_id().unwrap_or(0), crate::profile::main_build_id().unwrap_or("-"));
    while sent < lines.len() {
        let n = (lines.len() - sent).min(SHARE_MAX);
        let body = format!("{head}\n{}\n", lines[sent..sent + n].join("\n"));
        match request("POST", url, Some(body.as_bytes()), None)
            .and_then(|r| if (200..300).contains(&r.status) { Ok(()) } else { Err(format!("HTTP {}", r.status)) })
        {
            Ok(()) => {
                sent += n;
                let _ = std::fs::write(&sent_path, sent.to_string());
                println!("[+] Pipelines: shared {n}");
            }
            Err(e) => {
                println!("[!] Pipelines: sharing failed: {e}");
                return;
            }
        }
    }
}

struct Response {
    status: isize,
    body: Vec<u8>,
    etag: Option<String>,
}

/// An HTTP request (`body` as text/plain; `if_none_match`: the ETag of the copy we have); Err when no response came.
/// Windows: through curl.exe, which ships with Windows 10 1803 and later (the builder downloads with it too).
#[cfg(windows)]
fn request(method: &str, url: &str, body: Option<&[u8]>, if_none_match: Option<&str>) -> Result<Response, String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The body goes to a file of its own: stdout carries the headers, then the status code curl writes after them.
    let out = std::env::temp_dir().join(format!("nxport-http-{}-{:x}", std::process::id(), {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }));
    let mut c = std::process::Command::new("curl.exe");
    c.creation_flags(CREATE_NO_WINDOW)
        .args(["-sSL", "--max-time", "30", "-X", method, "-D", "-", "-w", "\n%{http_code}", "-o"])
        .arg(&out)
        .arg(url)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(tag) = if_none_match {
        c.args(["-H", &format!("If-None-Match: {tag}")]);
    }
    if body.is_some() {
        c.args(["-H", "Content-Type: text/plain", "--data-binary", "@-"]).stdin(std::process::Stdio::piped());
    }
    let mut child = c.spawn().map_err(|e| format!("curl.exe: {e}"))?;
    if let (Some(b), Some(mut stdin)) = (body, child.stdin.take()) {
        stdin.write_all(b).map_err(|e| format!("curl.exe: {e}"))?;
    }
    let o = child.wait_with_output().map_err(|e| format!("curl.exe: {e}"))?;
    let got = std::fs::read(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    let text = String::from_utf8_lossy(&o.stdout);
    let status: isize = text.lines().last().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    if !o.status.success() || status == 0 {
        return Err(format!("curl.exe: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    // The last header block's ETag (an interim 100 Continue comes first).
    let etag = text
        .split("\r\n\r\n")
        .filter(|b| b.starts_with("HTTP/"))
        .last()
        .and_then(|b| b.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("etag")).map(|(_, v)| v.trim().to_string())));
    Ok(Response { status, body: got, etag })
}

/// An HTTP request: none on this host.
#[cfg(not(any(windows, target_vendor = "apple")))]
fn request(_method: &str, _url: &str, _body: Option<&[u8]>, _if_none_match: Option<&str>) -> Result<Response, String> {
    Err("no HTTP client on this host".into())
}

/// An HTTP request (`body` as text/plain; `if_none_match`: the ETag of the copy we have); Err when no response came.
#[cfg(target_vendor = "apple")]
fn request(method: &str, url: &str, body: Option<&[u8]>, if_none_match: Option<&str>) -> Result<Response, String> {
    use objc2::rc::Retained;
    use objc2_foundation::{
        NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURLResponse, NSURLSession, NSURL,
    };
    let u = NSURL::URLWithString(&NSString::from_str(url)).ok_or("bad URL")?;
    let req = NSMutableURLRequest::requestWithURL(&u);
    req.setHTTPMethod(&NSString::from_str(method));
    if let Some(body) = body {
        req.setValue_forHTTPHeaderField(Some(&NSString::from_str("text/plain")), &NSString::from_str("Content-Type"));
        req.setHTTPBody(Some(&NSData::with_bytes(body)));
    }
    if let Some(tag) = if_none_match {
        req.setValue_forHTTPHeaderField(Some(&NSString::from_str(tag)), &NSString::from_str("If-None-Match"));
    }
    req.setTimeoutInterval(30.0);
    // The URL cache would answer our own If-None-Match: a 304 would come back as a 200 with its stored copy.
    req.setCachePolicy(objc2_foundation::NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
    type Done = (Option<Retained<NSData>>, Option<Retained<NSURLResponse>>, Option<Retained<NSError>>);
    let (tx, rx) = std::sync::mpsc::channel::<Done>();
    let tx = std::sync::Mutex::new(Some(tx));
    let handler = block2::RcBlock::new(move |data: *mut NSData, resp: *mut NSURLResponse, err: *mut NSError| {
        // SAFETY: the session passes retained-for-the-call objects or null.
        let done = unsafe { (Retained::retain(data), Retained::retain(resp), Retained::retain(err)) };
        if let Some(tx) = tx.lock().unwrap().take() {
            let _ = tx.send(done);
        }
    });
    // SAFETY: the handler matches the completion handler's signature.
    let task = unsafe { NSURLSession::sharedSession().dataTaskWithRequest_completionHandler(&req, &handler) };
    task.resume();
    let (data, resp, err) = rx.recv().map_err(|_| "no response")?;
    if let Some(e) = err {
        return Err(e.localizedDescription().to_string());
    }
    let resp = resp.and_then(|r| r.downcast::<NSHTTPURLResponse>().ok()).ok_or("no HTTP response")?;
    let etag = resp.valueForHTTPHeaderField(&NSString::from_str("ETag")).map(|t| t.to_string());
    Ok(Response { status: resp.statusCode(), body: data.map(|d| d.to_vec()).unwrap_or_default(), etag })
}

// What the shader progress bar shows (host/overlay/perf_stats.rs draw_shader_progress), the same on every backend: the listed
// pipelines handed to the backend and done, the shader stages being translated because the cache lacks them, and
// whether the frame just presented skipped draws because their pipeline was still compiling (the picture is then
// missing parts, or black at the start).
static LISTED_TOTAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LISTED_DONE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STAGES_TOTAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STAGES_DONE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static SKIPPED_DRAWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// Pipelines the backend makes while the game runs, for draws the list did not cover (made in place, or by asynchronous
// compilation). Counted from the start of a run of frames that compile them, and cleared when one presents with none
// made and none outstanding.
static RUNTIME_TOTAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static RUNTIME_DONE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static RUNTIME_THIS_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The backend started making a pipeline a draw or dispatch needs (in place, or queued for asynchronous compilation).
pub fn runtime_pipeline_started() {
    RUNTIME_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    RUNTIME_THIS_FRAME.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A pipeline runtime_pipeline_started counted is made (or failed).
pub fn runtime_pipeline_done() {
    RUNTIME_DONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    RUNTIME_THIS_FRAME.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The backend took `n` more listed pipelines to make.
pub fn listed_queued(n: usize) {
    LISTED_TOTAL.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

/// A listed pipeline left the list before it was made (a draw now waits for it; it is made as a draw's).
pub fn listed_unqueued() {
    LISTED_TOTAL.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
}

/// The backend finished one listed pipeline (made, failed, or found already made).
pub fn listed_done() {
    LISTED_DONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// A shader stage the cache lacks was queued for translation.
pub fn stage_queued() {
    STAGES_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// A queued stage translation finished (translated or failed).
pub fn stage_done() {
    STAGES_DONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Whether listed pipelines or stage translations are still outstanding (non-consuming, unlike take_frame_progress):
/// the startup indicator uses it to drive the compile overlay before the game's first present.
pub fn compiling() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    LISTED_DONE.load(Relaxed) + STAGES_DONE.load(Relaxed) < LISTED_TOTAL.load(Relaxed) + STAGES_TOTAL.load(Relaxed)
}

/// A draw was skipped because its pipeline is still compiling (asynchronous shader compilation).
pub fn draw_skipped_compiling() {
    SKIPPED_DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// At a present: Some while the picture waits on shaders, that is while listed pipelines are still to make, stages to
/// translate (draws wait for them or are skipped: a first launch shows little but black for minutes) or pipelines are
/// being made at run time (a new course or area: frames wait for them, or skip their draws), or the frame
/// skipped draws for other compiling pipelines (the count starts again); with (done, total) of both together then.
pub fn take_frame_progress() -> Option<Option<(usize, usize)>> {
    use std::sync::atomic::Ordering::Relaxed;
    let skipped = SKIPPED_DRAWS.swap(0, Relaxed) > 0;
    let done = LISTED_DONE.load(Relaxed) + STAGES_DONE.load(Relaxed);
    let total = LISTED_TOTAL.load(Relaxed) + STAGES_TOTAL.load(Relaxed);
    // Pipelines made while the game runs: compiling while this frame made some or some are still being made.
    let made_now = RUNTIME_THIS_FRAME.swap(false, Relaxed);
    let (rt_done, rt_total) = (RUNTIME_DONE.load(Relaxed), RUNTIME_TOTAL.load(Relaxed));
    let runtime = made_now || rt_done < rt_total;
    if !runtime {
        // The run is over: its counts go (less what was counted since they were read).
        RUNTIME_DONE.fetch_sub(rt_done, Relaxed);
        RUNTIME_TOTAL.fetch_sub(rt_total, Relaxed);
    }
    // The listed ones' counts only while some are left: done, they would swamp a few made at run time.
    let now = match (done < total, runtime) {
        (true, true) => Some((done + rt_done, total + rt_total)),
        (true, false) => Some((done, total)),
        (false, true) => Some((rt_done, rt_total)),
        (false, false) => None,
    };
    let listed = shown_progress(now);
    (skipped || listed.is_some()).then_some(listed)
}

/// The progress line appears from the first frame anything compiles (the user asked for every stall to show) and stays
/// at least SHOW_FOR: a lone compile would otherwise flash it for a frame, too briefly to read.
fn shown_progress(now_compiling: Option<(usize, usize)>) -> Option<(usize, usize)> {
    use std::time::{Duration, Instant};
    const SHOW_FOR: Duration = Duration::from_secs(1);
    struct Shown {
        until: Option<Instant>,
        last: (usize, usize),
    }
    static S: std::sync::Mutex<Shown> = std::sync::Mutex::new(Shown { until: None, last: (0, 0) });
    let mut s = S.lock().unwrap();
    let now = Instant::now();
    match now_compiling {
        Some(p) => {
            s.last = p;
            s.until = Some(now + SHOW_FOR);
            Some(p)
        }
        None => {
            // Finished while shown: the final count stays up a moment.
            match s.until {
                Some(u) if now < u => Some((s.last.1, s.last.1)),
                _ => None,
            }
        }
    }
}
