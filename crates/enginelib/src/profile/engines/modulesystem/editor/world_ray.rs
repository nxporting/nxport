// The world ray: where a ray from the camera meets the game's collision, found by Havok's own castRay on Phive's first
// world (its bodies; sensors are not solid), cast as the game casts its rays. The editor places new entries with it.

use super::objects::View;
use crate::profile::libs::hknp_world::RayHit;
use crate::profile::libs::phive_system::PhiveSystem;

/// Where the ray from `eye` along `way` (a unit vector) first meets collision within `range` metres: None where it meets
/// none. On the game's thread, between two frames.
pub fn cast(eye: [f32; 3], way: [f32; 3], range: f32) -> Result<Option<RayHit>, String> {
    let world = PhiveSystem::instance()
        .and_then(|s| s.dynamics_framework())
        .and_then(|f| f.world(0))
        .and_then(|w| w.hknp_world())
        .ok_or("The game has no collision world here.")?;
    let to = [0, 1, 2].map(|k| eye[k] + way[k] * range);
    world.cast_ray(eye, to).ok_or_else(|| "Casting rays is not known for this version.".to_string())
}

/// Where the ray through the centre of the view's picture meets collision, within the camera's far plane.
pub fn through_centre(view: &View) -> Result<RayHit, String> {
    let (_, far) = super::camera::CAMERA.get().and_then(|c| (c.depth_range)()).ok_or("The camera's depth range is not known.")?;
    cast(view.eye, view.ahead(), far)?.ok_or_else(|| "The ray through the centre of the view meets no collision.".to_string())
}
