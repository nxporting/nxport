// The groups the original editor listed actors in: a setting file retail games still have gives them, in order, with the
// actor categories in each. An actor type's category is in the engine's actor table.

use std::sync::OnceLock;

use crate::profile::engines::modulesystem::ares::Handle;
use crate::profile::libs::byaml::iter::ByamlIter;

const BOOT_PACK: &str = "Pack/Bootup.Nin_NX_NVN.pack";
const SETTING: &str =
    "ActorSystem/HostIONodeCategorySetting/HostIONodeCategorySetting.engine__actor__HostIONodeCategorySetting.bgyml";

/// A group: its name, and the categories in it.
#[derive(Debug, PartialEq)]
struct Group {
    name: String,
    categories: Vec<String>,
}

/// The group of actor type `name`, as its place among the groups and its name. Loads the setting and the actor table the
/// first time: on the game's main thread.
pub fn group(name: &str) -> Option<(usize, &'static str)> {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    let groups = GROUPS.get_or_init(groups);
    group_of(groups, crate::profile::engines::modulesystem::engine::rsdb::actor_table::category(name)?)
}

fn group_of<'a>(groups: &'a [Group], category: &str) -> Option<(usize, &'a str)> {
    let i = groups.iter().position(|g| g.categories.iter().any(|c| c == category))?;
    Some((i, &groups[i].name))
}

fn groups() -> Vec<Group> {
    let Some(boot) = Handle::load(BOOT_PACK) else { return Vec::new() };
    let Some(setting) = boot.archive().and_then(|a| ByamlIter::new(a.get_file(SETTING)?).ok()) else { return Vec::new() };
    let Some(list) = setting.try_get_iter_by_key("Categories").ok().flatten() else { return Vec::new() };
    let group = |i| -> Option<Group> {
        let g = list.try_get_iter_by_index(i).ok()??;
        let text = |k| g.try_get_string_by_key(k).ok().flatten();
        // ".../CategoryDefine/game__actor__Cave.engine__actor__ActorParamCategory.gyml"
        let paths = g.try_get_iter_by_key("ActorCategories").ok()??;
        let categories: Vec<String> = (0..paths.get_size().ok()?)
            .filter_map(|j| paths.try_get_string_by_index(j).ok()?)
            .filter_map(|path| Some(path.rsplit('/').next()?.split('.').next()?.rsplit("__").next()?.to_string()))
            .collect();
        // The name its own is in Japanese; the callback's and the icon's are in English, the latter as
        // "Icon=...\\ActorField.png".
        let icon = text("Meta").and_then(|m| m.rsplit('\\').next()?.split('.').next());
        let icon = icon.map(|i| i.strip_prefix("Actor").unwrap_or(i));
        let name = text("CallbackName").or(icon).or(categories.first().map(String::as_str))?.to_string();
        Some(Group { name, categories })
    };
    (0..list.get_size().unwrap_or(0)).filter_map(group).collect()
}
