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
    pub fest: FestClient,
    pub schedule: ScheduleClient,
}

/// The fest client's members (offsets in the client), as its parsers set them.
pub struct FestClient {
    /// FixedSafeStrings: the fest id, the resource id, the revision.
    pub fest_id: usize,
    pub resource_id: usize,
    pub revision: usize,
    /// The five times, announce to result, each `time_size` after the last.
    pub times: usize,
    pub time_size: usize,
    pub tricolor_stages: usize,
    /// Four win points (i32).
    pub win_points: usize,
    /// Per team: five f32 results, `result_team_size` apart.
    pub results: usize,
    pub result_team_size: usize,
    /// The winning teams at the intermediate and at the end (i32, -1 none).
    pub intermediate_win: usize,
    pub final_win: usize,
    /// The status (1 answered, 2 failed) and the flag of a request under way.
    pub status: usize,
    pub status_answered: u32,
    pub request_under_way: usize,
}

/// The schedule client's members: its battle entries, shifts and season, and the statuses of each part and of all
/// (2 answered, 3 failed).
pub struct ScheduleClient {
    pub vs: Entries,
    pub coop: Entries,
    pub vs_entry: VsEntry,
    pub coop_entry: CoopEntry,
    /// The match-type value of Salmon Run.
    pub coop_type: i32,
    pub season_start: usize,
    pub season_end: usize,
    pub season_id: usize,
    /// A word cleared with the season (u32), and its in-use byte.
    pub season_cleared: usize,
    pub season_valid: usize,
    pub status_vs: usize,
    pub status_coop: usize,
    pub status_season: usize,
    pub status_all: usize,
}

/// A client's array of entries: where the first is, how big each is and how many there are.
pub struct Entries {
    pub first: usize,
    pub size: usize,
    pub count: usize,
}

/// A battle entry: start, end (i64), the regular stages ([i32; 2]), two bankara rows and the x and league rows ([i32; 3]),
/// the league id, an in-use byte; and the words an unused entry holds (offset, value).
pub struct VsEntry {
    pub start: usize,
    pub end: usize,
    pub regular: usize,
    pub bankara: [usize; 2],
    pub x: usize,
    pub league: usize,
    pub league_id: usize,
    pub used: usize,
    pub unused: &'static [(usize, u64)],
}

