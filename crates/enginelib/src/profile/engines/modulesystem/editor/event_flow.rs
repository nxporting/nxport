// The Event flow window: the game's events (EventSetting rows), the flowchart of the one chosen read from its .bfevfl
// (actors, entry points, the events an entry point runs), and Start, which asks EventMgr for the event as the game's own
// sequence node does.

use std::collections::BTreeMap;
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, OnceLock};

use dear_imgui_rs::Ui;

use super::byml::Byml;
use super::node_graph::{self, GLink, GNode, Graph, Tone};
use crate::profile::engines::modulesystem::engine::event::event_mgr::EventMgr;
use crate::profile::libs::evfl::{self, Flowchart, Kind};

/// An EventSetting row: what plays when the event is asked for.
#[derive(Clone)]
pub struct Setting {
    pub name: String,
    /// The flowchart file's source name ("Work/Event/EventFlow/<file>.evfc") and its entry point.
    pub flowchart: String,
    pub entry_point: String,
    /// "Timeline", "Movie" or none (a flowchart), and the timeline / movie it plays.
    pub file_type: String,
    pub timeline: String,
    pub movie: String,
}

#[derive(Default)]
struct State {
    settings: Option<Result<Vec<Setting>, String>>,
    asked_settings: Option<Receiver<Result<Vec<Setting>, String>>>,
    filter: String,
    chosen: Option<usize>,
    /// The chosen event's flowchart file, as read.
    flowchart: Option<(String, Result<Vec<Flowchart>, String>)>,
    asked_flowchart: Option<Receiver<(String, Result<Vec<Flowchart>, String>)>>,
    entry_point: usize,
    status: String,
    /// Whether the flowchart is listed as text instead of drawn.
    as_text: bool,
    asked_start: Option<Receiver<String>>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// The EventSetting table's rows (RSDB/EventSetting.<version>.rstbl.byml). On the game's thread.
pub fn settings() -> Result<Vec<Setting>, String> {
    let name = super::assets::folder("RSDB")
        .into_iter()
        .map(|a| a.name)
        .find(|n| n.starts_with("EventSetting.") && n.contains(".rstbl.byml"))
        .ok_or("no RSDB/EventSetting table")?;
    let path = format!("RSDB/{}", name.strip_suffix(".zs").unwrap_or(&name));
    let bytes = super::pack_catalog::read_file(&path).ok_or_else(|| format!("{path}: not found"))?;
    let doc = super::byml::parse(&bytes).map_err(|e| format!("{path}: {e:?}"))?;
    let text = |row: &Byml, key: &str| row.get(key).and_then(Byml::as_str).unwrap_or("").to_string();
    Ok(doc
        .as_array()
        .ok_or_else(|| format!("{path}: not a table"))?
        .iter()
        .map(|row| Setting {
            name: text(row, "__RowId"),
            flowchart: text(row, "FlowchartFileName"),
            entry_point: text(row, "EntryPointName"),
            file_type: text(row, "EventFileType"),
            timeline: text(row, "TimelineFileName"),
            movie: text(row, "MovieFileName"),
        })
        .collect())
}

/// The load path of a flowchart's file, from its source name ("Work/Event/EventFlow/X.evfc" -> "Event/EventFlow/X.bfevfl").
pub fn flowchart_path(source: &str) -> Option<String> {
    let stem = source.rsplit('/').next()?.strip_suffix(".evfc")?;
    Some(format!("Event/EventFlow/{stem}.bfevfl"))
}

/// The flowcharts of the file the game loads by `path`, read where it loaded it. On the game's thread.
pub fn flowcharts(path: &str) -> Result<Vec<Flowchart>, String> {
    let h = crate::profile::engines::modulesystem::ares::Handle::load(path).ok_or("not found")?;
    evfl::flowcharts(h.data())
}

/// Asks EventMgr for the event `name`. On the game's thread.
pub fn start(name: &str) -> String {
    match EventMgr::instance() {
        None => "No event manager".into(),
        Some(m) if m.request(name) => format!("{name}: requested"),
        Some(_) => format!("{name}: the event manager did not take it"),
    }
}

fn ask<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (done, answer) = std::sync::mpsc::channel();
    crate::profile::game_thread::post(move || {
        let _ = done.send(f());
    });
    answer
}

