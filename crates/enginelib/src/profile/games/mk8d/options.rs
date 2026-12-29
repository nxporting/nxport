// Settings of Mario Kart 8 Deluxe (hooks into its code).

use serde::Serialize;
use struct_patch::Patch;

crate::settings::group! {
    /// Changes made to the game's code.
    Enhancements "Mario Kart 8 Deluxe" [variable_frame_rate] {
        /// Run above 60 fps: the karts' motion steps by the time a frame takes, so the frame-rate limit may go above
        /// 60 (the vsync event follows it). Experimental: not every timer of a race is known to keep its speed
        variable_frame_rate: bool = false,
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
