// Steps a transform snaps to.

use super::*;

/// Snapping while transforming (Blender's with Ctrl): moves in steps of SNAP_MOVE (its grid increment), turns in steps of
/// SNAP_TURN, sizes in steps of SNAP_SIZE; fine
/// (with Shift too) in a tenth or a fifth of them, as Blender's precision increments.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Snap {
    #[default]
    Off,
    On,
    Fine,
}

/// Blender's increments: the scene's snap angle (5 degrees, 1 with precision) and resize's 0.1 (0.01).
pub(super) const SNAP_MOVE: [f32; 2] = [1.0, 0.1];

pub(super) const SNAP_TURN: [f32; 2] = [5.0, 1.0];

pub(super) const SNAP_SIZE: [f32; 2] = [0.1, 0.01];

impl Snap {
    pub(super) fn step(self, steps: [f32; 2]) -> Option<f32> {
        match self {
            Snap::Off => None,
            Snap::On => Some(steps[0]),
            Snap::Fine => Some(steps[1]),
        }
    }

    /// An angle (radians) to the snap's degree steps.
    /// A distance moved, to the snap's steps.
    pub(super) fn distance(self, d: f32) -> f32 {
        self.step(SNAP_MOVE).map_or(d, |s| (d / s).round() * s)
    }

    pub(super) fn offset(self, v: V3) -> V3 {
        v.map(|d| self.distance(d))
    }

    pub(super) fn angle(self, a: f32) -> f32 {
        self.step(SNAP_TURN).map_or(a, |d| ((a.to_degrees() / d).round() * d).to_radians())
    }

    /// A size factor to the snap's steps.
    pub(super) fn factor(self, f: f32) -> f32 {
        self.step(SNAP_SIZE).map_or(f, |s| ((f / s).round() * s).max(s))
    }
}
