// Testing the mod: the game starts again with what was saved, and goes back to where the editor was: the place the player
// stood, or the stage shown.

use std::path::PathBuf;
use std::sync::Mutex;

use crate::profile::engines::modulesystem::scene::warp_mgr;
use crate::profile::engines::modulesystem::engine::actor::reference_position::ReferencePositions;

#[derive(Clone, Debug, PartialEq)]
pub enum Spot {
    Place([f32; 3]),
    Stage(String),
}

impl Spot {
    fn write(&self) -> String {
        match self {
            Spot::Place([x, y, z]) => format!("place {x} {y} {z}"),
            Spot::Stage(name) => format!("stage {name}"),
        }
    }

    fn read(text: &str) -> Option<Self> {
        let (kind, rest) = text.trim().split_once(' ')?;
        match kind {
            "place" => {
                let v: Vec<f32> = rest.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
                v.try_into().ok().map(Spot::Place)
            }
            "stage" => Some(Spot::Stage(rest.to_string())),
            _ => None,
        }
    }
}

/// Where the next start finds it.
fn file() -> Option<PathBuf> {
    Some(crate::profile::data_dir()?.join("editor_test.txt"))
}

/// Where the game is to go, until it can.
static GOING: Mutex<Option<Spot>> = Mutex::new(None);

/// Where the editor is: the stage whose files it shows, where the game can be sent to one, else the player's place. On the
/// game's thread.
pub fn here(stage: Option<String>) -> Option<Spot> {
    if let Some(name) = stage.filter(|s| crate::profile::debug_scenes().contains(&s.as_str())) {
        return Some(Spot::Stage(name));
    }
    warp_mgr::AT.get()?;
    crate::profile::engines::modulesystem::engine::actor::load_around::player_place().map(Spot::Place)
}

/// Starts the game again, to go to `spot`.
pub fn start(spot: Option<Spot>) -> Result<(), String> {
    if let (Some(spot), Some(file)) = (spot, file()) {
        std::fs::write(&file, spot.write()).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    crate::host::process::restart().map(|never| match never {})
}

/// Takes in where the start before this one was testing.
#[cfg(nx_runtime)]
pub fn install() {
    let Some(file) = file() else { return };
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    // Once: the next ordinary start goes where the game does.
    if let Err(e) = std::fs::remove_file(&file) {
        println!("[!] Editor: {}: {e}", file.display());
        return;
    }
    *GOING.lock().unwrap() = Spot::read(&text);
    crate::profile::game_thread::each_frame(update);
}

/// Goes there as soon as the game is in its world.
fn update() {
    let mut going = GOING.lock().unwrap();
    let there = match going.as_ref() {
        None => return,
        Some(_) if crate::profile::engines::modulesystem::engine::system::map_edit_pause::game_goes_elsewhere() => return,
        Some(Spot::Place(place)) => {
            let playing = ReferencePositions::instance().and_then(|p| p.try_get(0)).is_some_and(|p| p != [0.0; 3]);
            playing && warp_mgr::to(*place)
        }
        Some(Spot::Stage(name)) => crate::profile::walk_stage(name),
    };
    if there {
        println!("[+] Editor: testing at {:?}", going.take().unwrap());
    }
}

#[cfg(test)]
mod tests {
    use super::Spot;

    #[test]
    fn a_spot_is_read_as_written() {
        for spot in [Spot::Place([3469.25, 210.5, -2179.125]), Spot::Stage("Vss_Yunohana".to_string())] {
            assert_eq!(Spot::read(&spot.write()), Some(spot));
        }
        assert_eq!(Spot::read("place 1 2"), None);
        assert_eq!(Spot::read(""), None);
    }
}
