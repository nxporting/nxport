# Editor rules (for every agent touching the in-game editor; mac-worker keeps this current)

The editor is the game's own development editor, restored: it must read as a chunk of the game's codebase that was
compiled out of retail, in function, form and organization. Not reverse-engineering scaffolding.

## Principles
1. The map files are the truth; the running game is their preview. Nothing the game does by itself (walking, breaking,
   despawning) leaks into the map unless asked for. Editing a moving actor edits its placement; its live position is shown
   as a ghost.
2. Official first: the game's own singletons, member offsets, list walks, accessor virtuals, readers and writers (BYML,
   AAMP, SARC, zstd dictionaries, its spawn / move / delete calls). Implement only what the game never had. A workaround
   is named as one, has a switch, and an end.
3. Restore before inventing: where a trace of the original editor is left (names, map fields, debug paths), follow it.
4. Never lose work, never touch the save while editing.
5. No surprises: whatever the editor holds or changes in the running game is given back on leaving edit mode.
6. Never ship game data or game strings. Labels come from the game binary at run time, then the user's own dumps, then
   our own English labels.
7. Output is an ordinary mod that works on a console.
8. General over ModuleSystem games (TotK, Splatoon 3): game-specific things stay in that game's profile.

## Where code goes
- host/workspace: only what every game has (docking workspace, Game window, camera input, gizmo, undo plumbing).
- profile/engines/modulesystem: the ModuleSystem engine's classes, one file per game class, named after the class
  (snake_case), names only from evidence in the binary or RomFS type names; editor policy in modulesystem/editor.
- profile/libs: sead / agl / gsys / phive / nn::ui2d classes shared by games.
- profile/games/<game>/<version>: every address and layout of that version. Every game address names title and version.
  No game checks (title ids, is_x()) outside profiles.
- A new file goes in the module its name says, never beside similar code.

## Class file shape
    // <namespace::Class>: one or two lines on what it is.
    // (If the binary does not name it: "The binary does not name this class.")
    use ...;
    /// <Class>.
    pub struct Class(u64);
    impl Class {
        pub fn instance() -> Option<Self>   // first, if the game keeps one
        // Members.
        // Added methods.
    }
    // Hooks: <game function> now <does what>.   (only when there are hooks, above their install)
    /// Where a version keeps it.
    pub struct At { ... }
    pub static AT: Given<At> = Given::new();
Comments describe code, terse; no debugging-session history, no hedges, no claims about what the development build had
unless proven.

## Addresses
A fixed offset only for true statics. Anything else is reached exactly as the game reaches it (its registration,
callback, owner pointer), never by scans, pattern matches or chains of guessed dereferences.

## UI
Dear ImGui docking layout; windows the user arranges (no imposed single-window layouts). New UI: an ASCII mockup for
the user's approval first. Mirror the game's own editor where the game reveals it (tree, names, icons, widgets).
Gizmo behaviour follows Blender unless game code shows its own.

## Before committing (self-review)
1. Right place (the layers above)?
2. Official mechanism, or scaffolding? Probes, scans, temporary logs and debug switches stay uncommitted.
3. Verified on this version, under all conditions (loads, menus, other saves and areas), from real output (frames,
   logs, numbers), not from reading code?
4. Justified, not overbuilt; edge cases named?
5. Honest report: what ran, what is partial, what is unverified.
No picked constants (ages, intervals, timeouts, caps) standing in for a real mechanism. Diagnostics behind settings.
