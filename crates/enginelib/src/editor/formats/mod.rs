// License-clean readers for the Nintendo container/serialization formats the editor's File plane needs: SARC archives,
// BYML documents (the map placement + parameter files), and TotK's zstd dictionary packs. Our own implementations, so
// the published engine takes on no GPL format dependency. Grounded in work/docs/MODULESYSTEM.md (verified against the
// game's own files). Readers first; writers come with File-plane editing (P2).

// Built ahead of its consumer: the File-plane bcett read/write path wires these in as it lands (P2/P3). Readers are
// validated now (byml against real game files); unused-until-wired warnings are expected meanwhile.
#![allow(dead_code)]

pub mod aamp;
pub mod byml;
pub mod restbl;
pub mod sarc;
pub mod zstd_dict;
