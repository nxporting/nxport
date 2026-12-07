// The ModuleSystem-shared editor backend (tier 2): reads the running game's live object graph through its gsys scene,
// the way the game's own (compiled-out) editor did. The shared logic is here; each game supplies its address set
// (tier 3) via `Addrs`. "Re-adding the editor": the gsys scene and its objects are live in retail — this reconnects a
// front-end to them. Enumeration starts at the scene root and grows as the object RE lands (work/docs/EDITOR_PLAN.md
// "P1 RE findings").

use crate::editor::backend::{EditorObject, Field, FieldValue, GameEditorBackend};

/// The per-game, per-version addresses the shared backend needs (all are main+offset).
pub struct Addrs {
    /// The global holding the live gsys scene pointer (a pointer-to-pointer). This is our verified render RE's
    /// SCENE_HOLDER (profile/totk/v1_1_2/model/render_list.rs), reached every frame and checked by
    /// --verify-model-draws, so reading it here is sound by reuse.
    pub scene_holder: usize,
}

pub struct ModuleSystemEditor {
    addrs: Addrs,
}

impl ModuleSystemEditor {
    pub fn new(addrs: Addrs) -> Self {
        Self { addrs }
    }

    /// The live gsys scene pointer, or 0 before it is created. Reads the holder, which lives in main's image (always
    /// mapped); the scene pointer it yields is not dereferenced here (that is the next RE step).
    fn scene(&self) -> u64 {
        let base = crate::guest::exec::crash_handler::get_guest_base();
        if base == 0 {
            return 0; // main is not loaded yet — nothing to read, and base+offset would be an unmapped address.
        }
        unsafe { ((base + self.addrs.scene_holder) as *const u64).read() }
    }
}

impl GameEditorBackend for ModuleSystemEditor {
    fn status(&self) -> String {
        if self.scene() == 0 {
            "ModuleSystem: the gsys scene is not created yet (enter gameplay)".to_string()
        } else {
            "ModuleSystem: gsys scene reached via SCENE_HOLDER; view / model-unit / parameter enumeration is the next RE step"
                .to_string()
        }
    }

    fn objects(&self) -> Vec<EditorObject> {
        let scene = self.scene();
        if scene == 0 {
            return Vec::new();
        }
        vec![EditorObject { id: scene, kind: "Scene", label: "gsys scene".to_string() }]
    }

    fn fields(&self, id: u64) -> Vec<Field> {
        vec![
            Field { name: "address".to_string(), value: FieldValue::Int(id as i64) },
            Field {
                name: "contents".to_string(),
                value: FieldValue::Text("views, model units and parameters — object RE in progress".to_string()),
            },
        ]
    }
}
