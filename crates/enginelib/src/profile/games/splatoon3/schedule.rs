// The game's online schedules: battle stages and rules, Salmon Run shifts, the season and the Splatfest, which its
// schedule job (spl's network data update: schedule, fest keys, delivery cache, fest resources) takes from two
// network clients: the schedule client and the fest client. With a schedule file (system.schedule_file) the clients
// answer their requests from the file, filling what their parsers fill from the server's answers, and the boot
// sequence runs the job as it does when connected; the fest's content (the packs the job mounts) comes from the
// delivery cache (horizon/bcat): <region>-default/files/ with summary.yml and the packs base / bh / wa / wb / wc as
// <name>.pack.zs.enc, zstd-compressed SARC archives (unencrypted: the key request answers with no keys).
//
// The file (TOML; times in POSIX seconds):
//   [[vs]]                     battle schedule entries, at least five, the first covering now
//   start, end
//   regular = [stage, stage]
//   bankara = [[rule, stage, stage], [rule, stage, stage]]
//   x = [rule, stage, stage]
//   league = [rule, stage, stage]
//   league_id = n              (optional)
//   [[coop]]                   Salmon Run shifts, three from now
//   start, end, stage, weapons = [w, w, w, w], gear = "Head" | "Clothes" | "Shoes", gear_id, boss (optional)
//   [season]                   the season covering now (SeasonInfo's Id)
//   id, start, end
//   [fest]                     optional, the names of the game's fest schedule (spl__FestDevSchedule)
//   FestId, FestInfo, Revision (as the delivery cache's summary.yml has them)
//   AnnounceTime, StartTime, IntermediateTime, EndTime, ResultTime
//   WinPoints = [4 x i32], Results = [[5 x f32] x 3] (per team, in the order the server sends them; optional)
//   IntermediateResult = { WinTeam = n }, FinalResult = { WinTeam = n }   (0, 1, 2: team A, B, C; optional)

use serde::Deserialize;

use crate::profile::given::Given;

/// Where a version keeps it (main + offset).
pub struct At {
    /// The fest client's vtable slots and methods: ready (has a service client), request (the fest schedule),
    /// key request (the fest's decryption keys).
    pub fest_ready: (usize, usize),
    pub fest_request: (usize, usize),
    pub fest_key_request: (usize, usize),
    /// The schedule client's vtable slots and methods: ready, request.
    pub schedule_ready: (usize, usize),
    pub schedule_request: (usize, usize),
    /// The boot sequence's WaitSchedule enter, where it checks the online connection (the words expected there), and
    /// its path that starts the job.
    pub wait_schedule: usize,
    pub wait_schedule_code: [u32; 7],
    pub wait_schedule_start: usize,
    /// The match-type enum's value table (GOT slot): Salmon Run shifts are stored by their index in it.
    pub match_types: usize,
    /// PosixTime -> CalendarTime (the shift id is its start as yyyymmddhhmmss).
    pub to_calendar: usize,
}

pub static AT: Given<At> = Given::new();

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    vs: Vec<Vs>,
    #[serde(default)]
    coop: Vec<Coop>,
    season: Option<Season>,
    fest: Option<Fest>,
}

#[derive(Deserialize)]
struct Vs {
    start: i64,
    end: i64,
    regular: [i32; 2],
    bankara: [[i32; 3]; 2],
    x: [i32; 3],
    league: [i32; 3],
    #[serde(default)]
    league_id: i32,
}

#[derive(Deserialize)]
struct Coop {
    start: i64,
    end: i64,
    stage: i32,
    #[serde(default)]
    boss: i32,
    weapons: [i32; 4],
    gear: Option<String>,
    #[serde(default)]
    gear_id: i32,
}

#[derive(Deserialize)]
struct Season {
    id: u32,
    start: i64,
    end: i64,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct Fest {
    FestId: String,
    FestInfo: String,
    #[serde(default)]
    Revision: String,
    AnnounceTime: i64,
    StartTime: i64,
    IntermediateTime: i64,
    EndTime: i64,
    ResultTime: i64,
    #[serde(default)]
    TricolorStages: i32,
    #[serde(default)]
    WinPoints: [i32; 4],
    #[serde(default)]
    Results: [[f32; 5]; 3],
    IntermediateResult: Option<FestResult>,
    FinalResult: Option<FestResult>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct FestResult {
    WinTeam: i32,
}

fn file() -> Option<&'static File> {
    static F: std::sync::OnceLock<Option<File>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let path = crate::settings::try_get()?.system.schedule_file.as_ref()?;
        let text = std::fs::read_to_string(path).map_err(|e| eprintln!("[!] schedule file {}: {e}", path.display())).ok()?;
        toml::from_str(&text).map_err(|e| eprintln!("[!] schedule file {}: {e}", path.display())).ok()
    })
    .as_ref()
}