pub fn draw(ui: &Ui) {
    let mut st = state().lock().unwrap();
    let st = &mut *st;
    if let Some(got) = st.asked_settings.as_ref().and_then(|a| a.try_recv().ok()) {
        st.settings = Some(got);
        st.asked_settings = None;
    }
    if let Some(got) = st.asked_flowchart.as_ref().and_then(|a| a.try_recv().ok()) {
        st.flowchart = Some(got);
        st.asked_flowchart = None;
        st.entry_point = 0;
    }
    if let Some(got) = st.asked_start.as_ref().and_then(|a| a.try_recv().ok()) {
        st.status = got;
        st.asked_start = None;
    }
    if st.settings.is_none() && st.asked_settings.is_none() {
        st.asked_settings = Some(ask(settings));
    }
    let Some(settings) = &st.settings else {
        ui.text_disabled("Reading the event table...");
        return;
    };
    let settings = match settings {
        Ok(s) => s.clone(),
        Err(e) => {
            ui.text_colored([1.0, 0.5, 0.4, 1.0], e);
            return;
        }
    };
    ui.set_next_item_width(-1.0);
    ui.input_text("##event_filter", &mut st.filter).hint("search the events").build();
    let filter = st.filter.to_lowercase();
    ui.child_window("##events").size([0.0, 160.0]).build(ui, || {
        for (i, s) in settings.iter().enumerate().filter(|(_, s)| filter.is_empty() || s.name.to_lowercase().contains(&filter)).take(500) {
            if ui.selectable_config(format!("{}##ev{i}", s.name)).selected(st.chosen == Some(i)).build() && st.chosen != Some(i) {
                st.chosen = Some(i);
                st.flowchart = None;
                st.status.clear();
                if let Some(path) = flowchart_path(&s.flowchart) {
                    st.asked_flowchart = Some(ask(move || {
                        let read = flowcharts(&path);
                        (path, read)
                    }));
                }
            }
        }
    });
    let Some(s) = st.chosen.and_then(|i| settings.get(i)) else {
        ui.text_disabled("Choose an event.");
        return;
    };
    ui.separator();
    ui.text(&s.name);
    if !s.file_type.is_empty() {
        ui.text(format!("{}: {}", s.file_type, if s.movie.is_empty() { &s.timeline } else { &s.movie }));
    }
    if ui.button("Start") && st.asked_start.is_none() {
        let name = s.name.clone();
        st.asked_start = Some(ask(move || start(&name)));
    }
    if !st.status.is_empty() {
        ui.same_line();
        ui.text_disabled(&st.status);
    }
    if st.asked_flowchart.is_some() {
        ui.text_disabled("Reading the flowchart...");
        return;
    }
    let Some((path, read)) = &st.flowchart else { return };
    ui.text_disabled(path);
    let charts = match read {
        Ok(c) => c,
        Err(e) => {
            ui.text_colored([1.0, 0.5, 0.4, 1.0], e);
            return;
        }
    };
    for chart in charts {
        let names: Vec<&str> = chart.entry_points.iter().map(|e| e.name.as_str()).collect();
        if st.entry_point == 0 && !s.entry_point.is_empty() {
            st.entry_point = names.iter().position(|n| *n == s.entry_point).unwrap_or(0);
        }
        ui.set_next_item_width(-1.0);
        ui.combo_simple_string("##entry_point", &mut st.entry_point, &names);
        if let Some(_t) = ui.tree_node(format!("Actors ({})##{}", chart.actors.len(), chart.name)) {
            for a in &chart.actors {
                ui.text(if a.secondary.is_empty() { a.name.clone() } else { format!("{} ({})", a.name, a.secondary) });
            }
        }
        let Some(main) = chart.entry_points.get(st.entry_point).and_then(|e| e.main) else { continue };
        let canvas = node_graph::available(CANVAS);
        if canvas {
            ui.checkbox("Text list", &mut st.as_text);
        }
        if canvas && !st.as_text {
            let key = path.bytes().fold(st.entry_point as u64 + 1, |h, b| h.wrapping_mul(0x100_0000_01b3) ^ u64::from(b));
            node_graph::show(ui, CANVAS, key, &graph(chart, main));
            continue;
        }
        ui.child_window("##graph").build(ui, || {
            let mut shown = vec![false; chart.events.len()];
            event(ui, chart, main, "", &mut shown);
        });
    }
}

/// The canvas slot of this window (host/node_canvas).
const CANVAS: usize = 1;

/// The events an entry point runs, as a graph: a node per event with an output pin per case, branch or next.
fn graph(chart: &Flowchart, main: u16) -> Graph {
    let mut at: BTreeMap<u16, usize> = BTreeMap::new();
    let mut order = vec![main];
    at.insert(main, 0);
    let mut i = 0;
    while i < order.len() {
        if let Some(e) = chart.events.get(order[i] as usize) {
            for (_, to) in chart.next(e) {
                if (to as usize) < chart.events.len() && !at.contains_key(&to) {
                    at.insert(to, order.len());
                    order.push(to);
                }
            }
        }
        i += 1;
    }
    let mut g = Graph::default();
    for &index in &order {
        let Some(e) = chart.events.get(index as usize) else { continue };
        let accent = match e.kind {
            Kind::Action { .. } => None,
            Kind::Switch { .. } => Some([1.0, 0.8, 0.3, 1.0]),
            Kind::Fork { .. } | Kind::Join { .. } => Some([0.8, 0.5, 1.0, 1.0]),
            Kind::SubFlow { .. } => Some([0.4, 0.8, 1.0, 1.0]),
        };
        let next = chart.next(e);
        g.nodes.push(GNode {
            title: chart.describe(e),
            detail: format!("[{}]", e.name),
            tone: accent.map_or(Tone::Normal, Tone::Accent),
            outs: next.iter().map(|(what, _)| if what.is_empty() { "next".to_string() } else { what.clone() }).collect(),
            current_out: None,
        });
        let from = g.nodes.len() - 1;
        for (out, (_, to)) in next.iter().enumerate() {
            if let Some(&to) = at.get(to) {
                g.links.push(GLink { from, out, to });
            }
        }
    }
    g
}

/// An event and the events it leads to, as a tree; an event already shown is named, not repeated.
fn event(ui: &Ui, chart: &Flowchart, index: u16, label: &str, shown: &mut [bool]) {
    let Some(e) = chart.events.get(index as usize) else { return };
    let line = format!("{label}{}{}  [{}]", if label.is_empty() { "" } else { " " }, chart.describe(e), e.name);
    if std::mem::replace(&mut shown[index as usize], true) {
        ui.text_disabled(format!("{line} (above)"));
        return;
    }
    let next = chart.next(e);
    if next.is_empty() {
        ui.bullet_text(line);
        return;
    }
    if next.len() == 1 && next[0].0.is_empty() {
        ui.bullet_text(line);
        event(ui, chart, next[0].1, "", shown);
        return;
    }
    if let Some(_t) = ui.tree_node(format!("{line}##ev{index}")) {
        for (what, to) in next {
            event(ui, chart, to, &what, shown);
        }
    }
}
