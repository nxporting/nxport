// Picking collision: the nearest triangle a ray meets, and whose it is.

use super::*;

/// What a click on collision found.
#[derive(Clone, Debug)]
pub struct Hit {
    pub point: Vec3,
    pub distance: f32,
    pub world: usize,
    pub kind: Option<Kind>,
    pub layer: String,
    /// Its sublayer, where the version's names are known.
    pub sub_layer: Option<String>,
    pub body: HknpBody,
    /// The compound and instance it is, where the body is a compound of instances (static scenery).
    pub instance: Option<(HknpCompoundShape, u16)>,
    /// The map entry it is of, where it has one: its PreActor.
    pub owner: Option<u64>,
    /// The live actor whose body it is, and that actor's type.
    pub actor: Option<(u64, String)>,
    /// A body that can move and is at rest.
    pub at_rest: bool,
}

pub(super) static PICKING: AtomicBool = AtomicBool::new(false);

/// A ray asked for (origin, direction), and what it found once the next refresh has looked.
pub(super) static PICK_REQUEST: Mutex<Option<(Vec3, Vec3)>> = Mutex::new(None);

pub(super) static LAST_HIT: Mutex<Option<Hit>> = Mutex::new(None);

pub(super) static PICK_RESULT: Mutex<Option<Option<Hit>>> = Mutex::new(None);

/// Whether a click picks collision rather than what is drawn.
pub fn picking() -> bool {
    PICKING.load(Ordering::Relaxed)
}

pub fn set_picking(on: bool) {
    PICKING.store(on, Ordering::Relaxed);
}

/// Asks which collision the ray meets; the answer comes with the next refresh (`take_hit`).
pub fn pick(origin: Vec3, direction: Vec3) {
    *PICK_RESULT.lock().unwrap() = None;
    *PICK_REQUEST.lock().unwrap() = Some((origin, direction));
}

/// The answer to the last `pick`, once there is one: None while it is not known, Some(None) for a ray that met nothing.
/// What it found is kept for `last_hit`.
pub fn take_hit() -> Option<Option<Hit>> {
    let found = PICK_RESULT.lock().unwrap().take()?;
    *LAST_HIT.lock().unwrap() = found.clone();
    Some(found)
}

/// What the last click on collision found.
pub fn last_hit() -> Option<Hit> {
    LAST_HIT.lock().unwrap().clone()
}

/// The nearest collision triangle `direction` meets from `origin`, among what was placed (`sphere_of`: a sphere around it).
pub(super) fn hit_of(placed: &[Placed], sphere_of: &dyn Fn(&Placed) -> Option<(Vec3, f32)>, origin: Vec3, direction: Vec3, layers: &[Vec<(Layer, usize)>; WORLDS]) -> Option<Hit> {
    let mut best: Option<(f32, &Placed)> = None;
    for p in placed {
        if !sphere_of(p).is_some_and(|(center, radius)| ray_meets_sphere(origin, direction, center, radius)) {
            continue;
        }
        let v: Vec<Vec3> = p.surface.vertices.iter().map(|&q| apply34(&p.to_world, q)).collect();
        for &[a, b, c] in &p.surface.triangles {
            if let Some(t) = ray_triangle(origin, direction, v[a as usize], v[b as usize], v[c as usize]) {
                if best.map_or(true, |(d, _)| t < d) {
                    best = Some((t, p));
                }
            }
        }
    }
    let (t, p) = best?;
    let distance = t * direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    let layer = layers[p.kind.world()].get(p.layer as usize).map_or(String::new(), |l| l.0.name.clone());
    let owner = p.instance.and_then(|(shape, id)| {
        crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr::instance()?.of_static_collision(shape, id).map(|p| p.0)
    });
    Some(Hit {
        point: std::array::from_fn(|k| origin[k] + direction[k] * t),
        distance,
        world: p.kind.world(),
        kind: Some(p.kind),
        layer,
        sub_layer: None,
        body: p.body,
        instance: p.instance,
        owner,
        actor: None,
        at_rest: false,
    })
}

/// Whether the ray (direction not necessarily unit) comes within `radius` of `center`.
pub(super) fn ray_meets_sphere(origin: Vec3, direction: Vec3, center: Vec3, radius: f32) -> bool {
    let to: Vec3 = std::array::from_fn(|k| center[k] - origin[k]);
    let dot = |a: Vec3, b: Vec3| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let along = (dot(to, direction) / dot(direction, direction)).max(0.0);
    dist2(to, direction.map(|d| d * along)) <= radius * radius
}

/// Moller-Trumbore: where along the ray (direction not necessarily unit) it meets the triangle, either side.
pub(super) fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let sub = |p: Vec3, q: Vec3| -> Vec3 { [p[0] - q[0], p[1] - q[1], p[2] - q[2]] };
    let cross = |p: Vec3, q: Vec3| -> Vec3 { [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]] };
    let dot = |p: Vec3, q: Vec3| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let (e1, e2) = (sub(b, a), sub(c, a));
    let h = cross(d, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-12 {
        return None;
    }
    let f = 1.0 / det;
    let s = sub(o, a);
    let u = f * dot(s, h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = f * dot(d, q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * dot(e2, q);
    (t > 0.0).then_some(t)
}

pub(super) fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_meet_spheres_ahead() {
        let (o, d) = ([0.0; 3], [0.0, 0.0, -2.0]);
        assert!(ray_meets_sphere(o, d, [0.9, 0.0, -10.0], 1.0));
        assert!(!ray_meets_sphere(o, d, [1.1, 0.0, -10.0], 1.0));
        assert!(!ray_meets_sphere(o, d, [0.0, 0.0, 10.0], 1.0));
        assert!(ray_meets_sphere(o, d, [0.0, 0.0, 0.5], 1.0));
    }
}
