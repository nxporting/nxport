// The groups the original editor listed actors in: a setting file retail games still have gives them, in order, with the
// actor parameter categories in each. An actor type's category is in its parameters.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::profile::engines::modulesystem::actor_pack::ActorPack;
use crate::profile::engines::modulesystem::ares::Handle;
use crate::editor::formats::byml::{self, Byml};

const BOOT_PACK: &str = "Pack/Bootup.Nin_NX_NVN.pack";
const SETTING: &str =
    "ActorSystem/HostIONodeCategorySetting/HostIONodeCategorySetting.engine__actor__HostIONodeCategorySetting.bgyml";

/// A group: its name, and the categories in it.
#[derive(Debug, PartialEq)]
struct Group {
    name: String,
    categories: Vec<String>,
}

/// The group of actor type `name`, as its place among the groups and its name. Loads the actor's pack the first time: on
/// the game's main thread.
pub fn group(name: &str) -> Option<(usize, &'static str)> {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    static CATEGORIES: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let groups = GROUPS.get_or_init(|| groups());
    if groups.is_empty() {
        return None;
    }
    let known = CATEGORIES.get_or_init(Default::default);
    let found = known.lock().unwrap().get(name).cloned();
    let category = found.unwrap_or_else(|| {
        let category = category(name);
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
fn category(name: &str) -> Option<String> {
    let pack = ActorPack::open(name)?;
    match pack.inherited(pack.actor(), &|d| d.get("Category").cloned())? {
        Byml::String(c) => Some(c),
        _ => None,
    }
}

fn groups() -> Vec<Group> {
    let boot = Handle::load(BOOT_PACK);
    let setting = boot.as_ref().and_then(|p| byml::parse(p.archive()?.get_file(SETTING)?).ok());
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
