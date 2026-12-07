// The ModuleSystem-shared editor backend (tier 2): reads the running game's live object graph the way the game's own
// (compiled-out) editor did. Shared logic here; each game supplies its address set (tier 3) via `Addrs`. "Re-adding
// the editor": the live objects are resident in retail — this reconnects a front-end to them. Read-only for now;
// enumeration / offsets are candidates to confirm in a play session (work/docs/EDITOR_PLAN.md "Live plane").

use crate::editor::backend::{EditorObject, Field, FieldValue, GameEditorBackend};

/// Per-game, per-version addresses (all main+offset) the shared backend needs.
pub struct Addrs {
    /// Global holding the live gsys scene pointer (SCENE_HOLDER; verified by the render RE).
    pub scene_holder: usize,
    /// Global holding the live banc PreActor manager pointer (candidate; validate in a session). The manager has a
    /// PreActor array at +0x148 (count +0x140) and a hash-index at +0x158 (count +0x150).
    pub banc_holder: usize,
}

pub struct ModuleSystemEditor {
    addrs: Addrs,
}

impl ModuleSystemEditor {
    pub fn new(addrs: Addrs) -> Self {
        Self { addrs }
    }

    /// Read a u64 at a guest address, guarded: only within the guest reservation [main_base, guest_end), never null.
    /// (A main-image global is always in range and mapped; a heap pointer it yields is in range and, if the game set
    /// it, mapped — the small residual risk of an unmapped in-range page is acceptable for a read-only probe.)
    fn read_u64(addr: u64) -> Option<u64> {
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        let end = crate::guest::loader::guest_end() as u64;
        if base == 0 || end == 0 || addr < base || addr.checked_add(8)? > end {
            return None;
        }
        Some(unsafe { (addr as *const u64).read() })
    }

    fn read_u32(addr: u64) -> Option<u32> {
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        let end = crate::guest::loader::guest_end() as u64;
        if base == 0 || end == 0 || addr < base || addr.checked_add(4)? > end {
            return None;
        }
        Some(unsafe { (addr as *const u32).read() })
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

    fn banc_manager(&self) -> u64 {
        self.holder(self.addrs.banc_holder)
    }
}

impl GameEditorBackend for ModuleSystemEditor {
    fn status(&self) -> String {
        if self.scene() == 0 && self.banc_manager() == 0 {
            "ModuleSystem: nothing live yet (enter gameplay)".to_string()
        } else {
            "ModuleSystem: live objects reached (read-only; validating live-actor layout next)".to_string()
        }
    }

    fn objects(&self) -> Vec<EditorObject> {
        let mut out = Vec::new();
        let scene = self.scene();
        if scene != 0 {
            out.push(EditorObject { id: scene, kind: "Scene", label: "gsys scene".to_string() });
        }
        let banc = self.banc_manager();
        if banc != 0 {
            out.push(EditorObject {
                id: banc,
                kind: "BancManager",
                label: "banc PreActor manager (candidate)".to_string(),
            });
        }
        out
    }

    fn fields(&self, id: u64) -> Vec<Field> {
        // Banc manager: show its candidate PreActor-array fields for a session to sanity-check (count vs the stage's
        // actor count). These offsets are hypotheses from the RE (FUN_00b77d70), not yet confirmed.
        if id == self.banc_manager() && id != 0 {
            let count = Self::read_u32(id + 0x140);
            let array = Self::read_u64(id + 0x148);
            return vec![
                Field { name: "address".to_string(), value: FieldValue::Int(id as i64) },
                Field {
                    name: "preactor_count (+0x140?)".to_string(),
                    value: count.map(|c| FieldValue::Int(c as i64)).unwrap_or(FieldValue::Text("?".into())),
                },
                Field {
                    name: "preactor_array (+0x148?)".to_string(),
                    value: array.map(|a| FieldValue::Int(a as i64)).unwrap_or(FieldValue::Text("?".into())),
                },
                Field {
                    name: "note".to_string(),
                    value: FieldValue::Text("candidate offsets — confirm count vs stage actor count in a session".into()),
                },
            ];
        }
        vec![
            Field { name: "address".to_string(), value: FieldValue::Int(id as i64) },
            Field {
                name: "contents".to_string(),
                value: FieldValue::Text("views / model units — object RE in progress".to_string()),
            },
        ]
    }
}
