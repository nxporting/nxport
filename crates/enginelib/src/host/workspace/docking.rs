// A side of the dock given back to a window that opens there after the side went away (dock_again).

use std::ffi::CString;

use dear_imgui_rs::sys;
use dear_imgui_rs::WindowKey;

/// The dock node a window goes to: 0 for none, None when Dear ImGui lost it (the node is gone or split: windows dock in
/// leaves only).
unsafe fn dock_node(key: &WindowKey) -> Option<sys::ImGuiID> {
    let name = CString::new(format!("###{}", key.stable_id())).ok()?;
    let id = sys::igImHashStr(name.as_ptr(), 0, 0);
    let (window, saved) = (sys::igFindWindowByID(id), sys::igFindWindowSettingsByID(id));
    let node = match (window.is_null(), saved.is_null()) {
        (false, _) => (*window).DockId,
        (true, false) => (*saved).DockId,
        // Never seen, in no layout.
        _ => return None,
    };
    let found = sys::igDockBuilderGetNode(node);
    (node == 0 || (!found.is_null() && !sys::ImGuiDockNode_IsSplitNode(found))).then_some(node)
}

/// Gives a window that opens its side of the dock when its place there is lost: Dear ImGui drops a side when the last
/// window in it is dragged out, and names the node around it as the place of the closed ones. It goes beside its side's
/// others, else the side is split from the game's window again, `part` of the workspace wide (or high).
pub(super) unsafe fn dock_again(key: &WindowKey, others: &[&WindowKey], game: &WindowKey, dir: sys::ImGuiDir, part: f32) {
    let Some(from) = dock_node(game).filter(|&n| n != 0) else { return };
    if dock_node(key).is_some_and(|n| n != from) {
        return;
    }
    let name = |k: &WindowKey| CString::new(format!("###{}", k.stable_id()));
    let (Ok(name), Ok(game)) = (name(key), name(game)) else { return };
    let node = others.iter().filter_map(|k| dock_node(k)).find(|&n| n != 0 && n != from).or_else(|| {
        let window = sys::igFindWindowByName(game.as_ptr());
        if window.is_null() {
            return None;
        }
        let (all, size) = ((*sys::igGetMainViewport()).WorkSize, (*window).Size);
        let ratio = if dir == sys::ImGuiDir_Down { part * all.y / size.y } else { part * all.x / size.x };
        let (mut side, mut rest) = (0, 0);
        sys::igDockBuilderSplitNode(from, dir, ratio.min(0.5), &mut side, &mut rest);
        sys::igDockBuilderFinish(from);
        Some(side)
    });
    if let Some(node) = node {
        sys::igDockBuilderDockWindow(name.as_ptr(), node);
    }
}
