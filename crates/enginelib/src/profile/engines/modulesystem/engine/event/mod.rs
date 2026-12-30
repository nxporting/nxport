// engine::event: the events the game plays (flowcharts, timelines, movies), named by EventSetting rows.

#[path = "EventMgr.rs"]
pub mod event_mgr;
#[path = "EventSetting.rs"]
pub mod event_setting;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod event_flow;
