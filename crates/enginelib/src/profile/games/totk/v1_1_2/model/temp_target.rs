// The temporary target allocator (main+0x7f0ad4, TotK 1.1.2) and the texture state registry it registers targets with
// (main+0xa52b64 and its twin main+0x7f1c34, with main+0xa5387c, main+0xa54264). Applying only: the pool's lists, the
// registry's slots and the NVN texture objects are side effects past the port's commit point. The game's other helpers
// (the heap block allocator, the lock functions, the debug hooks) stay game calls.
//
// Not reproduced: the registry's table-full report loops (main+0xa54264 / the inline copies call nvnTextureGetFormat /
// GetWidth / GetHeight and drop the results), and a failed block allocation (the game faults on the null block after
// its report call; the port returns null after it).

use super::draw::{Port, R};
use std::sync::atomic::{AtomicU32, Ordering::AcqRel};

const REGISTRY: usize = 0x462bbf0;
const DEVICE_HOLDER: usize = 0x462bbe8;
const TLS_KEY: usize = 0x462af70;
const HEAP_HOLDER: usize = 0x462ab08;
const FRAME_HOLDER: usize = 0x4631738;
const FORMATS: usize = 0x3841208;
const FORMAT_INFO: usize = 0x3840958;
const SWIZZLES: usize = 0x3840380;
const ALLOC_NAME: usize = 0x3718201;

const LOCK: usize = 0x2b15370;
const UNLOCK: usize = 0x2b15380;
const MEMSET: usize = 0x2b15350;
const THREAD_INDEX: usize = 0x2b15be0;
const THREAD_INDEX_ANY: usize = 0x2b15c10;
const HEAP_OBJECT: usize = 0x688af0;
const NODE_SETUP: usize = 0x7f2864;
const FRAME_LOCK_FAILED: usize = 0x7f2c6c;
const BLOCK_RELEASE: usize = 0x7f2e0c;
const DEBUG_BLOCK: usize = 0x7f2bc8;
const DEBUG_NAME: usize = 0x7f2b74;
const DEBUG_ALLOC: usize = 0x7f2b70;
const TARGET_TRANSITION: usize = 0x7f2cb0;
const SET_CREATE: usize = 0xcae54c;
const SET_ALLOCATE: usize = 0xa53da4;
const NODE_ATTACH: usize = 0xa529e8;
const NODE_ATTACH_TAIL: usize = 0xdcb7b0;
const BARRIER_COPY: usize = 0x21d33bc;
const TEXTURE_DUMP: usize = 0xa54264;
const HANDLE_REGISTER: usize = 0xa53a7c;
const HOLDER_FREE: usize = 0xa551b4;

const PFN_DEVICE_GET_INTEGER: usize = 0x466d410;
const PFN_MEMORY_POOL_FLUSH: usize = 0x466d710;
const PFN_MEMORY_POOL_INVALIDATE: usize = 0x466d718;
const PFN_MEMORY_POOL_GET_FLAGS: usize = 0x466d738;
const PFN_POOL_REGISTER_TEXTURE: usize = 0x466d758;
const PFN_SET_DEVICE: usize = 0x466d850;
const PFN_SET_DEFAULTS: usize = 0x466d858;
const PFN_SET_FLAGS: usize = 0x466d860;
const PFN_SET_TARGET: usize = 0x466d868;
const PFN_SET_WIDTH: usize = 0x466d870;
const PFN_SET_HEIGHT: usize = 0x466d878;
const PFN_SET_DEPTH: usize = 0x466d880;
const PFN_SET_LEVELS: usize = 0x466d8a0;
const PFN_SET_FORMAT: usize = 0x466d8a8;
const PFN_SET_SAMPLES: usize = 0x466d8b0;
const PFN_SET_SWIZZLE: usize = 0x466d8b8;
const PFN_SET_DEPTH_STENCIL_MODE: usize = 0x466d8c0;
const PFN_GET_STORAGE_SIZE: usize = 0x466d8c8;
const PFN_SET_STORAGE: usize = 0x466d8e0;
const PFN_SET_STRIDE: usize = 0x466d8f8;
const PFN_TEXTURE_INITIALIZE: usize = 0x466da20;
const PFN_TEXTURE_FINALIZE: usize = 0x466da30;
const PFN_TEXTURE_SET_DEBUG_LABEL: usize = 0x466da38;
const PFN_TEXTURE_GET_FLAGS: usize = 0x466da50;

unsafe fn rd<T: Copy>(a: usize) -> T {
    std::ptr::read_unaligned(a as *const T)
}

unsafe fn wr<T: Copy>(a: usize, v: T) {
    std::ptr::write_unaligned(a as *mut T, v)
}

unsafe fn atom(a: usize) -> &'static AtomicU32 {
    &*(a as *const AtomicU32)
}

/// sead::OffsetList node removal (links: previous at +0, next at +8).
unsafe fn unlink(link: usize) {
    let (prev, next) = (rd::<usize>(link), rd::<usize>(link + 8));
    if prev != 0 {
        wr(prev + 8, next);
    }
    if next != 0 {
        wr(next, prev);
    }
    wr::<usize>(link, 0);
    wr::<usize>(link + 8, 0);
}

/// The CRC32C step of the ARM instructions (no inversion).
fn crc_step(mut crc: u32, v: u64, bytes: u32) -> u32 {
    for i in 0..bytes {
        crc ^= (v >> (8 * i)) as u8 as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0x82f6_3b78 } else { crc >> 1 };
        }
    }
    crc
}

struct Env<'a> {
    p: &'a Port,
    b: usize,
}

