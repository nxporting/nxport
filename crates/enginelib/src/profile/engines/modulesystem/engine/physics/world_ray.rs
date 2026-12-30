// The world ray: where a ray from the camera meets the game's collision, found by Havok's own castRay on Phive's first
// world (its bodies; sensors are not solid), cast as the game casts its rays. The editor places new entries with it.

use crate::profile::engines::modulesystem::editor::objects::View;
use crate::profile::libs::hknp::world::RayHit;
use crate::profile::libs::phive::system::PhiveSystem;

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

/// Where the ray from the view's eye along `way` meets collision, within the camera's far plane.
pub fn along(view: &View, way: [f32; 3]) -> Result<RayHit, String> {
    let (_, far) = crate::profile::engines::modulesystem::editor::camera::CAMERA.get().and_then(|c| (c.depth_range)()).ok_or("The camera's depth range is not known.")?;
    cast(view.eye, way, far)?.ok_or_else(|| "The ray meets no collision.".to_string())
}

/// Where the ray through the centre of the view's picture meets collision.
pub fn through_centre(view: &View) -> Result<RayHit, String> {
    along(view, view.ahead())
}

/// The unit way from the eye through a place (x right, y down) in a picture of `size`.
pub fn through_point(view: &View, at: [f32; 2], size: [f32; 2]) -> [f32; 3] {
    let way = view.ray(at, size);
    let len = way.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    way.map(|v| v / len)
}

/// The last place a probe found (a ray cast each frame while a drag is over the picture), and whether one is on its way.
static PROBED: std::sync::Mutex<Option<[f32; 3]>> = std::sync::Mutex::new(None);
static PROBING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Casts the ray from `view` along `way` on the game's thread, between two frames, for `probed` to answer (one at a time).
pub fn probe(view: View, way: [f32; 3]) {
    if PROBING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    crate::profile::game_thread::post_between_frames(move || {
        *PROBED.lock().unwrap() = along(&view, way).ok().map(|hit| hit.point);
        PROBING.store(false, std::sync::atomic::Ordering::Relaxed);
    });
}

pub fn probed() -> Option<[f32; 3]> {
    *PROBED.lock().unwrap()
}

/// Forgets the last probe (a drag ended).
pub fn forget_probe() {
    *PROBED.lock().unwrap() = None;
}
