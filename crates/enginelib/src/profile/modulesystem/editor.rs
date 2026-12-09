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

    fn params_at(&self, addr: u64) -> Vec<Field> {
        use super::agl::{self, ParamValue};
        // Accept either a Parameter node or an object that embeds one (so the user can point at an agl env/config
        // object, not only a raw parameter); then walk the game's own intrusive ParameterList (next = +0x10), reading
        // each node through its own getType/ptr/size accessors.
        let Some(head) = agl::params_head_in(addr) else {
            return Vec::new();
        };
        agl::walk_list(head, 512)
            .into_iter()
            .take_while(|&n| agl::shape(n).is_some())
            .filter_map(|n| {
                let v = agl::read_value(n)?;
                // Prefer the real name (CRC32-resolved from the game's own rodata strings), else the raw hash.
                let name = agl::name_hash(n)
                    .map(|h| agl::resolve_name(h).unwrap_or_else(|| format!("{h:#010x}")))
                    .unwrap_or_else(|| "?".into());
                let value = match v {
                    ParamValue::F32(f) => FieldValue::Float(f),
                    ParamValue::Int(i) => FieldValue::Int(i as i64),
                    ParamValue::Vec(c) if c.len() == 3 => FieldValue::Vec3([c[0], c[1], c[2]]),
                    ParamValue::Vec(c) => {
                        FieldValue::Text(c.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(", "))
                    }
                    ParamValue::Text(s) => FieldValue::Text(s),
                    ParamValue::Other(e) => FieldValue::Opaque(format!("type {e:#x}")),
                };
                Some(Field { name, value })
            })
            .collect()
    }
}