/// A shift: start, end (i64), stage, boss, weapons ([i32; 4]), the index in the match-type values, a word cleared before
/// the reward gear's kind and id, an in-use byte, the three records after it (a word, then the unused marker at +8 and a
/// byte at +0x10), the id string and its valid byte.
pub struct CoopEntry {
    pub start: usize,
    pub end: usize,
    pub stage: usize,
    pub boss: usize,
    pub weapons: usize,
    pub match_type: usize,
    pub cleared: usize,
    pub gear_kind: usize,
    pub gear_id: usize,
    pub used: usize,
    pub records: [usize; 3],
    pub record_unused: u64,
    pub id: usize,
    pub valid: usize,
    /// The reward gear kinds: head, clothes, shoes.
    pub gear_kinds: [u32; 3],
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

unsafe extern "C" fn fest_ready(_client: usize) -> bool {
    true
}

unsafe extern "C" fn fest_request(client: usize) -> bool {
    let a = &AT.get().unwrap().fest;
    let f = file().and_then(|f| f.fest.as_ref());
    set_string(client + a.fest_id, f.map_or("", |f| &f.FestId));
    set_string(client + a.resource_id, f.map_or("", |f| &f.FestInfo));
    set_string(client + a.revision, f.map_or("", |f| &f.Revision));
    let times = f.map_or([0; 5], |f| [f.AnnounceTime, f.StartTime, f.IntermediateTime, f.EndTime, f.ResultTime]);
    for (k, t) in times.iter().enumerate() {
        w(client + a.times + a.time_size * k, *t);
    }
    w(client + a.tricolor_stages, f.map_or(0, |f| f.TricolorStages));
    for (k, p) in f.map_or([0; 4], |f| f.WinPoints).iter().enumerate() {
        w(client + a.win_points + 4 * k, *p);
    }
    for (team, values) in f.map_or([[0.0; 5]; 3], |f| f.Results).iter().enumerate() {
        for (k, v) in values.iter().enumerate() {
            w(client + a.results + a.result_team_size * team + 4 * k, *v);
        }
    }
    w(client + a.request_under_way, 0u8);
    w(client + a.status, a.status_answered);
    true
}

/// The fest's decryption keys: none (the delivery cache's packs are not encrypted); with them come the winning teams
/// (-1 none), which pick the result pack when there is no key.
unsafe extern "C" fn fest_key_request(client: usize, _fest_id: usize) -> bool {
    let a = &AT.get().unwrap().fest;
    let f = file().and_then(|f| f.fest.as_ref());
    w(client + a.intermediate_win, f.and_then(|f| f.IntermediateResult.as_ref()).map_or(-1, |r| r.WinTeam));
    w(client + a.final_win, f.and_then(|f| f.FinalResult.as_ref()).map_or(-1, |r| r.WinTeam));
    w(client + a.status, a.status_answered);
    true
}

unsafe extern "C" fn schedule_ready(_client: usize) -> bool {
    true
}

unsafe extern "C" fn schedule_request(client: usize) {
    let a = AT.get().unwrap();
    let s = &a.schedule;
    let Some(f) = file() else {
        w(client + s.status_all, 3u32);
        return;
    };
    for i in 0..s.vs.count {
        let e = client + s.vs.first + i * s.vs.size;
        let v = &s.vs_entry;
        for &(o, word) in v.unused {
            w(e + o, word);
        }
        w(e + v.used, 0u8);
        let Some(row) = f.vs.get(i) else { continue };
        w(e + v.start, row.start);
        w(e + v.end, row.end);
        w(e + v.regular, row.regular);
        w(e + v.bankara[0], row.bankara[0]);
        w(e + v.bankara[1], row.bankara[1]);
        w(e + v.x, row.x);
        w(e + v.league, row.league);
        w(e + v.league_id, row.league_id);
        w(e + v.used, 1u8);
    }
    let vs_ok = f.vs.len() > 4 && f.vs.iter().all(|v| v.bankara.iter().chain([&v.x, &v.league]).all(|s| (1..=4).contains(&s[0])));

    // A shift's match type is stored as its index in the game's match-type values.
    let table: usize = r(in_main(a.match_types));
    let (count, values): (u32, usize) = (r(table), r(table + 8));
    let coop_index = (0..count).find(|&k| r::<i32>(values + 4 * k as usize) == s.coop_type);
    let c = &s.coop_entry;
    for i in 0..s.coop.count {
        let e = client + s.coop.first + i * s.coop.size;
        w(e + c.valid, 0u8);
        let (Some(row), Some(index)) = (f.coop.get(i), coop_index) else { continue };
        w(e + c.start, row.start);
        w(e + c.end, row.end);
        w(e + c.stage, row.stage);
        w(e + c.boss, row.boss);
        w(e + c.weapons, row.weapons);
        w(e + c.match_type, index);
        let gear = match row.gear.as_deref() {
            Some("Head") => c.gear_kinds[0],
            Some("Clothes") => c.gear_kinds[1],
            Some("Shoes") => c.gear_kinds[2],
            _ => 0,
        };
        w(e + c.cleared, 0u64);
        w(e + c.gear_kind, gear);
        w(e + c.gear_id, row.gear_id);
        w(e + c.used, 1u8);
        for o in c.records {
            w(e + o, 0u64);
            w(e + o + 8, c.record_unused);
            w(e + o + 0x10, 0u8);
        }
        let mut cal = [0u32; 8];
        let posix = row.start;
        crate::guest::call(in_main(a.to_calendar), &[&raw const posix as u64, cal.as_mut_ptr() as u64]);
        let id = format!("{}{:02}{:02}{:02}{:02}{:02}", cal[0], cal[1], cal[2], cal[4], cal[5], cal[6]);
        set_string(e + c.id, &id);
        w(e + c.valid, 1u8);
    }
    let coop_ok = coop_index.is_some() || f.coop.is_empty();

    w(client + s.season_valid, 0u8);
    if let Some(se) = &f.season {
        w(client + s.season_start, se.start);
        w(client + s.season_end, se.end);
        w(client + s.season_id, se.id);
        w(client + s.season_cleared, 0u32);
        w(client + s.season_valid, 1u8);
    }
    let status = |ok: bool| if ok { 2u32 } else { 3 };
    let (vs, coop, season) = (status(vs_ok), status(coop_ok), status(f.season.is_some()));
    w(client + s.status_vs, vs);
    w(client + s.status_coop, coop);
    w(client + s.status_season, season);
    w(client + s.status_all, if vs == 2 && coop == 2 && season == 2 { 2 } else { 3 });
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
