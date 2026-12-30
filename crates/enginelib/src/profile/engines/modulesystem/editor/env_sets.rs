// The env sets of the running scene's environment (the environments its archive holds), and the switch to one of them, as the
// game does it.

use crate::profile::libs::gsys::model_scene::{ModelScene, SceneSlots};

/// A scene, its label, its env sets (index and name) and the active one's index.
pub type SceneEnvSets = (ModelScene, String, Vec<(u32, String)>, Option<u32>);

pub fn env_sets() -> Vec<SceneEnvSets> {
    // The main scene only: the game takes an environment object of the second one's own env set for granted
    // (it draws its cube maps with it), which the others do not all have.
    SceneSlots::instance()
        .map(|s| s.scenes())
        .unwrap_or_default()
        .into_iter()
        .filter(|&(slot, _)| slot == 0)
        .map(|(slot, scene)| {
            let env = scene.env();
            (scene, format!("scene {slot}"), env.map(|e| e.env_sets()).unwrap_or_default(), env.and_then(|e| e.active_env_set()))
        })
        .collect()
}

pub fn apply(scene: ModelScene, index: u32) {
    crate::profile::game_thread::post(move || {
        // The scene may have been replaced since the editor listed it (an area change): apply only to a live one.
        let live = SceneSlots::instance().is_some_and(|s| s.scenes().iter().any(|&(_, m)| m.0 == scene.0));
        if let Some(env) = scene.env().filter(|_| live) {
            env.apply_env_set(index);
        }
    });
}
