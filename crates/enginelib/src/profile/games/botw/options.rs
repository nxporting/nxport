// Settings of The Legend of Zelda: Breath of the Wild (hooks into its code).

use serde::Serialize;
use struct_patch::Patch;

crate::settings::group! {
    /// Changes made to the game's code.
    Enhancements "Breath of the Wild" [field_of_view, draw_distance] {
        /// The field of view in play, percent of the game's own (70 to 150; 100: the game's). Cutscenes, conversations
        /// and other events keep the game's framing
        field_of_view: u32 = 100,
        /// Draw distance, in percent of the game's own (100 to 150): how far away placed actors (trees, rocks,
        /// buildings, enemies) appear
        draw_distance: u32 = 100,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Patch)]
#[serde(rename_all = "kebab-case")]
#[patch(attribute(derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    clap::Args,
    serde::Serialize,
    serde::Deserialize
)))]
#[patch(attribute(serde(default, rename_all = "kebab-case", deny_unknown_fields)))]
#[patch(attribute(group(skip)))]
pub struct Options {
    #[patch(nesting)]
    #[patch(attribute(command(flatten)))]
    pub enhancements: Enhancements,
}

impl Options {
    /// This game's settings in an editor, by section.
    #[cfg(any(target_os = "macos", windows))]
    pub fn sections(&mut self) -> Vec<(&'static str, &mut dyn crate::settings::edit::Section)> {
        vec![("Enhancements", &mut self.enhancements)]
    }
}
