// sead's math constants (sead::Quat<float>::unit, sead::Vector3<float>::zero). Games define them in main without
// exporting them; code mods built against sead import them by name, so a module that does not define them gets these.

pub mod transform;
#[path = "seadVector.rs"]
pub mod vector;

pub static QUAT_UNIT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
pub static VEC3_ZERO: [f32; 4] = [0.0, 0.0, 0.0, 0.0];

/// The constants by mangled name, for symbols no loaded module defines.
pub fn data_symbols() -> [(&'static str, usize); 2] {
    [
        ("_ZN4sead4QuatIfE4unitE", QUAT_UNIT.as_ptr() as usize),
        ("_ZN4sead7Vector3IfE4zeroE", VEC3_ZERO.as_ptr() as usize),
    ]
}