impl Env<'_> {
    unsafe fn registry(&self) -> usize {
        rd(rd::<usize>(self.b + REGISTRY))
    }

    unsafe fn device_object(&self) -> usize {
        rd(rd::<usize>(self.b + DEVICE_HOLDER))
    }

    unsafe fn lock(&self, l: usize) {
        self.p.query(self.b + LOCK, &[l as u64]);
    }

    unsafe fn unlock(&self, l: usize) {
        self.p.query(self.b + UNLOCK, &[l as u64]);
    }

    unsafe fn nvn(&self, var: usize, args: &[u64]) -> u64 {
        self.p.query(self.p.pfn(var), args)
    }

    /// A game function that may record commands.
    unsafe fn game(&self, f: usize, args: &[u64]) -> u64 {
        self.p.call(self.b + f, args)
    }

    /// The registry's virtual +0x10 (its table-full report).
    unsafe fn report(&self, reg: usize) {
        self.p.query(rd::<usize>(rd::<usize>(reg) + 0x10), &[reg as u64]);
    }

    /// The slot entry of texture id `id`.
    unsafe fn entry(&self, reg: usize, id: u32) -> usize {
        let mut i = id.wrapping_sub(rd::<u16>(reg + 0x5a2) as u32);
        if rd::<u32>(reg + 0x530) <= i {
            i = 0;
        }
        rd::<usize>(reg + 0x538) + (i as i32 as isize as usize).wrapping_mul(0x20)
    }

    /// The slot's reference dropped; the last one queues the entry for release.
    unsafe fn release(&self, reg: usize, id: u32) {
        let ent = self.entry(reg, id);
        let old = atom(ent).fetch_sub(1, AcqRel);
        if old == 1 {
            atom(reg + 0x5a8).fetch_sub(1, AcqRel);
            self.queue_release(reg, ent);
        }
    }

    unsafe fn queue_release(&self, reg: usize, ent: usize) {
        self.lock(reg + 0x510);
        let mut k = rd::<u8>(reg + 0x5a0) as usize;
        if k > 1 {
            k = 0;
        }
        let l = reg + k * 0x10;
        let n = rd::<i32>(l + 0x540);
        if n < rd::<i32>(l + 0x544) {
            wr::<usize>(rd::<usize>(l + 0x548) + n as isize as usize * 8, ent);
            wr::<i32>(l + 0x540, n + 1);
        }
        self.unlock(reg + 0x510);
    }

    /// A texture state's slot cleared (id -1).
    unsafe fn clear_slot(&self, slot: usize) {
        wr::<u32>(slot + 8, 0);
        wr::<i32>(slot, -1);
        for o in (0x10..0x48).step_by(8) {
            wr::<u64>(slot + o, 0);
        }
    }

    /// A free holder cell (a pointer to a texture object pointer) popped from the registry's stack; null when none.
    unsafe fn pop_holder(&self, reg: usize) -> usize {
        let l = reg + 0x510;
        self.lock(l);
        let n = rd::<i32>(reg + 0x570);
        if n < 1 {
            self.unlock(l);
            return 0;
        }
        wr::<i32>(reg + 0x570, n - 1);
        let h = rd::<usize>(rd::<usize>(reg + 0x578) + (n - 1) as usize * 8);
        self.unlock(l);
        h
    }

    /// pop_holder with the registry's reports when none is left (the game then faults on the null cell).
    unsafe fn take_holder(&self, reg: usize) -> usize {
        let h = self.pop_holder(reg);
        if h != 0 {
            return h;
        }
        self.report(reg);
        let h = self.pop_holder(reg);
        if h != 0 {
            return h;
        }
        self.report(reg);
        self.game(TEXTURE_DUMP, &[reg as u64, 0]);
        0
    }

    /// A free NVN texture object popped from the registry's stack, its count raised.
    unsafe fn new_texture_object(&self, reg: usize) -> usize {
        let l = reg + 0x510;
        self.lock(l);
        let n = rd::<i32>(reg + 0x590);
        let obj = if n < 1 {
            0
        } else {
            wr::<i32>(reg + 0x590, n - 1);
            rd::<usize>(rd::<usize>(reg + 0x598) + (n - 1) as usize * 8)
        };
        self.unlock(l);
        atom(obj + 0x80).fetch_add(1, AcqRel);
        obj
    }

    /// The texture object and holder returned to the registry's stacks (a failed registration).
    unsafe fn give_back(&self, reg: usize, holder: usize) {
        let l = reg + 0x510;
        self.lock(l);
        let obj = rd::<usize>(holder);
        let old = atom(obj + 0x80).fetch_sub(1, AcqRel);
        if old == 1 {
            self.nvn(PFN_TEXTURE_FINALIZE, &[obj as u64]);
            atom(reg + 0x808).fetch_sub(1, AcqRel);
            let n = rd::<i32>(reg + 0x590);
            if n < rd::<i32>(reg + 0x594) {
                wr::<usize>(rd::<usize>(reg + 0x598) + n as usize * 8, rd::<usize>(holder));
                wr::<i32>(reg + 0x590, n + 1);
            }
        }
        wr::<usize>(holder, 0);
        let n = rd::<i32>(reg + 0x570);
        if n < rd::<i32>(reg + 0x574) {
            wr::<usize>(rd::<usize>(reg + 0x578) + n as usize * 8, holder);
            wr::<i32>(reg + 0x570, n + 1);
        }
        self.unlock(l);
    }

    /// The NVN texture the description (main+0xa52b64 param_3 layout) and storage give, in a builder.
    unsafe fn build(&self, bp: u64, desc: usize, storage: usize, offset: u32) {
        let device = rd::<usize>(self.device_object() + 0x30) as u64;
        let format = rd::<u16>(desc + 6) as u64;
        self.nvn(PFN_SET_DEVICE, &[bp, device]);
        self.nvn(PFN_SET_DEFAULTS, &[bp]);
        self.nvn(PFN_SET_TARGET, &[bp, rd::<u16>(desc + 0xa) as u64]);
        self.nvn(PFN_SET_WIDTH, &[bp, rd::<u16>(desc) as u64]);
        self.nvn(PFN_SET_HEIGHT, &[bp, rd::<u16>(desc + 2) as u64]);
        self.nvn(PFN_SET_DEPTH, &[bp, rd::<u16>(desc + 4) as u64]);
        self.nvn(PFN_SET_LEVELS, &[bp, rd::<u8>(desc + 9) as u64]);
        self.nvn(PFN_SET_FORMAT, &[bp, format]);
        self.nvn(PFN_SET_SWIZZLE, &[bp, rd::<u8>(desc + 0x20) as u64, rd::<u8>(desc + 0x21) as u64, rd::<u8>(desc + 0x22) as u64, rd::<u8>(desc + 0x23) as u64]);
        self.nvn(PFN_SET_SAMPLES, &[bp, rd::<u8>(desc + 8) as u64]);
        self.nvn(PFN_SET_DEPTH_STENCIL_MODE, &[bp, 0]);
        let mut bits = rd::<u8>(desc + 0x24) as u32;
        let mut flags = 0u32;
        if bits & 1 != 0 {
            let mut stride = rd::<u16>(desc + 0x26) as u32;
            if stride == 0 {
                let found = (0..0x5d).find(|&k| rd::<u32>(self.b + FORMATS + 4 * k) as u64 == format).unwrap_or(0);
                let texel = rd::<u8>(self.b + FORMAT_INFO + found * 0x14) as u32;
                let mut align = 0u32;
                self.nvn(PFN_DEVICE_GET_INTEGER, &[device, 0x39, &mut align as *mut u32 as u64]);
                stride = (align.wrapping_add(texel.wrapping_mul(rd::<u16>(desc) as u32))).wrapping_sub(1) & align.wrapping_neg();
            }
            self.nvn(PFN_SET_STRIDE, &[bp, stride as i32 as i64 as u64]);
            bits = rd::<u8>(desc + 0x24) as u32;
            flags = 0x40;
        }
        if bits >> 4 & 1 != 0 {
            flags |= 0x20;
        }
        if bits >> 5 & 1 != 0 {
            flags |= 4;
        }
        let depth_format = (format as u32).wrapping_sub(0x32);
        let mut high = (bits & 4) << 7;
        if bits >> 3 & 1 != 0 {
            high |= 2;
        }
        let mut low = high | 8;
        if depth_format > 4 && bits & 2 == 0 {
            low = high;
        }
        let mut all = low;
        if depth_format < 5 {
            high |= 8;
            let caps = rd::<u32>(self.registry() + 0x800);
            if caps >> 10 & 1 != 0 {
                high = low | 0x80;
            }
            all = high;
            if caps >> 11 & 1 != 0 && format == 0x32 {
                all |= 0x100;
            }
        }
        self.nvn(PFN_SET_FLAGS, &[bp, (all | flags) as u64]);
        self.nvn(PFN_SET_STORAGE, &[bp, storage as u64, offset as u64]);
        self.nvn(PFN_GET_STORAGE_SIZE, &[bp]);
    }

    /// The registry's texture pool slot taken for `obj` and registered with the texture pool; the texture id, or -1.
    unsafe fn register_in_pool(&self, reg: usize, obj: usize, handle: u64) -> i32 {
        for _ in 0..2 {
            let mut n = rd::<u32>(reg + 0x530);
            let start = n.wrapping_sub(1) & atom(reg + 0x5a4).fetch_add(1, AcqRel);
            let mut i = start;
            loop {
                let idx = if n <= i { 0 } else { i };
                let slots = rd::<usize>(reg + 0x538);
                let ent = slots + idx as i32 as isize as usize * 0x20;
                while rd::<i32>(ent) == -1 {
                    if atom(ent).compare_exchange(-1i32 as u32, 1, AcqRel, std::sync::atomic::Ordering::Acquire).is_ok() {
                        let dev = self.device_object();
                        let id = i + rd::<u16>(reg + 0x5a2) as u32;
                        self.lock(dev + 0x118);
                        self.nvn(PFN_POOL_REGISTER_TEXTURE, &[(dev + 0x58) as u64, id as u64, obj as u64, handle]);
                        self.unlock(dev + 0x118);
                        wr::<usize>(ent + 0x18, obj);
                        let flags = self.nvn(PFN_TEXTURE_GET_FLAGS, &[obj as u64]) as u32;
                        wr::<u32>(ent + 4, flags >> 3 & 1);
                        atom(reg + 0x5a8).fetch_add(1, AcqRel);
                        return id as i32;
                    }
                }
                let next = atom(reg + 0x5a4).fetch_add(1, AcqRel);
                n = rd::<u32>(reg + 0x530);
                i = n.wrapping_sub(1) & next;
                if i == start {
                    break;
                }
            }
            self.report(reg);
        }
        -1
    }

    /// A registered texture's holder stored in its slot; the descriptor pool's entry reset when the texture has the
    /// flag (CPU-visible descriptors).
    unsafe fn finish_slot(&self, reg: usize, id: u32, holder: usize) {
        let ent = self.entry(reg, id);
        wr::<usize>(ent + 0x10, holder);
        if rd::<u32>(ent + 4) & 1 == 0 {
            return;
        }
        let pool = rd::<usize>(reg + 0x798);
        let mut off = (rd::<u16>(rd::<usize>(holder) + 0x84) as u32).wrapping_mul(0x20);
        let range = |off: u32| {
            let a = off as u64 & 0xffff_ffc0;
            (a, ((off as u64 + 0x4f) & 0x1_ffff_ffc0) - a)
        };
        if pool != 0 {
            let mut adj = 0i32;
            if rd::<usize>(pool + 0x110) != 0 {
                adj = (rd::<u64>(reg + 0x790) as i32).wrapping_sub(rd::<i32>(rd::<usize>(pool + 0x110) + 0x18));
            }
            off = off.wrapping_add(adj as u32);
            if self.nvn(PFN_MEMORY_POOL_GET_FLAGS, &[pool as u64]) as u32 >> 2 & 1 != 0 {
                let (a, n) = range(off);
                self.nvn(PFN_MEMORY_POOL_INVALIDATE, &[pool as u64, a, n]);
            }
        }
        let map = rd::<usize>(rd::<usize>(reg + 0x798) + 0x100);
        wr::<u64>(map + off as usize, 1);
        wr::<u64>(map + off as usize + 8, 0);
        if pool != 0 && self.nvn(PFN_MEMORY_POOL_GET_FLAGS, &[pool as u64]) as u32 >> 2 & 1 != 0 {
            let (a, n) = range(off);
            self.nvn(PFN_MEMORY_POOL_FLUSH, &[pool as u64, a, n]);
        }
    }

    /// main+0xa5387c(registry, id cell, handle, label, flag): the texture of the id (or a new object) registered again
    /// with a handle; the new id.
    unsafe fn re_register(&self, reg: usize, id: &mut u32, handle: u64, label: u64) -> i32 {
        let holder = self.take_holder(reg);
        let obj;
        if *id == u32::MAX {
            obj = self.new_texture_object(reg);
        } else {
            let ent = self.entry(reg, *id);
            obj = rd::<usize>(rd::<usize>(ent + 0x10));
            atom(obj + 0x80).fetch_add(1, AcqRel);
        }
        wr::<usize>(holder, obj);
        let new = self.game(HANDLE_REGISTER, &[reg as u64, obj as u64, handle, label, 0]) as u32 as i32;
        if new == -1 {
            self.lock(reg + 0x510);
            self.game(HOLDER_FREE, &[holder as u64, (reg + 0x590) as u64]);
            let n = rd::<i32>(reg + 0x570);
            if n < rd::<i32>(reg + 0x574) {
                wr::<usize>(rd::<usize>(reg + 0x578) + n as usize * 8, holder);
                wr::<i32>(reg + 0x570, n + 1);
            }
            self.unlock(reg + 0x510);
        } else {
            let ent = self.entry(reg, new as u32);
            wr::<usize>(ent + 0x10, holder);
        }
        new
    }

    /// main+0xa52b64(slot, src, desc, handle, label, flag6, flag7): the texture state of `desc` (an a52b64 description:
    /// width, height, depth, format, samples, levels, target, swizzle, flags, stride) registered in `slot`, backed by
    /// `src` (offset, node, storage object, extra). A null storage releases the slot. Returns 1 when the slot changed or
    /// was released, 0 when it already held this state.
    unsafe fn register(&self, slot: usize, src: usize, desc: usize, handle: u64, label: u64, f6: u32, f7: u32) -> u64 {
        let reg = self.registry();
        let storage = rd::<usize>(src + 8);
        let id = rd::<u32>(slot);
        if storage == 0 {
            if id == u32::MAX {
                return 1;
            }
            self.release(reg, id);
            self.clear_slot(slot);
            return 1;
        }
        if id != u32::MAX {
            let same = storage == rd::<usize>(slot + 0x10)
                && rd::<u32>(src) == rd::<u32>(slot + 8)
                && rd::<u32>(src + 4) == rd::<u32>(slot + 0xc)
                && rd::<u16>(desc) == rd::<u16>(slot + 0x20)
                && rd::<u16>(desc + 2) == rd::<u16>(slot + 0x22)
                && rd::<u16>(desc + 4) == rd::<u16>(slot + 0x24)
                && rd::<u16>(desc + 6) == rd::<u16>(slot + 0x26)
                && rd::<u8>(desc + 8) == rd::<u8>(slot + 0x28)
                && rd::<u8>(desc + 9) == rd::<u8>(slot + 0x29)
                && rd::<u16>(desc + 0xa) == rd::<u16>(slot + 0x2a)
                && rd::<u8>(desc + 0x24) == rd::<u8>(slot + 0x44)
                && rd::<u8>(desc + 0x20) == rd::<u8>(slot + 0x40)
                && rd::<u8>(desc + 0x21) == rd::<u8>(slot + 0x41)
                && rd::<u8>(desc + 0x22) == rd::<u8>(slot + 0x42)
                && rd::<u8>(desc + 0x23) == rd::<u8>(slot + 0x43)
                && f6 & f7 & 1 == 0;
            if same {
                if handle == 0 {
                    return 0;
                }
                let mut cell = id;
                let new = self.re_register(reg, &mut cell, handle, label);
                wr::<i32>(slot, new);
                self.release(reg, id);
                return 1;
            }
            self.release(reg, id);
            self.clear_slot(slot);
        }
        let holder = self.take_holder(reg);
        if holder == 0 {
            return 0;
        }
        let obj = self.new_texture_object(reg);
        wr::<usize>(holder, obj);
        let mut builder = [0u64; 17];
        let bp = builder.as_mut_ptr() as u64;
        self.build(bp, desc, storage, rd::<u32>(src));
        self.p.query(self.b + MEMSET, &[obj as u64, 0, 0x80]);
        self.nvn(PFN_TEXTURE_INITIALIZE, &[obj as u64, bp]);
        atom(self.registry() + 0x808).fetch_add(1, AcqRel);
        if rd::<u8>(reg + 0x50c) >> 2 & 1 == 0 {
            self.nvn(PFN_TEXTURE_SET_DEBUG_LABEL, &[obj as u64, label]);
        }
        let mut new = self.register_in_pool(reg, obj, handle);
        if new != -1 {
            self.finish_slot(reg, new as u32, holder);
        } else {
            self.give_back(reg, holder);
            new = -1;
        }
        wr::<i32>(slot, new);
        wr::<u32>(slot + 8, rd(src));
        wr::<u32>(slot + 0xc, rd(src + 4));
        wr::<u64>(slot + 0x10, rd(src + 8));
        wr::<u64>(slot + 0x18, rd(src + 0x10));
        std::ptr::copy_nonoverlapping(desc as *const u8, (slot + 0x20) as *mut u8, 0x28);
        1
    }
}

