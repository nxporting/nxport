// The settings a run uses, and the game's files they name.

use super::*;

/// The settings of a run; when they name no folder with the game's files (an app built without them, on another
/// computer, or the folder moved) the player is asked for one (host/game_files.rs), remembered for the game.
pub(super) fn with_game_files(mut layers: Vec<settings::SettingsPatch>) -> Result<settings::Settings, String> {
    let s = resolve_settings(layers.clone());
    // Tools the builder runs through the engine load no game.
    if s.graphics.build_pipeline_archive.is_some() {
        return Ok(s);
    }
    let title = s.files.title_id.as_deref().and_then(|t| u64::from_str_radix(t, 16).ok());
    if s.files.game_dir.as_deref().is_some_and(|d| host::game_files::holds(d, title)) {
        return Ok(s);
    }
    let missing = || match &s.files.game_dir {
        Some(d) => format!("no game files at {} (a folder with ExeFS and RomFS)", d.display()),
        None => "no game files: --game-dir=<a folder with ExeFS and RomFS>".into(),
    };
    let asked = if s.display.headless { None } else { host::game_files::ask(title, "") };
    let Some(dir) = asked else { return Err(missing()) };
    if let Some(t) = game::title_id_of(&dir) {
        config::remember_for(t, |p| p.files.game_dir = Some(dir.clone()));
    }
    let mut picked = settings::SettingsPatch::default();
    picked.files.game_dir = Some(dir);
    layers.push(picked);
    Ok(resolve_settings(layers))
}

/// The settings a run with `layers` uses: the platform's profile, where the program is installed, the game's profile
/// (found from the dump the other layers name), then above it the settings the app was built with or the iOS Settings
/// app's choices, then `layers`.
pub(super) fn resolve_settings(layers: Vec<settings::SettingsPatch>) -> settings::Settings {
    use settings::profiles::{self, PLATFORM};
    #[cfg(target_os = "ios")]
    let (platform_env, user) = {
        let (env, user) = host::display::ios_env::setup();
        (Some(env), user)
    };
    #[cfg(not(target_os = "ios"))]
    let (platform_env, user): (
        Option<settings::SettingsPatch>,
        Vec<settings::SettingsPatch>,
    ) = (None, config::app_bundle_settings().into_iter().collect());
    let base: Vec<_> = [profiles::platform(PLATFORM), config::app_bundle_layer()]
        .into_iter()
        .chain(platform_env)
        .collect();
    let provisional = settings::resolve(
        base.iter()
            .cloned()
            .chain(user.iter().cloned())
            .chain(layers.iter().cloned()),
    );
    // From the game's files; else the title an app was built for (its files picked later, remembered per title).
    let title_id = provisional.files.game_dir.as_deref().and_then(game::title_id_of).or_else(|| {
        provisional.files.title_id.as_deref().and_then(|t| u64::from_str_radix(t, 16).ok())
    });
    let game_layers = title_id
        .and_then(profile::for_title)
        .map(|p| profile::layers(p, PLATFORM))
        .unwrap_or_default();
    // What was changed while the game last ran (host/live.rs), above the app's settings.
    let changed = title_id.and_then(config::game_settings);
    settings::resolve(
        base.into_iter()
            .chain(game_layers)
            .chain(user)
            .chain(changed)
            .chain(layers),
    )
}
