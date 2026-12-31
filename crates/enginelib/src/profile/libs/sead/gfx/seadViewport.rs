// sead::Viewport: a rectangle of a view in the units of a frame buffer's virtual size, which apply sets as the viewport within
// the frame buffer's physical area.

/// Its members, and those of a sead::FrameBuffer that place it (alike in TotK 1.1.2 and Splatoon 3 1.0.0): the rectangle (two
/// corners) and the device's posture; the virtual size and the physical area (two corners).
pub const RECTANGLE: usize = 0x8;
pub const POSTURE: usize = 0x18;
pub const VIRTUAL_SIZE: usize = 0x8;
pub const PHYSICAL_AREA: usize = 0x10;

// Methods.

/// Where apply puts a viewport (x, y, width, height). `viewport` and `frame_buffer` read a float at an offset in each. The
/// operations and their order are the game's (TotK 1.1.2 main+0x74474c), whose
/// conversions to integers truncate and saturate as `as` does.
pub fn applied(viewport: impl Fn(usize) -> f32, posture: u32, frame_buffer: impl Fn(usize) -> f32) -> [i32; 4] {
    let [x, y, x2, y2] = std::array::from_fn(|i| viewport(RECTANGLE + 4 * i));
    let [fw, fh] = std::array::from_fn(|i| frame_buffer(VIRTUAL_SIZE + 4 * i));
    let [r0, r1, r2, r3] = std::array::from_fn(|i| frame_buffer(PHYSICAL_AREA + 4 * i));
    let (wide, high) = (x2 - x, y2 - y);
    // From the bottom and from the left, in the frame buffer's directions.
    let (up, along) = match posture {
        1 => ((fh - wide) - x, y),
        2 => (x, (fw - high) - y),
        3 => ((fh - high) - y, (fw - wide) - x),
        4 => (y, (fw - wide) - x),
        5 => ((fh - high) - y, x),
        _ => (y, x),
    };
    let (high, wide) = if matches!(posture, 1 | 2) { (wide, high) } else { (high, wide) };
    let (area_w, area_h) = (r2 - r0, r3 - r1);
    let left = r0 + (along / fw) * area_w;
    let bottom = r1 + (up / fh) * area_h;
    let height = area_h * (high / fh);
    let right = left + area_w * (wide / fw);
    let top = (area_h - height) - bottom;
    [left as i32, top as i32, (right - (left as i32) as f32) as u32 as i32, ((height + top) - (top as i32) as f32) as u32 as i32]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(rectangle: [f32; 4], posture: u32) -> [i32; 4] {
        let at = |v: [f32; 6]| move |o: usize| v[(o - 8) / 4];
        let [x, y, x2, y2] = rectangle;
        applied(at([x, y, x2, y2, 0.0, 0.0]), posture, at([1280.0, 720.0, 0.0, 0.0, 1920.0, 1080.0]))
    }

    #[test]
    fn a_viewport_is_scaled_to_the_physical_area_and_measured_from_its_top() {
        assert_eq!(of([0.0, 0.0, 1280.0, 720.0], 0), [0, 0, 1920, 1080]);
        assert_eq!(of([0.0, 0.0, 640.0, 360.0], 0), [0, 540, 960, 540]);
        assert_eq!(of([320.0, 180.0, 960.0, 720.0], 0), [480, 0, 960, 810]);
    }

    #[test]
    fn turned_over_it_is_in_the_opposite_corner() {
        assert_eq!(of([0.0, 0.0, 640.0, 360.0], 3), [960, 0, 960, 540]);
        assert_eq!(of([0.0, 0.0, 640.0, 360.0], 4), [960, 540, 960, 540]);
        assert_eq!(of([0.0, 0.0, 640.0, 360.0], 5), [0, 0, 960, 540]);
    }
}
