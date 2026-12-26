// The node editor canvases of the Dear ImGui window: one editor context per canvas slot, made with the window's context
// (the editor binds to it) and used by the windows that draw node graphs.

use std::cell::RefCell;

use dear_imgui_rs as imgui;
use dear_node_editor::EditorContext;

/// The canvases the editor windows use: the AI graph and the event flow.
pub const SLOTS: usize = 2;

thread_local! {
    static EDITORS: RefCell<Vec<EditorContext>> = const { RefCell::new(Vec::new()) };
}

/// Makes the canvases for `ctx`, the window's context. Before its frames.
pub fn register(ctx: &imgui::Context) {
    EDITORS.with(|e| *e.borrow_mut() = (0..SLOTS).map(|_| EditorContext::create(ctx)).collect());
}

/// Drops the canvases, before their window's context.
pub fn release() {
    EDITORS.with(|e| e.borrow_mut().clear());
}

/// Runs `f` with the canvas of `slot`; false when this window has none.
pub fn with(slot: usize, f: impl FnOnce(&EditorContext)) -> bool {
    EDITORS.with(|e| match e.borrow().get(slot) {
        Some(c) => {
            f(c);
            true
        }
        None => false,
    })
}