/// main+0xa52b64 (see Env::register); `src` is 24 bytes (offset, node, storage object, extra).
pub(super) unsafe fn register(p: &Port, name: &'static str, slot: usize, src: usize, desc: usize, handle: u64, label: u64, f6: u32, f7: u32) -> R<u64> {
    if p.m.stops() {
        return Err(name);
    }
    p.flush();
    Ok(Env { p, b: p.base }.register(slot, src, desc, handle, label, f6, f7))
}

/// main+0x7f0ad4(pool, w, &name, format, width, height, levels, extra, _, _, flag11, flag12): a temporary target (its
/// texture state), from the pool's cache of identical ones or a new one in a memory set.
pub(super) unsafe fn allocate(p: &Port, name: &'static str, args: &[u64]) -> R<u64> {
    if p.m.stops() {
        return Err(name);
    }
    assert!(args.len() == 12, "temporary target allocation: {} arguments", args.len());
    p.flush();
    Ok(allocate_with(p, args))
}

/// The memory requirements of a target (the node's block at +0xb8, then the name).
struct Request {
    words: [u64; 8],
}

impl Request {
    fn at(&self, o: usize) -> usize {
        self.words.as_ptr() as usize + o
    }
}

unsafe fn allocate_with(p: &Port, args: &[u64]) -> u64 {
    let b = p.base;
    let (pool, w, name_ref) = (args[0] as usize, args[1], args[2] as usize);
    let (format, width, height, levels) = (args[3] as u32, args[4] as u32, args[5] as u32, args[6] as u16);
    let extra = args[7] as usize;
    let (flag11, flag12) = (args[10] as u8, args[11] as u8);
    let thread = match p.query(b + THREAD_INDEX, &[rd::<u32>(rd::<usize>(b + TLS_KEY)) as u64]) {
        0 => p.query(b + THREAD_INDEX_ANY, &[]) as u32 as usize,
        v => (v as u32).wrapping_sub(1) as usize,
    };
    let lock_a = pool + 0x2238;
    let lock_b = pool + 0x2258;

    let pool_flags = rd::<u32>(pool + 8);
    let mut flags = 1u32;
    if flag11 & 1 == 0 {
        flags = pool_flags >> 4 & 1;
    }
    if extra != 0 {
        flags |= 2;
    }
    let high = pool_flags >> 5;
    flags = (high & 4) | if flag12 & 1 == 0 { 0 } else { 0x10 } | (high & 8) | flags;
    let mut crc = crc_step(0xffff_ffff, 1u64 << 32 | format as u64, 8);
    crc = crc_step(crc, (height as u64) << 32 | width as u64, 8);
    crc = crc_step(crc, 0x1_0000_0000 | (levels as u64) << 48, 8);
    let hash = !crc_step(crc, flags as u64, 4);
    let mut key = [0u32; 8];
    key[0] = format;
    key[1] = 1;
    key[2] = width;
    key[3] = height;
    key[5] = 1 | (levels as u32) << 16;
    key[6] = flags;
    key[7] = hash;
    let key_p = key.as_ptr() as u64;
    let e = Env { p, b };

    let same_key = |n: usize| {
        rd::<u32>(n + 0x144) == hash
            && rd::<u32>(n + 0x128) == format
            && rd::<u32>(n + 0x12c) == 1
            && rd::<u32>(n + 0x130) == width
            && rd::<u32>(n + 0x134) == height
            && rd::<u32>(n + 0x138) == 0
            && rd::<u16>(n + 0x13c) == 1
            && rd::<u16>(n + 0x13e) == levels
            && rd::<u32>(n + 0x140) == flags
    };
    // A node nothing refers to, taken off the free list and out of its old bucket; under lock A.
    let reclaim = || -> usize {
        let off = rd::<i32>(pool + 0x2234) as isize as usize;
        let mut node = 0usize;
        if rd::<usize>(pool + 0x2228) != pool + 0x2220 {
            let root = (pool + 0x2220).wrapping_sub(off);
            let mut n = rd::<usize>(pool + 0x2228).wrapping_sub(off);
            loop {
                if rd::<u8>(n + 0x126) == 0 {
                    unlink(n.wrapping_add(off));
                    wr::<i32>(pool + 0x2230, rd::<i32>(pool + 0x2230) - 1);
                    node = n;
                    break;
                }
                n = rd::<usize>(n.wrapping_add(off) + 8).wrapping_sub(off);
                if n == root {
                    break;
                }
            }
        }
        let used = rd::<i32>(pool + 0xa10) - rd::<i32>(pool + 0x2230);
        if (rd::<u16>(pool + 0x22a8) as i32) < used {
            wr::<u16>(pool + 0x22a8, used as u16);
        }
        let bk = pool + rd::<u8>(node + 0x144) as usize * 0x18;
        let link = node.wrapping_add(rd::<i32>(bk + 0xa34) as isize as usize);
        if rd::<usize>(link) != 0 || rd::<usize>(link + 8) != 0 {
            unlink(link);
            wr::<i32>(bk + 0xa30, rd::<i32>(bk + 0xa30) - 1);
        }
        node
    };
    // main+0xa52b64 for a node whose backing is dropped.
    let flag6 = |n: usize| -> u32 {
        let kind = rd::<u8>(n + 0xa0) as u32;
        (rd::<u8>(n + 0x54) >> 1 & 1 != 0 && kind > 0x11 && kind.wrapping_sub(0x2f) > 0x29) as u32
    };

    // The cache: a node of this key, or a fresh one.
    e.lock(lock_a);
    let bk = pool + (hash & 0xff) as usize * 0x18 + 0xa20;
    let mut cached = 0usize;
    if rd::<i32>(bk + 0x10) != 0 && rd::<usize>(bk + 8) != bk {
        let off = rd::<i32>(bk + 0x14) as isize as usize;
        let root = bk.wrapping_sub(off);
        let mut n = rd::<usize>(bk + 8).wrapping_sub(off);
        loop {
            if same_key(n) {
                wr::<u8>(n + 0x126, rd::<u8>(n + 0x126).wrapping_add(1));
                cached = n;
                break;
            }
            n = rd::<usize>(n.wrapping_add(off) + 8).wrapping_sub(off);
            if n == root {
                break;
            }
        }
    }
    let mut node = 0usize;
    if cached != 0 {
        e.unlock(lock_a);
    } else {
        node = reclaim();
        e.unlock(lock_a);
        e.game(NODE_SETUP, &[node as u64, key_p]);
    }
    let source = if cached != 0 { cached } else { node };
    let mut req = Request { words: [0; 8] };
    std::ptr::copy_nonoverlapping((source + 0xb8) as *const u8, req.words.as_mut_ptr() as *mut u8, 0x38);
    let name = rd::<u64>(name_ref);
    req.words[7] = name;
    let req_head = rd::<u32>(req.at(0));
    let req_key = rd::<u16>(req.at(4));
    let req_kind = rd::<u16>(req.at(6));
    let req_align = rd::<i32>(req.at(8));
    let req_pre = rd::<i32>(req.at(0x10));
    let req_tail = rd::<u64>(req.at(0x18));
    let req_out = rd::<u64>(req.at(0x20)) != 0;
    let req_out_align = rd::<i32>(req.at(0x28));
    let req_size = rd::<u64>(req.at(0x30));
    let mask = (req_align - 1) as u32;
    let neg = (req_align as u32).wrapping_neg();
    let req_p = req.at(0) as u64;

    // A block of memory: the first set with a free one that fits.
    e.lock(lock_b);
    let frame_byte = pool + thread * 0x280 + 0x28c;
    let sets = rd::<u32>(pool + 0x2298);
    let mut first_empty = u32::MAX;
    let mut chosen = u32::MAX;
    let mut blk = 0usize;
    'sets: for i in 0..sets {
        let set = rd::<usize>(rd::<usize>(pool + 0x22a0) + i as usize * 8);
        if set == 0 {
            if first_empty == u32::MAX {
                first_empty = i;
            }
            continue;
        }
        let mut fi = rd::<u8>(frame_byte) as u32;
        if rd::<u32>(set + 0x40) <= fi {
            fi = 0;
        }
        let f = rd::<usize>(set + 0x48) + fi as usize * 0xd8;
        if rd::<u64>(f + 0x10) == 0 {
            continue;
        }
        let free_off = rd::<i32>(f + 0x74) as isize as usize;
        let mut head = rd::<usize>(f + 0x68);
        if rd::<i32>(f + 0x70) < 1 {
            head = 0;
        }
        let mut cur = head.wrapping_sub(free_off);
        if head == 0 || cur == 0 {
            continue;
        }
        let want = if rd::<u8>(f + 0xd0) & 1 != 0 { req_size.wrapping_add(0xffff) & 0xffff_ffff_ffff_0000 } else { req_size };
        let found = loop {
            let have = rd::<u64>(cur + 0x28);
            if want <= have {
                break cur;
            }
            let next = rd::<usize>(cur + free_off + 8);
            if next == f + 0x60 {
                continue 'sets;
            }
            cur = next.wrapping_sub(free_off);
        };
        let blk_i = found;
        if want < rd::<u64>(blk_i + 0x28) {
            // Split off the rest as a new free block.
            let mut spare = 0usize;
            if rd::<i32>(f + 0x88) >= 1 {
                spare = rd::<usize>(f + 0x78);
                unlink(spare);
                wr::<i32>(f + 0x88, rd::<i32>(f + 0x88) - 1);
            }
            let rest = if spare != 0 { spare.wrapping_sub(rd::<i32>(f + 0x8c) as isize as usize) } else { 0 };
            let have = rd::<u64>(blk_i + 0x28);
            wr::<u64>(rest + 0x28, have - want);
            wr::<u32>(rest + 0x14, rd(blk_i + 0x14));
            wr::<u64>(rest + 0x18, rd(blk_i + 0x18));
            wr::<u64>(rest + 0x20, rd(blk_i + 0x20));
            wr::<u32>(rest + 0x10, rd::<u32>(blk_i + 0x10).wrapping_add(want as u32));
            let after = blk_i + free_off;
            let new_link = rest + free_off;
            let next = rd::<usize>(after + 8);
            wr::<usize>(after + 8, new_link);
            wr::<usize>(new_link, after);
            wr::<usize>(new_link + 8, next);
            if next != 0 {
                wr::<usize>(next, new_link);
            }
            wr::<i32>(f + 0x70, rd::<i32>(f + 0x70) + 1);
        }
        wr::<u64>(blk_i + 0x28, want);
        wr::<u32>(blk_i + 0x60, 0);
        let mut offset = rd::<u32>(blk_i + 0x10);
        let mut dword = rd::<u32>(blk_i + 0x14);
        wr::<u64>(blk_i + 0x88, name);
        wr::<u64>(blk_i + 0x68, 0);
        wr::<u64>(blk_i + 0x70, 0);
        let table = rd::<usize>(f + 0x30);
        let mut tail_a = rd::<u64>(blk_i + 0x18);
        let mut tail_b = rd::<u64>(blk_i + 0x20);
        let mut set_id = -1i16;
        if table != 0 && rd::<i32>(table) >= 1 {
            let mut entry = rd::<usize>(table + 8) + 8;
            for _ in 0..rd::<i32>(table) {
                if rd::<u16>(entry) == req_key {
                    let obj = rd::<usize>(entry - 8);
                    set_id = req_key as i16;
                    if rd::<u64>(obj + 0x30) != 0 {
                        let owner = rd::<usize>(obj + 0x10);
                        let (add, dw) = if owner == 0 {
                            (0u32, 0u32)
                        } else {
                            let a = if rd::<usize>(owner + 0x110) == 0 {
                                0
                            } else {
                                rd::<u32>(obj + 8).wrapping_sub(rd::<u32>(rd::<usize>(owner + 0x110) + 0x18))
                            };
                            (a, rd::<u32>(owner + 0x10c))
                        };
                        offset = add.wrapping_add(offset);
                        dword = dw;
                        tail_a = owner as u64;
                        tail_b = obj as u64;
                    }
                    break;
                }
                entry += 16;
            }
        }
        wr::<i16>(blk_i + 0x78, set_id);
        wr::<u16>(blk_i + 0x7a, req_kind);
        wr::<u64>(blk_i + 0x38, tail_a);
        wr::<u64>(blk_i + 0x40, tail_b);
        let mut at = offset.wrapping_add(mask) & neg;
        wr::<u32>(blk_i + 0x30, at);
        wr::<u32>(blk_i + 0x34, dword);
        at = at.wrapping_add(req_pre as u32);
        let tail_at;
        if req_tail == 0 {
            wr::<u64>(blk_i + 0x50, 0);
            wr::<u64>(blk_i + 0x58, 0);
            tail_at = 0;
        } else {
            wr::<u32>(blk_i + 0x4c, dword);
            wr::<u64>(blk_i + 0x50, tail_a);
            wr::<u64>(blk_i + 0x58, tail_b);
            at = at.wrapping_add(mask) & neg;
            tail_at = at;
        }
        wr::<u32>(blk_i + 0x48, tail_at);
        if extra != 0 && req_out {
            wr::<u32>(extra, at.wrapping_add(req_out_align as u32).wrapping_sub(1) & (req_out_align as u32).wrapping_neg());
            wr::<u32>(extra + 4, dword);
            wr::<u64>(extra + 8, tail_a);
            wr::<u64>(extra + 0x10, tail_b);
        }
        wr::<u32>(blk_i + 0x7c, req_head);
        // From the free list to the used list.
        unlink(blk_i + free_off);
        let used_link = blk_i + rd::<i32>(f + 0x5c) as isize as usize;
        wr::<i32>(f + 0x70, rd::<i32>(f + 0x70) - 1);
        let last = rd::<usize>(f + 0x48);
        wr::<usize>(f + 0x48, used_link);
        wr::<usize>(used_link, last);
        wr::<usize>(used_link + 8, f + 0x48);
        if last != 0 {
            wr::<usize>(last + 8, used_link);
        }
        wr::<i32>(f + 0x58, rd::<i32>(f + 0x58) + 1);
        wr::<u64>(f + 0x28, rd::<u64>(f + 0x28).wrapping_add(rd::<u64>(blk_i + 0x28)));
        // Overlaps with the set's other regions.
        if rd::<u64>(blk_i + 0x68) == 0 {
            wr::<u16>(blk_i + 0x80, 0);
            let start = rd::<u32>(blk_i + 0x10) as u64;
            if rd::<usize>(f + 0xa8) != f + 0xa0 {
                let roff = rd::<i32>(f + 0xb4) as isize as usize;
                let end = rd::<u64>(blk_i + 0x28).wrapping_add(start);
                let (mut b12, mut b13) = (false, false);
                let mut n = rd::<usize>(f + 0xa8).wrapping_sub(roff);
                loop {
                    let (s, en) = (rd::<u64>(n + 0x10), rd::<u64>(n + 0x18));
                    if (start >= s && start < en) || (s < end && end <= en) || (start <= s && en <= end) {
                        let same_set = rd::<i16>(n + 0x20) == rd::<i16>(blk_i + 0x78) && rd::<i32>(n + 0x24) == rd::<i32>(blk_i + 0x7c);
                        let same_kind = rd::<i16>(n + 0x22) == rd::<i16>(blk_i + 0x7a);
                        let (mut again, mut exit) = (false, false);
                        if same_set {
                            if same_kind {
                                again = b12;
                            } else {
                                b13 = true;
                                wr::<u8>(blk_i + 0x81, 1);
                                exit = b12;
                            }
                            if !again && !exit {
                                b12 = false;
                            }
                        } else {
                            wr::<u8>(blk_i + 0x80, 1);
                            if same_kind {
                                again = true;
                            } else {
                                wr::<u8>(blk_i + 0x81, 1);
                                exit = true;
                            }
                        }
                        if again && !exit {
                            if b13 {
                                exit = true;
                            } else {
                                b13 = false;
                                b12 = true;
                            }
                        }
                        if exit {
                            break;
                        }
                    }
                    n = rd::<usize>(n + roff + 8).wrapping_sub(roff);
                    if n == (f + 0xa0).wrapping_sub(roff) {
                        break;
                    }
                }
            }
        } else {
            wr::<u8>(blk_i + 0x80, 1);
        }
        if rd::<u8>(pool + 0xa) & 1 != 0 {
            e.game(DEBUG_BLOCK, &[f as u64]);
        }
        // Another set whose last free block starts after the end of the first free one of its fourth frame: the block
        // is handed back and the next set tried.
        let mut spread = false;
        for k in 0..sets {
            let s2 = rd::<usize>(rd::<usize>(pool + 0x22a0) + k as usize * 8);
            if s2 == 0 {
                continue;
            }
            let mut idx = rd::<u8>(frame_byte) as u32;
            if rd::<u32>(s2 + 0x40) <= idx {
                idx = 0;
            }
            let regions = rd::<usize>(s2 + 0x48);
            let g = regions + idx as usize * 0xd8;
            let fourth = regions + if rd::<u32>(s2 + 0x40) < 4 { 0 } else { 3 } * 0xd8;
            let mut last = rd::<usize>(g + 0x60);
            if rd::<i32>(g + 0x70) < 1 {
                last = 0;
            }
            let last_item = last.wrapping_sub(rd::<i32>(g + 0x74) as isize as usize);
            let start = if last == 0 || last_item == 0 { 0 } else { rd::<u32>(last_item + 0x10) };
            let mut first = rd::<usize>(fourth + 0x68);
            if rd::<i32>(fourth + 0x70) < 1 {
                first = 0;
            }
            let first_item = first.wrapping_sub(rd::<i32>(fourth + 0x74) as isize as usize);
            let end = if first == 0 || first_item == 0 { 0 } else { rd::<u32>(first_item + 0x10).wrapping_add(rd::<u32>(first_item + 0x28)) };
            spread |= end < start;
        }
        if spread {
            e.game(BLOCK_RELEASE, &[f as u64, blk_i as u64]);
            continue;
        }
        blk = blk_i;
        chosen = i;
        break;
    }
    if blk == 0 {
        // No set had room: a new one in an empty slot.
        let size = rd::<u64>(pool + 0x2290);
        let mut heap = rd::<usize>(pool + 0x2288);
        if size == 0 || heap == 0 || first_empty == u32::MAX {
            e.game(FRAME_LOCK_FAILED, &[pool as u64]);
            return 0;
        }
        let want = req_size.max(size);
        let set_flags = if pool_flags & 0x80 != 0 { 0x104 } else { 4 };
        let obj = if rd::<usize>(rd::<usize>(b + HEAP_HOLDER)) == 0 {
            e.game(HEAP_OBJECT, &[8, 0x50])
        } else {
            let o = e.p.query(rd::<usize>(rd::<usize>(heap) + 0x30), &[heap as u64, 0x50, 8]);
            heap = rd::<usize>(pool + 0x2288);
            o
        } as usize;
        e.game(SET_CREATE, &[obj as u64, 1, first_empty as u64, rd::<u32>(pool + 0xa10) as u64, want.wrapping_add(0xffff) & 0xffff_ffff_ffff_0000, set_flags, heap as u64]);
        let regions = rd::<usize>(obj + 0x48);
        let mut idx = rd::<u8>(frame_byte) as u32;
        if rd::<u32>(obj + 0x40) <= idx {
            idx = 0;
        }
        let slot = if rd::<u32>(pool + 0x2298) <= first_empty { 0 } else { first_empty };
        wr::<usize>(rd::<usize>(pool + 0x22a0) + slot as usize * 8, obj);
        blk = e.game(SET_ALLOCATE, &[(regions + idx as usize * 0xd8) as u64, req_p, extra as u64, 1]) as usize;
        if blk == 0 {
            e.game(FRAME_LOCK_FAILED, &[pool as u64]);
            return 0;
        }
        chosen = first_empty;
    }
    let slot = if rd::<u32>(pool + 0x2298) <= chosen { 0 } else { chosen };
    let frame = rd::<u32>(rd::<usize>(rd::<usize>(b + FRAME_HOLDER)) + 0xc);
    wr::<u32>(rd::<usize>(rd::<usize>(pool + 0x22a0) + slot as usize * 8) + 0x38, frame);
    if pool_flags >> 13 & 1 != 0 {
        wr::<u8>(blk + 0x80, 1);
    } else if pool_flags >> 14 & 1 != 0 {
        wr::<u8>(blk + 0x80, 0);
    }
    e.unlock(lock_b);

    // The node: reused as it is (same key, same memory), or set up again.
    let mut fresh = true;
    if cached != 0 {
        e.lock(lock_a);
        wr::<u8>(cached + 0x126, rd::<u8>(cached + 0x126).wrapping_sub(1));
        let mut matched = false;
        if rd::<u8>(pool + 0xa) >> 1 & 1 == 0 {
            let bk2 = pool + rd::<u8>(cached + 0x144) as usize * 0x18;
            let off2 = rd::<i32>(bk2 + 0xa34) as isize as usize;
            let link = cached.wrapping_add(off2);
            let mut cur = if rd::<usize>(link) == 0 && rd::<usize>(link + 8) == 0 {
                let head = if rd::<i32>(bk2 + 0xa30) < 1 { 0 } else { rd::<usize>(bk2 + 0xa28) };
                if head != 0 { head.wrapping_sub(off2) } else { 0 }
            } else {
                cached
            };
            if cur != 0 {
                fresh = false;
                loop {
                    if rd::<u32>(cur + 0x144) != hash {
                        break;
                    }
                    if same_key(cur)
                        && rd::<u64>(cur + 8) == rd::<u64>(blk + 0x38)
                        && rd::<u32>(cur) == rd::<u32>(blk + 0x30)
                        && rd::<u32>(cur + 4) == rd::<u32>(blk + 0x34)
                        && rd::<u64>(cur + 0x20) == rd::<u64>(blk + 0x50)
                        && rd::<u32>(cur + 0x18) == rd::<u32>(blk + 0x48)
                        && rd::<u32>(cur + 0x1c) == rd::<u32>(blk + 0x4c)
                    {
                        unlink(cur.wrapping_add(rd::<i32>(pool + 0x2234) as isize as usize));
                        wr::<i32>(pool + 0x2230, rd::<i32>(pool + 0x2230) - 1);
                        unlink(cur.wrapping_add(off2));
                        wr::<i32>(bk2 + 0xa30, rd::<i32>(bk2 + 0xa30) - 1);
                        if rd::<u8>(cur + 0x123) & 1 == 0 && rd::<i8>(pool + 9) >= 0 {
                            e.unlock(lock_a);
                        } else {
                            wr::<u64>(cur, 0);
                            wr::<u64>(cur + 8, 0);
                            wr::<u64>(cur + 0x10, 0);
                            let zeros = [0u64; 3];
                            e.register(cur + 0x58, zeros.as_ptr() as usize, cur + 0x30, 0, rd(cur + 0xa8), flag6(cur), 1);
                            e.unlock(lock_a);
                            e.game(NODE_SETUP, &[cur as u64, key_p]);
                            fresh = true;
                        }
                        node = cur;
                        matched = true;
                        break;
                    }
                    let next = rd::<usize>(cur.wrapping_add(off2) + 8);
                    cur = if next != bk2 + 0xa20 { next.wrapping_sub(off2) } else { 0 };
                    if cur == 0 {
                        break;
                    }
                }
            }
        }
        if !matched {
            node = reclaim();
            e.unlock(lock_a);
            e.game(NODE_SETUP, &[node as u64, key_p]);
            fresh = true;
        }
    }

    wr::<usize>(node + 0xf8, pool + thread * 0x280 + 0x10);
    wr::<u8>(node + 0x121, 0);
    wr::<u8>(node + 0x122, chosen as u8);
    wr::<usize>(node + 0xb0, blk);
    let backed = rd::<u8>(blk + 0x80);
    let reinit = fresh || backed == 1;
    // The block's placement and its tail, as the attach functions take them.
    let place = |at: usize| -> [u64; 3] { [rd(at), rd(at + 8), rd(at + 0x10)] };
    if w == 0 {
        if reinit {
            let a = place(blk + 0x30);
            e.game(NODE_ATTACH, &[node as u64, a.as_ptr() as u64, ((backed != 1) as u64) << 1]);
            if rd::<u64>(rd::<usize>(node + 0xb0) + 0x50) != 0 {
                let t = place(rd::<usize>(node + 0xb0) + 0x48);
                e.game(NODE_ATTACH_TAIL, &[node as u64, t.as_ptr() as u64]);
            }
        }
    } else {
        let mut state = rd::<u32>(pool + 8);
        if state >> 9 & 1 != 0 && rd::<u8>(blk + 0x81) != 0 {
            p.barrier(rd::<usize>(w as usize + 0xb8), 0x101);
            state = rd::<u32>(pool + 8);
        }
        if state >> 10 & 1 != 0 {
            let kind = rd::<u8>(node + 0xa0) as u32;
            let beyond = kind.wrapping_sub(0x59) > 3;
            if backed == 0 {
                e.game(TARGET_TRANSITION, &[node as u64, name_ref as u64, fresh as u64, (backed != 1) as u64]);
            } else {
                e.game(TARGET_TRANSITION, &[node as u64, name_ref as u64, fresh as u64, (beyond || backed != 1) as u64]);
                if beyond {
                    let zeros = [0u64; 2];
                    e.game(BARRIER_COPY, &[rd::<usize>(rd::<usize>(b + REGISTRY)) as u64, w, node as u64, zeros.as_ptr() as u64]);
                }
            }
            return finish(&e, node, pool, blk);
        }
        if reinit {
            let m = rd::<usize>(node + 0xb0);
            let a = place(m + 0x30);
            wr::<u32>(node, rd(m + 0x30));
            wr::<u32>(node + 4, rd(m + 0x34));
            wr::<u64>(node + 8, a[1]);
            wr::<u64>(node + 0x10, a[2]);
            e.register(node + 0x58, a.as_ptr() as usize, node + 0x30, 0, rd(node + 0xa8), flag6(node), (backed == 1) as u32);
            let m = rd::<usize>(node + 0xb0);
            if rd::<u64>(m + 0x50) != 0 {
                let t = place(m + 0x48);
                e.game(NODE_ATTACH_TAIL, &[node as u64, t.as_ptr() as u64]);
            }
        }
    }
    wr::<u64>(node + 0xa8, name);
    register_target_in(&e, node);
    finish(&e, node, pool, blk)
}