// Game memory writes: the clients' members as their parsers set them.
unsafe fn w<T>(addr: usize, v: T) {
    (addr as *mut T).write_unaligned(v)
}

unsafe fn r<T: Copy>(addr: usize) -> T {
    (addr as *const T).read_unaligned()
}

/// A sead::FixedSafeString at `obj` (buffer pointer +8, capacity +0x10) set to `s`.
unsafe fn set_string(obj: usize, s: &str) {
    let buf: usize = r(obj + 8);
    let cap: i32 = r(obj + 0x10);
    if buf == 0 || cap <= 0 {
        return;
    }
    let n = s.len().min(cap as usize - 1);
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf as *mut u8, n);
    w(buf + n, 0u8);
}

fn in_main(offset: usize) -> usize {
    crate::guest::loader::main_base() + offset
}

// The fest client (Splatoon 3 1.0.0 vtable main+0x565bd30): FixedSafeStrings at +0x70 (fest id), +0x98 (resource
// id), +0xd0 (revision); times +0x128..+0x148; +0x150 tricolor stage count; win points +0x15c; per-team results from
// +0x16c (0x18 apart); status +0x60 (1 answered, 2 failed); +0x65 a request under way.

unsafe extern "C" fn fest_ready(_client: usize) -> bool {
    true
}

unsafe extern "C" fn fest_request(client: usize) -> bool {
    let f = file().and_then(|f| f.fest.as_ref());
    set_string(client + 0x70, f.map_or("", |f| &f.FestId));
    set_string(client + 0x98, f.map_or("", |f| &f.FestInfo));
    set_string(client + 0xd0, f.map_or("", |f| &f.Revision));
    let times = f.map_or([0; 5], |f| [f.AnnounceTime, f.StartTime, f.IntermediateTime, f.EndTime, f.ResultTime]);
    for (k, t) in times.iter().enumerate() {
        w(client + 0x128 + 8 * k, *t);
    }
    w(client + 0x150, f.map_or(0, |f| f.TricolorStages));
    for (k, p) in f.map_or([0; 4], |f| f.WinPoints).iter().enumerate() {
        w(client + 0x15c + 4 * k, *p);
    }
    for (team, values) in f.map_or([[0.0; 5]; 3], |f| f.Results).iter().enumerate() {
        for (k, v) in values.iter().enumerate() {
            w(client + 0x16c + 0x18 * team + 4 * k, *v);
        }
    }
    w(client + 0x65, 0u8);
    w(client + 0x60, 1u32);
    true
}

/// The fest's decryption keys: none (the delivery cache's packs are not encrypted); with them come the winning teams
/// (+0x154 at the intermediate, +0x158 at the end; -1 none), which pick the result pack when there is no key.
unsafe extern "C" fn fest_key_request(client: usize, _fest_id: usize) -> bool {
    let f = file().and_then(|f| f.fest.as_ref());
    w(client + 0x154, f.and_then(|f| f.IntermediateResult.as_ref()).map_or(-1, |r| r.WinTeam));
    w(client + 0x158, f.and_then(|f| f.FinalResult.as_ref()).map_or(-1, |r| r.WinTeam));
    w(client + 0x60, 1u32);
    true
}

// The schedule client (vtable main+0x565ca38): twelve battle entries of 0x60 bytes from +0x50, ten shifts of 200 bytes
// from +0x4d0, the season entry at +0xca0; statuses +0x12f4 (battles), +0x12f8 (shifts), +0x12fc (season) and
// +0x12f0 (all): 2 answered, 3 failed.

unsafe extern "C" fn schedule_ready(_client: usize) -> bool {
    true
}

