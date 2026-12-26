// crate::gpu::Backend for the Metal executor.

use crate::gpu::{Backend, Fault, ShaderStage};

pub(crate) struct Metal;
pub(crate) static METAL: Metal = Metal;

impl Backend for Metal {
    fn scales_render_targets(&self) -> bool {
        true
    }

    fn set_program(&self, program: usize, stages: &[ShaderStage]) {
        super::programs::register(program, stages);
    }

    fn submit(&self, lists: &[u64]) {
        super::submit(lists);
    }

    fn present(&self, texture: usize, crop: [i32; 4]) {
        super::present(texture, crop);
    }

    fn submitted_serial(&self) -> u64 {
        super::submitted_serial()
    }

    fn wait_serial(&self, serial: u64, timeout_ns: u64) -> bool {
        super::wait_serial(serial, timeout_ns)
    }

    fn invalidate_mapped_range(&self, addr: usize, len: usize) {
        super::invalidate_mapped(addr, len);
    }

    fn wait_fence(&self, serial: u64, timeout_ns: u64) -> bool {
        // --replay: the frame is being re-executed; the game's thread must not move on until it is done.
        while super::replay_hold() {
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        if timeout_ns == 0 {
            return super::wait_fence(serial, 0);
        }
        let t0 = std::time::Instant::now();
        let done = super::wait_fence(serial, timeout_ns);
        if super::timeline_enabled() {
            use std::sync::atomic::Ordering::Relaxed;
            super::TL_SYNC_US.fetch_add(t0.elapsed().as_micros() as u64, Relaxed);
            if serial >= super::submitted_serial() {
                // Waited for the newest submit: the time since it was encoded is the GPU tail.
                if let Some(us) = super::since_last_submit_us() {
                    super::TL_TAIL_US.fetch_add(us, Relaxed);
                }
            }
        }
        done
    }

    fn presented_frames(&self) -> u64 {
        super::presented_frames()
    }

    fn pick_object(&self, at: [f32; 2], named_from: u64) -> bool {
        let Some(g) = super::GFX.get() else { return false };
        g.state.lock().unwrap().pick = Some(super::pick::Pick::new(at, named_from));
        super::pick::PENDING.store(true, std::sync::atomic::Ordering::Release);
        true
    }

    fn picked_object(&self) -> Option<(u64, f32, Vec<u64>)> {
        super::GFX.get()?.picked()
    }

    fn main_depth(&self, storage: u64, viewport: Option<(i32, i32, i32, i32)>) {
        // Asked every frame from the game's threads: the renderer's state (held while it encodes) only when it changes.
        static LAST: std::sync::Mutex<(u64, Option<(i32, i32, i32, i32)>)> = std::sync::Mutex::new((0, None));
        let mut last = LAST.lock().unwrap();
        if *last == (storage, viewport) {
            return;
        }
        if let Some(g) = super::GFX.get() {
            let mut st = g.state.lock().unwrap();
            st.main_depth = storage;
            st.main_viewport = viewport;
            *last = (storage, viewport);
        }
    }

    fn outline_objects(&self, objects: Vec<u64>, blocks: Vec<u64>, color: [f32; 4]) -> bool {
        let Some(g) = super::GFX.get() else { return false };
        let mut st = g.state.lock().unwrap();
        match st.outline.as_mut() {
            _ if objects.is_empty() => st.outline = None,
            Some(o) => (o.objects, o.blocks, o.color) = (objects, blocks, color),
            None => st.outline = Some(super::outline::Outline::new(objects, blocks, color)),
        }
        true
    }

    fn early_fence_holds(&self, page: usize) -> bool {
        super::fence_guard::holds(page)
    }

    fn disc_reprotect(&self, addr: usize, len: usize) {
        unsafe { super::tex_backing::disc_reprotect(addr, len) };
    }

    fn access_fault(&self, f: &Fault) -> bool {
        unsafe {
            super::report_guard::fault(f.addr, f.pc, f.lr, f.write)
                || super::rt_guard::fault(f.addr, f.pc, f.lr, super::report_guard::may_wait(f.pc, f.lr), f.write, f.ctx)
                || super::tex_backing::fault(f.addr, f.pc, f.lr, f.write)
                // dirty_track would claim pages it once tracked and unprotect them without waiting: this goes first.
                || super::fence_guard::fault(f.addr)
        }
    }

    fn late_access_fault(&self, f: &Fault) -> bool {
        super::early_fence()
            && unsafe { super::early_fence_fault(f.addr, f.pc, f.write, f.lr, f.fp) }
    }

    fn describe_page(&self, addr: usize) -> String {
        super::describe_fault_page(addr)
    }

    fn pages_reprotected(&self, addr: usize, len: usize) {
        unsafe {
            super::report_guard::reprotect_held(addr, len);
            super::tex_backing::disc_reprotect(addr, len);
            super::rt_guard::reprotect_held(addr, len);
        }
    }

    fn before_host_write(&self, addr: usize, len: usize) {
        unsafe {
            super::fence_guard::before_host_write(addr, len);
            super::tex_backing::open_overlapping(addr, len);
        }
        super::rt_guard::superseded(addr, len);
    }

    fn release_for_gpu(&self, addr: usize, len: usize) {
        unsafe { super::tex_backing::open_overlapping(addr, len) };
        // No newer data reaches the memory here (the GPU may access it): holds on it stay. GPU writes end the holds
        // on their own bytes where they are encoded (note_gpu_guest_write, reports).
    }

    fn read_texture(&self, texture: usize, gen: u32, level: u32, layer: u32) -> Option<crate::gpu::Texels> {
        super::readback::read_texture(texture, gen, level, layer)
    }

    fn gpu_only_textures(&self, f: &mut dyn FnMut(crate::gpu::GpuOnlyTexture)) -> usize {
        super::readback::gpu_only_textures(f)
    }
}
