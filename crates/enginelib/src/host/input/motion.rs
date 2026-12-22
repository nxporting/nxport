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
    /// A virtual controller (motion_set): the sensor sample last given to the game and the orientation then. Its
    /// gyroscope reads, for each new sample, the turn since that one over the samples between (motion_state).
    sampled: Option<(i64, [f64; 4])>,
    virtual_: bool,
}

/// The six-axis sensor's sample period: 200 Hz.
pub(crate) const SIX_AXIS_SAMPLE_NS: u64 = 5_000_000;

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
    let m = g.get_or_insert(Motion::new([1.0, 0.0, 0.0, 0.0], ns));
    m.virtual_ = false;
    m.sampled = None;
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

impl Motion {
    fn new(q: [f64; 4], ns: u64) -> Self {
        Motion { q, gyro: [0.0; 3], acc: [0.0, 0.0, -1.0], angle: [0.0; 3], gyro_ns: ns, sampled: None, virtual_: false }
    }
}

/// The turn from orientation `a` to `b` in the controller's own axes: conj(a) * b, as a rotation vector (radians).
fn turn_between(a: [f64; 4], b: [f64; 4]) -> [f64; 3] {
    let d = qnorm(qmul([a[0], -a[1], -a[2], -a[3]], b));
    let d = if d[0] < 0.0 { d.map(|v| -v) } else { d };
    let s = (d[1] * d[1] + d[2] * d[2] + d[3] * d[3]).sqrt();
    if s < 1e-12 { [0.0; 3] } else { [d[1], d[2], d[3]].map(|v| v / s * 2.0 * s.atan2(d[0])) }
}

/// `player`'s controller is at orientation `q` (a virtual controller: the mouse tilt, the stick tilt). Its accelerometer
/// reads gravity alone and its gyroscope the turn between the sensor samples the game is given (motion_state), so
/// everything the game reads agrees with the orientation however often the orientation is set.
pub(crate) fn motion_set(player: usize, q: [f64; 4]) {
    let Some(slot) = MOTION.get(player) else { return };
    let mut g = slot.lock().unwrap();
    let m = g.get_or_insert(Motion::new(q, 0));
    if !m.virtual_ {
        m.virtual_ = true;
        m.sampled = None;
        m.gyro = [0.0; 3];
    }
    let turn = turn_between(m.q, q);
    for i in 0..3 {
        m.angle[i] += turn[i] / std::f64::consts::TAU;
    }
    m.q = q;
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

/// `player`'s motion as nn::hid's SixAxisSensorState has it at sensor sample `sample` (SIX_AXIS_SAMPLE_NS apart):
/// acceleration (G), angular velocity (turns per second), angle (turns), direction (the controller's X, Y and Z axes in
/// the world, Z up). None without a motion source. A virtual controller's angular velocity is the turn since the last
/// sample given over the samples since, so a game that sums each new sample's velocity times the period turns exactly
/// as far as the orientation did; reads of the same sample get the same value.
pub fn motion_state(player: usize, sample: i64) -> Option<([f32; 3], [f32; 3], [f32; 3], [f32; 9])> {
    let mut g = MOTION.get(player)?.lock().unwrap();
    let m = g.as_mut()?;
    if m.virtual_ {
        match m.sampled {
            None => {
                m.gyro = [0.0; 3];
                m.sampled = Some((sample, m.q));
            }
            Some((last, q)) if sample > last => {
                let span = (sample - last) as f64 * SIX_AXIS_SAMPLE_NS as f64 / 1e9;
                m.gyro = turn_between(q, m.q).map(|v| v / span);
                m.sampled = Some((sample, m.q));
            }
            Some(_) => {}
        }
    }
    let m = *m;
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

/// The turn rate's share of the full rate for a stick deflection: the square of the deflection (slow, fine turns near the
/// centre, the full rate at the edge), with the stick's sign. The stick values have been through the platform's
/// deadzone already (GameController on macOS, display_sdl's dead_zone on Windows), so a stick at rest turns nothing.
fn stick_tilt_rate(y: f64) -> f64 {
    let m = y.abs().min(1.0);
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
    motion_set(0, q);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_tilt_rate_is_squared() {
        assert_eq!(stick_tilt_rate(0.0), 0.0);
        assert_eq!(stick_tilt_rate(1.0), 1.0);
        assert_eq!(stick_tilt_rate(-1.0), -1.0);
        assert!((stick_tilt_rate(0.5) - 0.25).abs() < 1e-12);
        assert!((stick_tilt_rate(-0.5) + 0.25).abs() < 1e-12);
    }
}