unsafe extern "C" fn schedule_request(client: usize) {
    let Some(f) = file() else {
        w(client + 0x12f0, 3u32);
        return;
    };
    let a = AT.get().unwrap();
    for i in 0..12 {
        let e = client + 0x50 + i * 0x60;
        for (o, v) in [(0x10, 0xffff_ffff_0000_0000u64), (0x18, 0xffff_ffff), (0x20, u64::MAX), (0x28, 0xffff_ffff_0000_0000), (0x30, 0xffff_ffff), (0x38, u64::MAX), (0x40, 0xffff_ffff_0000_0000), (0x48, u64::MAX)] {
            w(e + o, v);
        }
        w(e + 0x50, 0u8);
        let Some(v) = f.vs.get(i) else { continue };
        w(e, v.start);
        w(e + 8, v.end);
        w(e + 0x14, v.regular);
        w(e + 0x1c, v.bankara[0]);
        w(e + 0x28, v.bankara[1]);
        w(e + 0x34, v.x);
        w(e + 0x40, v.league);
        w(e + 0x4c, v.league_id);
        w(e + 0x50, 1u8);
    }
    let vs_ok = f.vs.len() > 4 && f.vs.iter().all(|v| v.bankara.iter().chain([&v.x, &v.league]).all(|s| (1..=4).contains(&s[0])));

    // A shift's match type is stored as its index in the game's match-type values (Coop = 9).
    let table: usize = r(in_main(a.match_types));
    let (count, values): (u32, usize) = (r(table), r(table + 8));
    let coop_index = (0..count).find(|&k| r::<i32>(values + 4 * k as usize) == 9);
    for i in 0..10 {
        let e = client + 0x4d0 + i * 200;
        w(e + 0xb8, 0u8);
        let (Some(c), Some(index)) = (f.coop.get(i), coop_index) else { continue };
        w(e, c.start);
        w(e + 8, c.end);
        w(e + 0x10, c.stage);
        w(e + 0x14, c.boss);
        w(e + 0x18, c.weapons);
        w(e + 0x28, index);
        let gear = match c.gear.as_deref() {
            Some("Head") => 1u32,
            Some("Clothes") => 2,
            Some("Shoes") => 3,
            _ => 0,
        };
        w(e + 0x30, 0u64);
        w(e + 0x38, gear);
        w(e + 0x3c, c.gear_id);
        w(e + 0x40, 1u8);
        for o in [0x48, 0x60, 0x78] {
            w(e + o, 0u64);
            w(e + o + 8, 0xffff_ffff_0000_0000u64);
            w(e + o + 0x10, 0u8);
        }
        let mut cal = [0u32; 8];
        let posix = c.start;
        crate::guest::call(in_main(a.to_calendar), &[&raw const posix as u64, cal.as_mut_ptr() as u64]);
        let id = format!("{}{:02}{:02}{:02}{:02}{:02}", cal[0], cal[1], cal[2], cal[4], cal[5], cal[6]);
        set_string(e + 0x90, &id);
        w(e + 0xb8, 1u8);
    }
    let coop_ok = coop_index.is_some() || f.coop.is_empty();

    w(client + 0xcb8, 0u8);
    if let Some(s) = &f.season {
        w(client + 0xca0, s.start);
        w(client + 0xca8, s.end);
        w(client + 0xcb0, s.id);
        w(client + 0xcb4, 0u32);
        w(client + 0xcb8, 1u8);
    }
    let status = |ok: bool| if ok { 2u32 } else { 3 };
    let (vs, coop, season) = (status(vs_ok), status(coop_ok), status(f.season.is_some()));
    w(client + 0x12f4, vs);
    w(client + 0x12f8, coop);
    w(client + 0x12fc, season);
    w(client + 0x12f0, if vs == 2 && coop == 2 && season == 2 { 2 } else { 3 });
}

/// With a schedule file: the clients answer from it and the boot sequence runs the job.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    let Some(a) = AT.get() else { return };
    if file().is_none() {
        return;
    }
    let overrides = [
        (a.fest_ready, crate::hle!(fest_ready(_))),
        (a.fest_request, crate::hle!(fest_request(_))),
        (a.fest_key_request, crate::hle!(fest_key_request(_, _))),
        (a.schedule_ready, crate::hle!(schedule_ready(_))),
        (a.schedule_request, crate::hle!(schedule_request(_))),
    ];
    let mut made = Vec::new();
    for ((slot, method), f) in overrides {
        match crate::guest::hook::Override::new(base, mem_space, slot, method, f) {
            Ok(o) => made.push(o),
            Err(e) => return println!("[!] schedule: vtable slot main+{slot:#x}: {e}"),
        }
    }
    // WaitSchedule starts the job (as when connected): mov x19, x0; the game's own two words loading its save manager
    // into x20 (same code page); b start.
    let at = a.wait_schedule;
    let to_start = ((a.wait_schedule_start as i64 - (at + 12) as i64) >> 2) as u32 & 0x03ff_ffff;
    let code = [0xaa00_03f3, a.wait_schedule_code[5], a.wait_schedule_code[6], 0x1400_0000 | to_start];
    let site = (base + at) as *mut u32;
    if (0..7).any(|k| std::ptr::read(site.add(k)) != a.wait_schedule_code[k]) {
        return println!("[!] schedule: WaitSchedule main+{at:#x}: unexpected code");
    }
    for (k, word) in code.iter().enumerate() {
        std::ptr::write(site.add(k), *word);
    }
    crate::platform::os::flush_icache(site as usize, code.len() * 4);
    for o in &made {
        o.set(true);
    }
    println!("[+] schedule: online schedules from the schedule file");
}
