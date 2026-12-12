// The groups the original editor listed actors in: a setting file retail games still have gives them, in order, with the
// actor parameter categories in each. An actor type's category is in its parameters.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::actor_pack::{game_file, pack, ActorPack, Files};
use crate::editor::formats::byml::{self, Byml};

const BOOT_PACK: &str = "Pack/Bootup.Nin_NX_NVN.pack.zs";
const SETTING: &str =
    "ActorSystem/HostIONodeCategorySetting/HostIONodeCategorySetting.engine__actor__HostIONodeCategorySetting.bgyml";

/// A group: its name, and the categories in it.
#[derive(Debug, PartialEq)]
struct Group {
    name: String,
    categories: Vec<String>,
}

/// The group of actor type `name`, as its place among the groups and its name. Reads the actor's pack the first time (host
/// file reads: not on a render thread).
pub fn group(name: &str) -> Option<(usize, &'static str)> {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    static CATEGORIES: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let groups = GROUPS.get_or_init(|| groups(&game_file));
    if groups.is_empty() {
        return None;
    }
    let known = CATEGORIES.get_or_init(Default::default);
    let found = known.lock().unwrap().get(name).cloned();
    let category = found.unwrap_or_else(|| {
        let category = category(name, &game_file);
        known.lock().unwrap().insert(name.to_string(), category.clone());
        category
    })?;
    group_of(groups, &category)
}

fn group_of<'a>(groups: &'a [Group], category: &str) -> Option<(usize, &'a str)> {
    let i = groups.iter().position(|g| g.categories.iter().any(|c| c == category))?;
    Some((i, &groups[i].name))
}

/// The category in an actor type's parameters.
fn category(name: &str, files: Files) -> Option<String> {
    let pack = ActorPack::open(name, files)?;
    match pack.inherited(pack.actor(), &|d| d.get("Category").cloned())? {
        Byml::String(c) => Some(c),
        _ => None,
    }
}

fn groups(files: Files) -> Vec<Group> {
    let setting = pack(BOOT_PACK, files).and_then(|p| byml::parse(p.get(SETTING)?).ok());
    let list = setting.as_ref().and_then(|s| s.get("Categories")?.as_array()).unwrap_or_default();
    list.iter()
        .filter_map(|g| {
            let text = |k: &str| match g.get(k) {
                Some(Byml::String(s)) => Some(s.as_str()),
                _ => None,
            };
            // ".../CategoryDefine/game__actor__Cave.engine__actor__ActorParamCategory.gyml"
            let categories: Vec<String> = g
                .get("ActorCategories")?
                .as_array()?
                .iter()
                .filter_map(|c| match c {
                    Byml::String(path) => Some(path.rsplit('/').next()?.split('.').next()?.rsplit("__").next()?.to_string()),
                    _ => None,
                })
                .collect();
            // The name its own is in Japanese; the callback's and the icon's are in English, the latter as
            // "Icon=...\\ActorField.png".
            let icon = text("Meta").and_then(|m| m.rsplit('\\').next()?.split('.').next());
            let icon = icon.map(|i| i.strip_prefix("Actor").unwrap_or(i));
            let name = text("CallbackName").or(icon).or(categories.first().map(String::as_str))?.to_string();
            Some(Group { name, categories })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The groups and a few actor types' ones, read from the game's packs (the RomFS of the dump NXPORT_TEST_GAME_DIR names).
    /// Skipped without game data.
    #[test]
    fn groups_from_packs_when_present() {
        let Some(romfs) = crate::editor::test_romfs() else { return };
        let files = |rel: &str| std::fs::read(format!("{romfs}/{rel}")).ok();
        let groups = groups(&files);
        eprintln!("{groups:#?}");
        assert_eq!(groups.len(), 12);
        let of = |name: &str| group_of(&groups, &category(name, &files)?).map(|g| g.1);
        assert_eq!(of("Player"), Some("Player"));
        assert_eq!(of("Enemy_Bokoblin_Junior"), Some("Enemy"));
        // Through the $parent chain.
        assert_eq!(of("TwnObj_Village_HatenoPot_A_S_Act_01"), Some("Object"));
        assert_eq!(of("TwnObj_Village_HatenoHouse_A_L_01"), Some("Field"));
        assert_eq!(of("Area"), Some("System"));
        assert_eq!(of("MergedActorD300"), Some("MapMerged"));
    }
}
