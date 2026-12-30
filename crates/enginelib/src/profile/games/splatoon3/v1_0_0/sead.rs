// sead's heap and projections. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::libs;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    libs::sead::heap::exp_heap::AT.give(libs::sead::heap::exp_heap::At {
        // ExpHeap::create (main+0x35118f4, as the root heap is made); its tryAlloc (main+0x3511e7c) rounds to 8.
        create_at: 0x35118f4,
        head: 0x120,
        block_header: 0x20,
        size_granularity: 8,
    });
    libs::sead::gfx::camera::AT.give(libs::sead::gfx::camera::At { matrix: 0x8, eye: 0x38, place: [0x38..0x5c, 0x60..0x90], method_matrix: 0x20 });
    // As the matrix function main+0x3589d74 reads them.
    libs::sead::gfx::projection::AT.give(libs::sead::gfx::projection::At { dirty: 0x8, fovy: 0xa0, aspect: 0xb0, near: 0x98, far: 0x9c, made_of: 0x98..0xbc });
    // Its views are sead projections, made into matrices in sead::Projection::updateMatrixImpl (main+0x35899b4); the
    // PerspectiveProjection (vtable main+0x57213b8) and FrustumProjection (main+0x57214b8) matrix functions are their
    // vtables' +0x58 entries.
    libs::sead::gfx::projection_aspect::install(base, mem_space, &ASPECT, crate::profile::game::starting_aspect());
}

/// `ldrb w8, [x0, #8]; mov x21, x2; mov x19, x1; mov x20, x0; cbz w8`: the moves kept, the dirty check called.
static ASPECT: libs::sead::gfx::projection_aspect::Sites = libs::sead::gfx::projection_aspect::Sites {
    updates: &[libs::sead::gfx::projection_aspect::Update {
        at: 0x35899c4,
        expected: &[0x3940_2008, 0xaa02_03f5, 0xaa01_03f3, 0xaa00_03f4, 0x3400_0128],
        code: &[0xaa02_03f5, 0xaa01_03f3, 0xaa00_03f4, 0x9400_0000, 0x3400_0120],
        call: 3,
    }],
    perspective: (0x57213b8, 0x3589d74),
    frustum: (0x57214b8, 0x358a0f4),
    world_cameras: None,
    event_manager: None,
    // Two views built from their own field of view and their target's shape (main+0x379e3b0 when its +0x223 flag is
    // clear, and the one calling at main+0x36e99a4), written straight into a view's matrices.
    direct: &[0x36e99a4, 0x379e51c],
    // The dirty check is inlined at 44 places (each ends in the vtable's matrix entry and `strh #0x100` into the
    // flags); the one patched above is a point projection's.
    matrix_entries: true,
    // The camera update's aspect stores (main+0x1010150): from the screen layer's rect (the Main view; the display's
    // resize multiplies its shape by a factor, agl::lyr::Layer::calc_ main+0x36191e8), and from a target's size.
    screen_views: &[
        libs::sead::gfx::projection_aspect::ScreenView { at: 0x10104d4, expected: 0xbd02_d260, screen: true },
        libs::sead::gfx::projection_aspect::ScreenView { at: 0x10105d4, expected: 0xbd02_d262, screen: false },
    ],
};
