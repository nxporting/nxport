// The map's lit areas shown all lit, so that the Depths can be edited without lighting each lightroot first: the game's
// profile gives how its map mask is drawn so (nothing in the game's data or the save changes).

pub struct DepthsLight {
    pub shown: fn() -> bool,
    pub set: fn(bool),
}

pub static LIGHT: crate::profile::given::Given<DepthsLight> = crate::profile::given::Given::new();
