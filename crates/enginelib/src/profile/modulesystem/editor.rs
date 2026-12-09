// The ModuleSystem-shared editor backend (tier 2): reads the running game's live object graph the way the game's own
// (compiled-out) editor did. Shared logic here; each game supplies its address set (tier 3) via `Addrs`. "Re-adding
// the editor": the live objects are resident in retail — this reconnects a front-end to them. Read-only for now;
// enumeration / offsets are candidates to confirm in a play session (work/docs/EDITOR_PLAN.md "Live plane").

use crate::editor::backend::{EditorObject, Field, FieldValue, GameEditorBackend};

/// Per-game, per-version addresses (all main+offset) the shared backend needs.
pub struct Addrs {
    /// Global holding the live gsys scene pointer (SCENE_HOLDER; verified by the render RE).
    pub scene_holder: usize,
}

pub struct ModuleSystemEditor {
    addrs: Addrs,
}

impl ModuleSystemEditor {
    pub fn new(addrs: Addrs) -> Self {
        Self { addrs }
    }

    /// Read guest memory through the editor's mapped+readable-guarded readers (cover the heap arena, not just modules).
    fn read_u64(addr: u64) -> Option<u64> {
        crate::editor::read_u64(addr)
    }

    fn holder(&self, offset: usize) -> u64 {
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        if base == 0 {
            return 0;
        }
        Self::read_u64(base + offset as u64).unwrap_or(0)
    }

    fn scene(&self) -> u64 {
        self.holder(self.addrs.scene_holder)
    }
}

impl GameEditorBackend for ModuleSystemEditor {
    fn status(&self) -> String {
        if self.scene() == 0 {
            "ModuleSystem: nothing live yet (enter gameplay)".to_string()
        } else {
            "ModuleSystem: live gsys scene reached (read-only)".to_string()
        }
    }

    fn objects(&self) -> Vec<EditorObject> {
        let mut out = Vec::new();
        let scene = self.scene();
        if scene != 0 {
            out.push(EditorObject { id: scene, kind: "Scene", label: "gsys scene".to_string() });
        }
        out
    }

    fn fields(&self, id: u64) -> Vec<Field> {
        vec![
            Field { name: "address".to_string(), value: FieldValue::Int(id as i64) },
            Field {
                name: "contents".to_string(),
                value: FieldValue::Text("views / model units — object RE in progress".to_string()),
            },
        ]
    }
}
