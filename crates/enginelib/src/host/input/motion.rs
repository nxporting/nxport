// Motion: the controllers' orientation the game reads (the six-axis sensor model), and the stick tilt, which turns
// player 1's virtual controller with the right stick.

use super::*;

// Motion (nn::hid six-axis sensor states): a controller's gyroscope and accelerometer, fused into an orientation. Hosts
// feed readings in the Switch's axes (the controller flat in front of the player: X right, Y forward, Z up out of its
// face): acceleration in G (flat: 0, 0, -1), the gyroscope in radians per second. The gyroscope turns the orientation,
// and the accelerometer, when it reads about 1 G (the controller not being shaken), pulls its tilt toward gravity a
// little each reading, so the tilt does not drift. Yaw has nothing to correct it, as on the Switch.

/// How much of the tilt error one accelerometer reading corrects (a tuning number; the gyroscope leads).
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub(crate) const TILT_CORRECTION: f64 = 0.02;

#[derive(Clone, Copy)]
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub(crate) struct Motion {
    /// The controller's orientation (w, x, y, z): its axes into the world's (Z up).
    q: [f64; 4],
    /// The newest gyroscope reading (rad/s) and accelerometer reading (G).
    gyro: [f64; 3],
    acc: [f64; 3],
    /// The gyroscope's turn summed, in turns.
    angle: [f64; 3],
    /// The newest gyroscope reading's time, ns.
    gyro_ns: u64,
}

pub(crate) static MOTION: [Mutex<Option<Motion>>; MAX_PLAYERS] = [const { Mutex::new(None) }; MAX_PLAYERS];

#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub(crate) fn qmul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub(crate) fn qnorm(q: [f64; 4]) -> [f64; 4] {
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if n > 0.0 { q.map(|v| v / n) } else { [1.0, 0.0, 0.0, 0.0] }
}

/// The rotation by rotation vector `v` (axis times angle, radians).
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub(crate) fn qrot(v: [f64; 3]) -> [f64; 4] {
    let a = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if a < 1e-12 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    let s = (a / 2.0).sin() / a;
    [(a / 2.0).cos(), v[0] * s, v[1] * s, v[2] * s]
}

