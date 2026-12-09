// ModuleSystem (Nintendo EPD's current engine: TotK, Splatoon 3, Mario Wonder, …) — code shared across the family,
// distinct from each game's own profile under profile/<game>. The first resident is the in-engine editor backend; the
// per-game, per-version address sets it needs are supplied by the game's profile. This is the engine-family (tier-2)
// home the editor's game-reading logic lives in (work/docs/EDITOR_PLAN.md, work/docs/MODULESYSTEM.md).
//
// (When profile/ is later grouped by engine family, TotK/Splatoon3/Wonder move under here; for now it holds only the
// shared code that already has more than one future consumer.)

#[cfg(nx_native)]
pub mod agl;
#[cfg(nx_native)]
pub mod editor;
