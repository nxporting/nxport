// agl::IndexStream: an NVN buffer of vertex indices and the primitives they draw.

use crate::profile::given::{in_main, Given};
use crate::profile::libs::agl::common::gpu_mem_block::GpuMemAddr;

/// An agl::IndexStream, in memory of ours.
pub struct IndexStream(Box<[u64]>);

/// IndexStreamFormat: 32-bit indices.
pub const FORMAT_U32: u64 = 2;
/// NVN's line list.
pub const PRIMITIVE_LINES: u32 = 1;

impl IndexStream {
    pub fn new() -> Option<Self> {
        let at = AT.get()?;
        let mut is = Self(vec![0u64; at.size.div_ceil(8)].into_boxed_slice());
        let p = is.ptr();
        match at.ctor {
            // SAFETY: the game's constructor, on memory of the object's size.
            Ctor::Call(ctor) => unsafe {
                crate::guest::call(in_main(ctor) as usize, &[p]);
            },
            // SAFETY: members of the stream; the others start cleared, as the memory is.
            Ctor::Inline { vtable, format, primitive } => unsafe {
                (p as *mut u64).write(in_main(vtable));
                ((p + at.format) as *mut u32).write(format);
                ((p + at.primitive) as *mut u32).write(primitive);
            },
        }
        Some(is)
    }

    fn ptr(&mut self) -> u64 {
        self.0.as_mut_ptr() as u64
    }

    // Methods.

    /// setUpStream: `count` indices of `format` at `addr`.
    pub fn set_up_stream(&mut self, addr: &GpuMemAddr, format: u64, count: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's function, on a constructed stream.
        unsafe { crate::guest::call(in_main(at.set_up_stream) as usize, &[self.ptr(), addr.as_ptr() as u64, format, count]) };
    }

    // Members.

    /// The primitives it draws.
    pub fn set_primitive(&mut self, primitive: u32) {
        let Some(at) = AT.get() else { return };
        let p = (self.ptr() + at.primitive) as *mut u32;
        // SAFETY: a member of the stream.
        unsafe { p.write(primitive) };
    }

    /// draw: its primitives, once.
    pub fn draw(&mut self, ctx: u64) {
        let Some(at) = AT.get() else { return };
        let p = self.ptr();
        match at.draw {
            // SAFETY: the game's function, on a set-up stream.
            Draw::Call(draw) => unsafe {
                crate::guest::call(in_main(draw) as usize, &[p, ctx, 1]);
            },
            Draw::Elements { draw_elements, buffer_get_address, count, buffer, command_buffer } => {
                use crate::guest::memory::{load, load_ptr};
                // SAFETY: the game's globals, the context it draws with and this stream's members.
                let (Some(draw), Some(get_address), Some(cmd), n, mode, kind) = (unsafe {
                    let pfn = |o: usize| load_ptr(in_main(o)).and_then(|p| load_ptr(p)).map(|f| f as usize);
                    let member = |o: u64| load::<u32>(p + o);
                    (pfn(draw_elements), pfn(buffer_get_address), load_ptr(ctx + command_buffer), member(count), member(at.primitive), member(at.format))
                }) else {
                    return;
                };
                if n == 0 {
                    return;
                }
                // SAFETY: NVN's functions, on the context's command buffer and the stream's buffer.
                unsafe {
                    let address = crate::guest::call(get_address, &[p + buffer]);
                    crate::guest::call(draw, &[cmd, u64::from(mode), u64::from(kind), u64::from(n), address]);
                }
            }
        }
    }
}

impl Drop for IndexStream {
    fn drop(&mut self) {
        if let Some(at) = AT.get() {
            // SAFETY: the game's destructor, which finalizes the NVN buffer.
            unsafe { crate::guest::call(in_main(at.dtor) as usize, &[self.ptr()]) };
        }
    }
}

/// Its constructor.
pub enum Ctor {
    Call(usize),
    /// Only inlined: its vtable, format and primitive type, the other members cleared.
    Inline { vtable: usize, format: u32, primitive: u32 },
}

/// How it is drawn.
pub enum Draw {
    /// draw(context, instances).
    Call(usize),
    /// Only inlined: nvnCommandBufferDrawElements of its primitives, format and count at its buffer's address
    /// (nvnBufferGetAddress) on the context's command buffer (global pointers to the NVN functions); nothing for no
    /// indices.
    Elements { draw_elements: usize, buffer_get_address: usize, count: u64, buffer: u64, command_buffer: u64 },
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Its size, constructor, setUpStream_(addr, format, count), draw, destructor; its index format and primitive
    /// type.
    pub size: usize,
    pub ctor: Ctor,
    pub set_up_stream: usize,
    pub draw: Draw,
    pub dtor: usize,
    pub format: u64,
    pub primitive: u64,
}

pub static AT: Given<At> = Given::new();
