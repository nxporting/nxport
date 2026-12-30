// The node editor canvases of the Dear ImGui window: one editor context per canvas slot, made with the window's context
// (the editor binds to it) and used by the windows that draw node graphs. A window's context is made again each time the
// workspace opens: its canvases take up the nodes' places and the view where the last ones left them.

use std::cell::{Cell, RefCell};
use std::sync::Mutex;

use dear_imgui_rs as imgui;
use dear_node_editor::{EditorConfig, EditorContext, SaveReasonFlags, SettingsHandler};

/// The canvases the editor windows use: the AI graph and the event flow.
pub const SLOTS: usize = 2;

/// Zoom per wheel unit (a notch is one, a trackpad's precise deltas are fractions): the zoom follows the delta itself.
const ZOOM_POWER: f32 = 1.15;

pub struct Canvas {
    pub editor: EditorContext,
    /// The graph its nodes were placed for, and the frames on screen left before it is fitted into view.
    pub placed: Cell<Option<u64>>,
    pub fit: Cell<u8>,
}

/// What a slot's last canvas left: the editor's own settings (places, view), and the graph they are of.
struct Left {
    settings: Vec<u8>,
    placed: Option<u64>,
}

static LEFT: Mutex<[Left; SLOTS]> = Mutex::new([const { Left { settings: Vec::new(), placed: None } }; SLOTS]);

/// The editor's settings of a slot, kept from one canvas to the next.
struct Keep(usize);

impl SettingsHandler for Keep {
    fn save_settings(&mut self, data: &[u8], _: SaveReasonFlags) -> bool {
        LEFT.lock().unwrap()[self.0].settings = data.to_vec();
        true
    }

    fn load_settings(&mut self) -> Option<Vec<u8>> {
        Some(LEFT.lock().unwrap()[self.0].settings.clone()).filter(|s| !s.is_empty())
    }
}

thread_local! {
    static EDITORS: RefCell<Vec<Canvas>> = const { RefCell::new(Vec::new()) };
}

/// Makes the canvases for `ctx`, the window's context. Before its frames.
pub fn register(ctx: &imgui::Context) {
    EDITORS.with(|e| *e.borrow_mut() = (0..SLOTS).map(|slot| canvas(ctx, slot)).collect());
}

fn canvas(ctx: &imgui::Context, slot: usize) -> Canvas {
    let config = EditorConfig::default().smooth_zoom(true, ZOOM_POWER).settings_handler(Keep(slot));
    let placed = LEFT.lock().unwrap()[slot].placed;
    Canvas { editor: EditorContext::create_with_config(ctx, config), placed: Cell::new(placed), fit: Cell::new(0) }
}

/// Drops the canvases, before their window's context.
pub fn release() {
    EDITORS.with(|e| {
        for (slot, c) in e.borrow_mut().drain(..).enumerate() {
            // A graph not yet fitted into view is placed again.
            LEFT.lock().unwrap()[slot].placed = c.placed.get().filter(|_| c.fit.get() == 0);
        }
    });
}

/// Runs `f` with the canvas of `slot`; false when this window has none.
pub fn with(slot: usize, f: impl FnOnce(&Canvas)) -> bool {
    EDITORS.with(|e| match e.borrow().get(slot) {
        Some(c) => {
            f(c);
            true
        }
        None => false,
    })
}
