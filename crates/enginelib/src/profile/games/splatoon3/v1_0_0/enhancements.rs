// What nxport's options change: the frame rate, the picture's shape and size, the online schedules. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::games::splatoon3;
use crate::profile::libs;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    // The 3D buffer's size: gsys::SystemTask's static (main+0x5999df8, the one createResource's caller at main+0x3d9f458
    // reads) with the base size at +0x388, and the GPUStressAnalyzer in the object main+0x59994d8 holds (analyzer = object
    // +0x50; flags +0x1c, current context +0x18, count +8, entries +0x10 of 0x588 bytes, frame scale +0x28 in each), as
    // gsys::RenderBufferContext::update (main+0x3796c28) multiplies the buffer by it.
    splatoon3::RENDER_SIZE_AT.give(splatoon3::RenderSizeAt {
        task: 0x5999df8,
        base_size: 0x388,
        stress: 0x59994d8,
        analyzer: 0x50,
        analyzer_flags: 0x1c,
        analyzer_current: 0x18,
        analyzer_count: 0x8,
        analyzer_entries: 0x10,
        entry_size: 0x588,
        entry_scale: 0x28,
    });
    // The half-rate request (gsys::SystemTask +0x458 bit 0) is copied into the framework's +0x222 bit 0 by the task's pre-calc
    // (main+0x37a288c); the call before the copy is the framework's type check.
    splatoon3::enhancements::frame_rate::AT.give(splatoon3::enhancements::frame_rate::At {
        before_copy: 0x37a2a8c,
        before_copy_code: [0xf940_0108, 0xf946_3c21, 0xd63f_0100],
        task: 0x5999df8,
        request: 0x458,
    });
    splatoon3::enhancements::frame_rate::install(base, mem_space);
    // nn::ui2d as TotK's (pane name +0xb0) with a pane's size after its scale; the layout calculations: the library's
    // nn::ui2d::Layout::Calculate (main+0x38dc6f8) and the game's layout class's (main+0x858dc0), after their prologue.
    libs::nn_ui2d::layout::AT.give(libs::nn_ui2d::layout::At {
        layout_root: 0x18,
        layout_name: 0x30,
        layout_size: 0x28,
        pane_translate: 0x30,
        pane_scale: 0x48,
        pane_flags: 0x58,
        pane_name: 0xb0,
        pane_children: 0x20,
        pane_size: Some(0x50),
        anim_list: None,
    });
    libs::nn_ui2d::screen_shape::EDGES.give(splatoon3::enhancements::hud::EDGES);
    libs::nn_ui2d::screen_shape::install(base, mem_space, &libs::nn_ui2d::screen_shape::Sites { library: 0x38dc70c, game: 0x858dd4 });
    // The online schedules' two network clients (Splatoon 3 1.0.0): the fest client, vtable main+0x565bd30 (+0x88
    // ready, +0x98 fest schedule request, +0xa8 key request), and the schedule client, vtable main+0x565ca38 (+0x38
    // ready, +0x40 request); SplBoot's WaitSchedule enter main+0x2c79714 checks the connection at main+0x2c79724 and
    // starts the schedule job at main+0x2c79774; the match-type values (GOT main+0x5794ba0); PosixTime to calendar
    // time main+0x358e2ac.
    splatoon3::enhancements::schedule::AT.give(splatoon3::enhancements::schedule::At {
        fest_ready: (0x565bdb8, 0x296fee0),
        fest_request: (0x565bdc8, 0x296ef48),
        fest_key_request: (0x565bdd8, 0x296f35c),
        schedule_ready: (0x565ca70, 0x2987d54),
        schedule_request: (0x565ca78, 0x2986850),
        wait_schedule: 0x2c79724,
        wait_schedule_code: [0xf940_1808, 0xaa00_03f3, 0xb940_8108, 0x7100_051f, 0x5400_0421, 0xf001_58d4, 0xf940_7e94],
        wait_schedule_start: 0x2c79774,
        match_types: 0x5794ba0,
        to_calendar: 0x358e2ac,
        // The fest client: FixedSafeStrings at +0x70 (fest id), +0x98 (resource id), +0xd0 (revision); times +0x128..+0x148
        // (8 apart); +0x150 tricolor stage count; win points +0x15c; per-team results from +0x16c (0x18 apart); winning
        // teams +0x154 (intermediate), +0x158 (end); status +0x60; +0x65 a request under way.
        fest: splatoon3::enhancements::schedule::FestClient {
            fest_id: 0x70,
            resource_id: 0x98,
            revision: 0xd0,
            times: 0x128,
            time_size: 8,
            tricolor_stages: 0x150,
            win_points: 0x15c,
            results: 0x16c,
            result_team_size: 0x18,
            intermediate_win: 0x154,
            final_win: 0x158,
            status: 0x60,
            status_answered: 1,
            request_under_way: 0x65,
        },
        // The schedule client: twelve battle entries of 0x60 bytes from +0x50, ten shifts of 200 bytes from +0x4d0, the
        // season at +0xca0; statuses +0x12f4 (battles), +0x12f8 (shifts), +0x12fc (season), +0x12f0 (all). Salmon Run is
        // match type 9; reward gear kinds 1 head, 2 clothes, 3 shoes. Members as the request methods main+0x2986850 and
        // main+0x296ef48 fill them.
        schedule: splatoon3::enhancements::schedule::ScheduleClient {
            vs: splatoon3::enhancements::schedule::Entries { first: 0x50, size: 0x60, count: 12 },
            coop: splatoon3::enhancements::schedule::Entries { first: 0x4d0, size: 200, count: 10 },
            vs_entry: splatoon3::enhancements::schedule::VsEntry {
                start: 0,
                end: 8,
                regular: 0x14,
                bankara: [0x1c, 0x28],
                x: 0x34,
                league: 0x40,
                league_id: 0x4c,
                used: 0x50,
                unused: &[
                    (0x10, 0xffff_ffff_0000_0000),
                    (0x18, 0xffff_ffff),
                    (0x20, u64::MAX),
                    (0x28, 0xffff_ffff_0000_0000),
                    (0x30, 0xffff_ffff),
                    (0x38, u64::MAX),
                    (0x40, 0xffff_ffff_0000_0000),
                    (0x48, u64::MAX),
                ],
            },
            coop_entry: splatoon3::enhancements::schedule::CoopEntry {
                start: 0,
                end: 8,
                stage: 0x10,
                boss: 0x14,
                weapons: 0x18,
                match_type: 0x28,
                cleared: 0x30,
                gear_kind: 0x38,
                gear_id: 0x3c,
                used: 0x40,
                records: [0x48, 0x60, 0x78],
                record_unused: 0xffff_ffff_0000_0000,
                id: 0x90,
                valid: 0xb8,
                gear_kinds: [1, 2, 3],
            },
            coop_type: 9,
            season_start: 0xca0,
            season_end: 0xca8,
            season_id: 0xcb0,
            season_cleared: 0xcb4,
            season_valid: 0xcb8,
            status_vs: 0x12f4,
            status_coop: 0x12f8,
            status_season: 0x12fc,
            status_all: 0x12f0,
        },
    });
    splatoon3::enhancements::schedule::install(base, mem_space);
}
