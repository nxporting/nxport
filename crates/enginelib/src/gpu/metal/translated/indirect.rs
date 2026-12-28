// Indirect draws and dispatches: their parameters are GPU memory read when the command runs, so nothing here reads them
// on the CPU. Multi-draw commands take their count from GPU memory too: a kernel copies the records and zeroes the instance
// count of those past the count, and as many indirect draws as the maximum then run from the copy.

use super::*;

const PREPARE: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct Params { uint max_draws; uint words; uint stride_words; uint pad; };
kernel void multi_draw_prepare(device const uint* src [[buffer(0)]], device const int* count [[buffer(1)]],
                               device uint* dst [[buffer(2)]], constant Params& p [[buffer(3)]],
                               uint i [[thread_position_in_grid]]) {
    if (i >= p.max_draws) return;
    for (uint k = 0; k < p.words; k++) dst[i * p.words + k] = src[i * p.stride_words + k];
    int n = count[0];
    if (n < 0 || uint(n) <= i) dst[i * p.words + 1] = 0;
}
"#;

impl Gfx {
    fn prepare_pipeline(&self) -> Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>> {
        static PIPE: Mutex<Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>>> = Mutex::new(None);
        let mut g = PIPE.lock().unwrap();
        if g.is_none() {
            let lib = self.device.newLibraryWithSource_options_error(&NSString::from_str(PREPARE), None).ok()?;
            let f = lib.newFunctionWithName(&NSString::from_str("multi_draw_prepare"))?;
            *g = self.device.newComputePipelineStateWithFunction_error(&f).ok();
        }
        g.clone()
    }

    /// nvnCommandBufferDrawArraysIndirect / DrawElementsIndirect and their multi-draw forms. `index`: the index type and
    /// the address of the index buffer; `count`: the address of the draw count, the maximum and the records' stride.
    pub(crate) unsafe fn draw_indirect(
        &self,
        st: &mut State,
        cb: &ProtocolObject<dyn MTLCommandBuffer>,
        mode: i32,
        index: Option<(i32, u64)>,
        args: u64,
        count: Option<(u64, i32, i64)>,
    ) {
        let words = if index.is_some() { 5usize } else { 4 };
        let (draws, stride) = match count {
            None => (1usize, words * 4),
            Some((_, max, stride)) => {
                if max <= 0 {
                    return;
                }
                (max as usize, stride.max(0) as usize)
            }
        };
        if stride % 4 != 0 || stride < words * 4 && draws > 1 {
            warn_once(format!("indirect-stride-{stride}"), format!("indirect draw: record stride {stride} is not a multiple of 4 holding a record: skipped"));
            return;
        }
        let shm = st.sh.clone();
        let span = (draws - 1) * stride + words * 4;
        let Some((abuf, aoff)) = ({
            let mut g = shm.lock().unwrap();
            self.guest_buffer_ro(&mut g, &mut st.cx, args, span)
        }) else {
            warn_once(format!("indirect-args-{args:x}"), format!("indirect draw: {args:#x} is outside every memory pool: skipped"));
            return;
        };
        let (mut abuf, mut aoff) = (abuf, aoff);
        if let Some((count_addr, _, _)) = count {
            let Some((cbuf, coff)) = ({
                let mut g = shm.lock().unwrap();
                self.guest_buffer_ro(&mut g, &mut st.cx, count_addr, 4)
            }) else {
                warn_once(format!("indirect-count-{count_addr:x}"), format!("multi-draw: the count at {count_addr:#x} is outside every memory pool: skipped"));
                return;
            };
            let Some(pipe) = self.prepare_pipeline() else {
                warn_once("indirect-prepare".into(), "multi-draw: its kernel did not compile: skipped".into());
                return;
            };
            let Some((dbuf, doff)) = st.cx.arena.alloc(&self.device, &vec![0u8; draws * words * 4]) else { return };
            let mut p = [0u8; 16];
            for (i, v) in [draws as u32, words as u32, (stride / 4) as u32, 0].iter().enumerate() {
                p[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            let Some((pbuf, poff)) = st.cx.arena.alloc(&self.device, &p) else { return };
            // Outside any render pass: the pass reopens (loading what was rendered) for the draws.
            self.end_encoder(st);
            let Some(cur) = st.cur_cb.clone() else { return };
            let issuer = &st.issuer;
            issuer.push(super::issuer::Op::CJoin(cur, "multi-draw count".into(), true));
            issuer.push(super::issuer::Op::CPipeline(pipe.clone()));
            issuer.push(super::issuer::Op::CBuf(abuf, aoff, 0));
            issuer.push(super::issuer::Op::CBuf(cbuf, coff, 1));
            issuer.push(super::issuer::Op::CBuf(dbuf.clone(), doff, 2));
            issuer.push(super::issuer::Op::CBuf(pbuf, poff, 3));
            let w = pipe.threadExecutionWidth().max(1);
            issuer.push(super::issuer::Op::CDispatch(
                MTLSize { width: draws.div_ceil(w), height: 1, depth: 1 },
                MTLSize { width: w, height: 1, depth: 1 },
            ));
            issuer.push(super::issuer::Op::CLinger);
            (abuf, aoff) = (dbuf, doff);
        }
        let (index_type, ibuf, ioff) = match index {
            None => (-1, 0usize, 0usize),
            Some((ty, addr)) => {
                if ty == 0 {
                    warn_once("indirect-u8".into(), "indirect draw: 8-bit indices cannot be widened without their count: skipped".into());
                    return;
                }
                let len = containing_pool_tail(addr);
                let Some((b, o)) = ({
                    let mut g = shm.lock().unwrap();
                    self.guest_buffer_ro(&mut g, &mut st.cx, addr, len)
                }) else {
                    warn_once(format!("indirect-index-{addr:x}"), format!("indirect draw: the index buffer {addr:#x} is outside every memory pool: skipped"));
                    return;
                };
                if o % 4 != 0 {
                    warn_once(format!("indirect-index-align-{addr:x}"), format!("indirect draw: the index buffer {addr:#x} is not 4-byte aligned in its buffer: skipped"));
                    return;
                }
                (ty, Retained::as_ptr(&b) as usize, o)
            }
        };
        // Pool buffers live for the run and arena chunks until their submit is complete: the draw holds their addresses.
        let call = DrawKind::Indirect { index_type, index_buf: ibuf, index_off: ioff, args_buf: Retained::as_ptr(&abuf) as usize, args_off: aoff, draws: draws as u32, stride: if count.is_some() { words * 4 } else { stride } as u32 };
        self.draw_translated(st, cb, mode, call);
    }
}

/// Bytes from `addr` to the end of its memory pool.
pub(super) fn containing_pool_tail(addr: u64) -> usize {
    let a = crate::nvn::api::translate_virtual(addr as usize);
    match crate::nvn::api::containing_pool(a, 1) {
        Some((base, size)) => (base + size).saturating_sub(a),
        None => 0,
    }
}