/// The debug record of an allocation.
unsafe fn finish(e: &Env, node: usize, pool: usize, blk: usize) -> u64 {
    if rd::<u8>(pool + 8) & 1 != 0 {
        let mut slot = rd::<u8>(node + 0x122) as u32;
        if rd::<u32>(pool + 0x2298) <= slot {
            slot = 0;
        }
        let set = rd::<usize>(rd::<usize>(pool + 0x22a0) + slot as usize * 8);
        let mut fi = rd::<u8>(rd::<usize>(node + 0xf8) + 0x27c) as u32;
        if rd::<u32>(set + 0x40) <= fi {
            fi = 0;
        }
        let f = rd::<usize>(set + 0x48) + fi as usize * 0xd8;
        let label = [(e.b + ALLOC_NAME) as u64];
        let id = e.game(DEBUG_NAME, &[node as u64]);
        let id = [id];
        e.game(DEBUG_ALLOC, &[f as u64, label.as_ptr() as u64, id.as_ptr() as u64, blk as u64]);
    }
    node as u64
}

unsafe fn register_target_in(e: &Env, node: usize) {
    let t = e.b + SWIZZLES + rd::<u8>(node + 0xa0) as usize * 0x10;
    let (b0, w1, w2, w3) = (rd::<u8>(t), rd::<u32>(t + 4), rd::<u32>(t + 8), rd::<u32>(t + 0xc));
    wr::<u32>(node + 0x50, (w2 & 0xff) << 16 | w3 << 24 | (w1 & 0xff) << 8 | b0 as u32);
    e.register(node + 0x58, node, node + 0x30, 0, rd(node + 0xa8), 0, 0);
}