/// The rotation matrix of `q`: from the controller's axes into the world's (its columns are the controller's X, Y and
/// Z axes in the world).
pub(crate) fn qmat(q: [f64; 4]) -> [[f64; 3]; 3] {
    let [w, x, y, z] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// A gyroscope reading for `player` at `ns`: rad/s in the Switch's axes.
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub fn motion_gyro(player: usize, w: [f64; 3], ns: u64) {
    let Some(slot) = MOTION.get(player) else { return };
    let mut g = slot.lock().unwrap();
    let m = g.get_or_insert(Motion { q: [1.0, 0.0, 0.0, 0.0], gyro: [0.0; 3], acc: [0.0, 0.0, -1.0], angle: [0.0; 3], gyro_ns: ns });
    let dt = if ns > m.gyro_ns { ((ns - m.gyro_ns) as f64 / 1e9).min(0.1) } else { 0.0 };
    m.gyro_ns = ns;
    m.gyro = w;
    m.q = qnorm(qmul(m.q, qrot(w.map(|v| v * dt))));
    for i in 0..3 {
        m.angle[i] += w[i] * dt / std::f64::consts::TAU;
    }
}

/// An accelerometer reading for `player`: G in the Switch's axes.
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub fn motion_accel(player: usize, a: [f64; 3]) {
    let Some(slot) = MOTION.get(player) else { return };
    let mut g = slot.lock().unwrap();
    let Some(m) = g.as_mut() else { return };
    m.acc = a;
    let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if !(0.9..1.1).contains(&n) {
        return;
    }
    // Gravity where the orientation says it is, in the controller's axes, against where the accelerometer reads it:
    // turn by a share of the angle between them.
    let r = qmat(m.q);
    let down = [-r[2][0], -r[2][1], -r[2][2]];
    let meas = a.map(|v| v / n);
    let axis = [meas[1] * down[2] - meas[2] * down[1], meas[2] * down[0] - meas[0] * down[2], meas[0] * down[1] - meas[1] * down[0]];
    m.q = qnorm(qmul(m.q, qrot(axis.map(|v| v * TILT_CORRECTION))));
}

/// `player`'s controller is at orientation `q` at `ns` (a virtual controller: the mouse tilt). Its gyroscope reads the
/// turn from the previous orientation over the time since it, and its accelerometer gravity alone, so everything the
/// game reads agrees with the orientation.
pub(crate) fn motion_set(player: usize, q: [f64; 4], ns: u64) {
    let Some(slot) = MOTION.get(player) else { return };
    let mut g = slot.lock().unwrap();
    let m = g.get_or_insert(Motion { q, gyro: [0.0; 3], acc: [0.0, 0.0, -1.0], angle: [0.0; 3], gyro_ns: ns });
    let dt = if ns > m.gyro_ns { ((ns - m.gyro_ns) as f64 / 1e9).min(0.1) } else { 0.0 };
    // The turn in the controller's own axes: conj(old) * new, as a rotation vector.
    let d = qnorm(qmul([m.q[0], -m.q[1], -m.q[2], -m.q[3]], q));
    let d = if d[0] < 0.0 { d.map(|v| -v) } else { d };
    let s = (d[1] * d[1] + d[2] * d[2] + d[3] * d[3]).sqrt();
    let turn = if s < 1e-12 { [0.0; 3] } else { [d[1], d[2], d[3]].map(|v| v / s * 2.0 * s.atan2(d[0])) };
    m.gyro = if dt > 0.0 { turn.map(|v| v / dt) } else { [0.0; 3] };
    for i in 0..3 {
        m.angle[i] += turn[i] / std::f64::consts::TAU;
    }
    m.q = q;
    m.gyro_ns = ns;
    let r = qmat(q);
    m.acc = [-r[2][0], -r[2][1], -r[2][2]];
}

/// A controller with motion went away.
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub fn motion_clear(player: usize) {
    if let Some(slot) = MOTION.get(player) {
        *slot.lock().unwrap() = None;
    }
}

/// `player`'s motion as nn::hid's SixAxisSensorState has it: acceleration (G), angular velocity (turns per second),
/// angle (turns), direction (the controller's X, Y and Z axes in the world, Z up). None without a motion source.
pub fn motion_state(player: usize) -> Option<([f32; 3], [f32; 3], [f32; 3], [f32; 9])> {
    let m = (*MOTION.get(player)?.lock().unwrap())?;
    let r = qmat(m.q);
    let dir = [r[0][0], r[1][0], r[2][0], r[0][1], r[1][1], r[2][1], r[0][2], r[1][2], r[2][2]].map(|v| v as f32);
    Some((m.acc.map(|v| v as f32), m.gyro.map(|v| (v / std::f64::consts::TAU) as f32), m.angle.map(|v| v as f32), dir))
}

// ---- virtual controller ----

/// How far the virtual controller (mouse tilt, stick tilt) pitches up or down at most.
pub(crate) const TILT_PITCH_MAX: f64 = 85.0 * std::f64::consts::PI / 180.0;

// ---- stick tilt ----

/// Degrees per second the controller turns at full stick in stick tilt (a tuning number).
const STICK_TILT_DEG_PER_S: f64 = 150.0;

/// Stick deflection that turns nothing in stick tilt: a stick at rest reads slightly off centre, and its rate would
/// otherwise add up to a slow drift of the aim.
const STICK_TILT_DEADZONE: f64 = 0.15;

/// The turn rate's share of the full rate for a stick deflection: zero inside the deadzone, then rising with the square of
/// the deflection past it (slow, fine turns near the centre, the full rate at the edge), with the stick's sign.
fn stick_tilt_rate(y: f64) -> f64 {
    let m = ((y.abs() - STICK_TILT_DEADZONE) / (1.0 - STICK_TILT_DEADZONE)).clamp(0.0, 1.0);
    (m * m).copysign(y)
}

/// Stick tilt (live::stick_tilt): the right stick's up and down also turn player 1's virtual controller about its
/// pitch axis, at a rate (full stick 150 degrees a second, at most 85 degrees up or down), so games that aim up and down
/// by motion can be played with the stick. Its left and right stay the stick's alone. The mouse tilt takes precedence
/// while T is held.
pub(crate) fn update_stick_tilt() {
    static STATE: Mutex<Option<(f64, std::time::Instant)>> = Mutex::new(None);
    if !crate::host::live::stick_tilt() || mouse_tilt_held() {
        *STATE.lock().unwrap() = None;
        return;
    }
    let y = super::state::NPAD_STICKS[0][3].load(Ordering::Acquire) as f64 / 0x7fff as f64;
    let now = std::time::Instant::now();
    let q = {
        let mut s = STATE.lock().unwrap();
        let (pitch, last) = s.get_or_insert((0.0, now));
        let dt = now.duration_since(*last).as_secs_f64().min(0.1);
        *last = now;
        *pitch = (*pitch + stick_tilt_rate(y) * STICK_TILT_DEG_PER_S.to_radians() * dt).clamp(-TILT_PITCH_MAX, TILT_PITCH_MAX);
        qrot([*pitch, 0.0, 0.0])
    };
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let ns = START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64;
    motion_set(0, q, ns);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_tilt_rate_has_a_deadzone_and_a_curve() {
        assert_eq!(stick_tilt_rate(0.1), 0.0);
        assert_eq!(stick_tilt_rate(-0.15), 0.0);
        assert_eq!(stick_tilt_rate(1.0), 1.0);
        assert_eq!(stick_tilt_rate(-1.0), -1.0);
        let half = stick_tilt_rate(0.575);
        assert!((half - 0.25).abs() < 1e-9, "{half}");
        assert!(stick_tilt_rate(-0.575) < 0.0);
    }
}
