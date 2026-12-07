// Transformations after optimisation (Translation.Transforms). With the engine's accessor answers only these run:
// DrawParametersReplace (vertex), TexturePass, SharedStoreSmallIntCas (compute with shared memory) and ShufflePass.
// ForcePreciseEnable (reduced precision), VectorComponentSelect (vector indexing bug), SharedAtomicSignedCas (not
// SPIR-V) and the vertex / geometry as compute passes are never enabled.

use super::definitions::{FeatureFlags, NVN_BASE_INSTANCE_BYTE_OFFSET, NVN_BASE_VERTEX_BYTE_OFFSET, NVN_DRAW_INDEX_BYTE_OFFSET};
use super::helper_functions::HelperFunctionName;
use super::optimizations::utils::delete_node;
use super::TransformContext;
use crate::ir::{Instruction as I, Ir, NodeId, OperandType, StorageKind, TextureFlags};
use crate::types::{SamplerType, ShaderStage};

type Pass = fn(&mut TransformContext, NodeId) -> Result<NodeId, String>;

pub fn run_pass(ctx: &mut TransformContext) -> Result<(), String> {
    let stage = ctx.stage;
    let used = *ctx.used_features;
    if stage == ShaderStage::Vertex {
        run(ctx, draw_parameters_replace)?;
    }
    run(ctx, texture_pass)?;
    if stage == ShaderStage::Compute && used.has(FeatureFlags::SHARED_MEMORY) {
        run(ctx, shared_store_small_int_cas)?;
    }
    if ctx.used_features.has(FeatureFlags::SHUFFLE) {
        run(ctx, shuffle_pass)?;
    }
    if stage == ShaderStage::Geometry && used.has(FeatureFlags::VTG_AS_COMPUTE) {
        run(ctx, geometry_to_compute)?;
    }
    if stage == ShaderStage::Vertex && used.has(FeatureFlags::VTG_AS_COMPUTE) {
        run(ctx, vertex_to_capture)?;
    }
    if matches!(stage, ShaderStage::Vertex | ShaderStage::TessellationEvaluation | ShaderStage::Geometry) && ctx.gpu.host_reduced_precision() {
        position_precise(ctx);
    }
    Ok(())
}

/// Reduced precision lets the host compiler fuse floating-point operations, and two shaders computing the same position
/// can then round it differently (a depth pre-pass and its EQUAL colour pass failing in whole tiles under MoltenVK, even
/// with invariant positions). Every operation the position output depends on stays precise.
fn position_precise(ctx: &mut TransformContext) {
    use crate::ir::IoVariable;
    let ir = &mut *ctx.ir;
    let mut work: Vec<crate::ir::OperandId> = Vec::new();
    for &block in ctx.blocks {
        let mut node = ir.first_node(block);
        while let Some(n) = node {
            if ir.is_op(n) && ir.inst(n) == I::STORE && ir.op(n).storage_kind == StorageKind::Output && ir.sources_count(n) > 0 {
                let io = ir.src(n, 0);
                if ir.is_const(io) && ir.value(io) == IoVariable::Position as i32 {
                    work.extend(ir.sources(n).into_iter().skip(1));
                }
            }
            node = ir.next_node(n);
        }
    }
    let mut seen = std::collections::HashSet::new();
    while let Some(o) = work.pop() {
        let Some(n) = ir.asg_op(o) else { continue };
        if !seen.insert(n) {
            continue;
        }
        if ir.is_phi(n) {
            work.extend(ir.phi_node(n).sources.iter().map(|&(_, s)| s));
        } else {
            ir.op_mut(n).force_precise = true;
            work.extend(ir.sources(n));
        }
    }
}

fn run(ctx: &mut TransformContext, pass: Pass) -> Result<(), String> {
    for &block in ctx.blocks {
        let mut node = ctx.ir.first_node(block);
        while let Some(n) = node {
            let n = if ctx.ir.is_op(n) { pass(ctx, n)? } else { n };
            node = ctx.ir.next_node(n);
        }
    }
    Ok(())
}

fn draw_parameters_replace(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    // The accessor reports no constant buffer draw parameters: they are only noted as used.
    let ir = &*ctx.ir;
    for i in 0..ir.sources_count(n) {
        let src = ir.src(n, i);
        if ir.ty(src) == OperandType::ConstantBuffer && ir.opnd(src).cbuf_slot() == 0 {
            let off = ir.opnd(src).cbuf_offset();
            if off == NVN_BASE_VERTEX_BYTE_OFFSET / 4 || off == NVN_BASE_INSTANCE_BYTE_OFFSET / 4 || off == NVN_DRAW_INDEX_BYTE_OFFSET / 4 {
                *ctx.used_features |= FeatureFlags::DRAW_PARAMETERS;
                break;
            }
        }
    }
    Ok(n)
}

fn texture_pass(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    let Some(tex) = ctx.ir.tex(n).copied() else { return Ok(n) };
    insert_texel_fetch_scale(ctx, n)?;
    insert_texture_size_unscale(ctx, n)?;
    if ctx.ir.inst(n) == I::TEXTURE_SAMPLE {
        // Coordinates are always normalised and the host needs no gather bias, supports non-constant and gather offsets
        // and SNORM buffer textures, so the remaining rewrites have nothing to do.
        let flags = tex.flags;
        let is_bindless = flags.has(TextureFlags::BINDLESS);
        let is_indexed = ctx.rm.is_array_of_textures_or_images(tex.binding, false);
        if !is_bindless && !is_indexed && ctx.rm.cbuf_slot_and_handle_for_texture(tex.binding).is_some() && !flags.has(TextureFlags::INT_COORDS) {
            debug_assert!(ctx.gpu.texture_coord_normalized(0, 0));
        }
        debug_assert!(ctx.gpu.host_gather_bias_precision() == 0);
        debug_assert!(ctx.gpu.host_supports_texture_gather_offsets() && ctx.gpu.host_supports_non_constant_texture_offset());
    }
    Ok(n)
}

fn type_supports_scale(ty: SamplerType) -> bool {
    ty.base() == SamplerType::TEXTURE_2D
}

/// Integer coordinates of 2D textures and images are scaled by the render scale (a helper function call each).
fn insert_texel_fetch_scale(ctx: &mut TransformContext, n: NodeId) -> Result<(), String> {
    let tex = *ctx.ir.tex(n).unwrap();
    let inst = ctx.ir.inst(n);
    let is_bindless = tex.flags.has(TextureFlags::BINDLESS);
    let int_coords = tex.flags.has(TextureFlags::INT_COORDS);
    let is_image = inst == I::IMAGE_LOAD;
    let is_indexed = ctx.rm.is_array_of_textures_or_images(tex.binding, is_image);
    if !((inst == I::TEXTURE_SAMPLE || is_image) && (int_coords || is_image) && !is_bindless && !is_indexed && ctx.stage.supports_render_scale() && type_supports_scale(tex.ty)) {
        return Ok(());
    }
    let function_id = ctx.hfm.get_or_create_function_id(ctx.ir, HelperFunctionName::TexelFetchScale)?;
    let sampler_index = if is_image {
        ctx.rm.texture_descriptors_without_arrays_count() + ctx.rm.find_image_descriptor_index(tex.binding)
    } else {
        ctx.rm.find_texture_descriptor_index(tex.binding)
    };
    let coords_count = tex.ty.dimensions();
    let coords_index = if is_bindless { 1 } else { 0 };
    let ir = &mut *ctx.ir;
    for index in 0..coords_count {
        let scaled_coord = ir.local();
        let fid = ir.const_i(function_id);
        let coord = ir.src(n, (coords_index + index) as usize);
        let si = ir.const_i(sampler_index);
        let call_args = if ctx.stage == ShaderStage::Fragment {
            let idx = ir.const_i(index);
            vec![fid, coord, si, idx]
        } else {
            vec![fid, coord, si]
        };
        let call = ir.operation(I::CALL, Some(scaled_coord), &call_args);
        ir.add_before(n, call);
        ir.set_source(n, (coords_index + index) as usize, Some(scaled_coord));
    }
    Ok(())
}

/// Sizes of 2D textures are unscaled by the render scale after the query.
fn insert_texture_size_unscale(ctx: &mut TransformContext, n: NodeId) -> Result<(), String> {
    let tex = *ctx.ir.tex(n).unwrap();
    let is_bindless = tex.flags.has(TextureFlags::BINDLESS);
    let is_indexed = ctx.rm.is_array_of_textures_or_images(tex.binding, false);
    if !(ctx.ir.inst(n) == I::TEXTURE_QUERY_SIZE
        && ctx.ir.op(n).index < 2
        && !is_bindless
        && !is_indexed
        && ctx.stage.supports_render_scale()
        && type_supports_scale(tex.ty))
    {
        return Ok(());
    }
    let function_id = ctx.hfm.get_or_create_function_id(ctx.ir, HelperFunctionName::TextureSizeUnscale)?;
    let sampler_index = ctx.rm.find_texture_descriptor_index(tex.binding);
    let ir: &mut Ir = ctx.ir;
    for index in (0..ir.dests_count(n)).rev() {
        let dest = ir.get_dest(n, index).unwrap();
        let unscaled_size = ir.local();
        // Every use takes the unscaled size, before the call (itself a use of the original) exists.
        for use_op in ir.use_ops(dest).to_vec() {
            for s in 0..ir.sources_count(use_op) {
                if ir.get_source_opt(use_op, s) == Some(dest) {
                    ir.set_source(use_op, s, Some(unscaled_size));
                }
            }
        }
        let (fid, si) = (ir.const_i(function_id), ir.const_i(sampler_index));
        let call = ir.operation(I::CALL, Some(unscaled_size), &[fid, dest, si]);
        ir.add_after(n, call);
    }
    Ok(())
}

fn shared_store_small_int_cas(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    let sk = ctx.ir.op(n).storage_kind;
    let name = match sk {
        StorageKind::SharedMemory8 => HelperFunctionName::SharedStore8,
        StorageKind::SharedMemory16 => HelperFunctionName::SharedStore16,
        _ => return Ok(n),
    };
    if ctx.ir.inst(n) != I::STORE {
        return Ok(n);
    }
    let (memory_id, byte_offset, value) = (ctx.ir.src(n, 0), ctx.ir.src(n, 1), ctx.ir.src(n, 2));
    let function_id = ctx.hfm.get_or_create_function_id_with(ctx.ir, name, ctx.ir.value(memory_id))?;
    let fid = ctx.ir.const_i(function_id);
    let call = ctx.ir.operation(I::CALL, None, &[fid, byte_offset, value]);
    let new_node = ctx.ir.add_before(n, call);
    delete_node(ctx.ir, n);
    Ok(new_node)
}

/// Shuffles with a validity result become calls to helper functions that handle the segment mask and clamp.
fn shuffle_pass(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    let name = match ctx.ir.inst(n) {
        I::SHUFFLE => HelperFunctionName::Shuffle,
        I::SHUFFLE_DOWN => HelperFunctionName::ShuffleDown,
        I::SHUFFLE_UP => HelperFunctionName::ShuffleUp,
        I::SHUFFLE_XOR => HelperFunctionName::ShuffleXor,
        _ => return Ok(n),
    };
    if ctx.ir.sources_count(n) != 3 || ctx.ir.dests_count(n) != 2 {
        return Ok(n);
    }
    let function_id = ctx.hfm.get_or_create_shuffle_function_id(ctx.ir, name, ctx.gpu.host_subgroup_size())?;
    let ir = &mut *ctx.ir;
    let (result, valid) = (ir.get_dest(n, 0), ir.get_dest(n, 1).unwrap());
    let (value, index, mask) = (ir.src(n, 0), ir.src(n, 1), ir.src(n, 2));
    ir.set_dest_single(n, None);
    let fid = ir.const_i(function_id);
    let call = ir.operation(I::CALL, result, &[fid, value, index, mask, valid]);
    let new_node = ir.add_before(n, call);
    delete_node(ir, n);
    Ok(new_node)
}

// ---------------------------------------------------------------------------------------------------------------------
// Geometry stage -> compute kernel (VtG-as-compute; Metal/MoltenVK have no geometry stage). Ported from Ryujinx
// GeometryToCompute, adapted to our IR's source order ([io, prim_vertex, location, component] for a GS input load;
// [io, location, component, value] for an output store -- verified in emitter.rs). The kernel reads each input
// primitive-vertex's captured record from the VertexOutput storage buffer, stages this invocation's output vertex in
// local memory, and on emit_vertex flushes it to the output vertex buffer + appends an index; end_primitive writes a
// -1 restart marker. Grid = input primitive count x invocations; primitive id = GlobalId[1]*vertexCount + GlobalId[0].
//
// NOT YET WIRED (gate not added to run_pass) and NOT runtime-verified: it becomes live only with the VtG-as-compute
// enablement (build GeoReservations from the paired VS's output usage, allocate the local arrays, declare the SSBOs +
// VertexInfo cbuf), the MSL kernel emission path, the VS-capture, and the engine dispatch. See work/notes/
// geometry_replay_plan.md. Kept here, compiling and reviewable against the Ryujinx source, as the core translator piece.
const VERTEX_COUNTS_FIELD: i32 = 0; // VertexInfoBufferField.VertexCounts

fn gc_emit(ctx: &mut TransformContext, at: NodeId, inst: I, dest: Option<crate::ir::OperandId>, srcs: &[crate::ir::OperandId]) -> NodeId {
    let node = ctx.ir.operation(inst, dest, srcs);
    ctx.ir.add_before(at, node)
}
fn gc_emit_sk(ctx: &mut TransformContext, at: NodeId, inst: I, sk: StorageKind, dest: Option<crate::ir::OperandId>, srcs: &[crate::ir::OperandId]) -> NodeId {
    let node = ctx.ir.operation_sk(inst, sk, dest, srcs);
    ctx.ir.add_before(at, node)
}

fn gc_io(ctx: &TransformContext, n: NodeId) -> crate::ir::IoVariable {
    crate::ir::IoVariable::from_value(ctx.ir.value(ctx.ir.src(n, 0)))
}

/// The record word offset for a GS input/output access, via the reservations map; None for a non-captured builtin.
fn gc_offset(ctx: &TransformContext, n: NodeId, storage: StorageKind) -> Option<i32> {
    let r = ctx.rm.reservations.as_ref()?;
    let io = gc_io(ctx, n);
    let is_store = ctx.ir.inst(n) == I::STORE;
    if io == crate::ir::IoVariable::UserDefined {
        // input: [io, prim_vertex, location, component]; output store: [io, location, component, value].
        let (loc_i, comp_i) = if storage == StorageKind::Input { (2, 3) } else { (1, 2) };
        let location = ctx.ir.value(ctx.ir.src(n, loc_i));
        let component = ctx.ir.value(ctx.ir.src(n, comp_i));
        r.user_offset(storage, location, component)
    } else if matches!(io, crate::ir::IoVariable::Position | crate::ir::IoVariable::ClipDistance) {
        // vector builtin: the component is the last source (before the value for a store).
        let comp_i = ctx.ir.sources_count(n) - if is_store { 2 } else { 1 };
        let component = ctx.ir.value(ctx.ir.src(n, comp_i));
        r.builtin_offset(storage, io, component)
    } else {
        r.builtin_offset(storage, io, 0)
    }
}

fn gc_increment_local(ctx: &mut TransformContext, at: NodeId, mem: i32) -> crate::ir::OperandId {
    // The counter is a one-element local-memory array; load/store element 0 (our MSL emits local memory as arrays).
    let old = ctx.ir.local();
    let m = ctx.ir.const_i(mem);
    let z = ctx.ir.const_i(0);
    gc_emit_sk(ctx, at, I::LOAD, StorageKind::LocalMemory, Some(old), &[m, z]);
    let new = ctx.ir.local();
    let one = ctx.ir.const_i(1);
    gc_emit(ctx, at, I::ADD, Some(new), &[old, one]);
    let m2 = ctx.ir.const_i(mem);
    let z2 = ctx.ir.const_i(0);
    gc_emit_sk(ctx, at, I::STORE, StorageKind::LocalMemory, None, &[m2, z2, new]);
    old
}

fn gc_global_id(ctx: &mut TransformContext, at: NodeId, comp: i32) -> crate::ir::OperandId {
    let d = ctx.ir.local();
    let g = ctx.ir.const_i(crate::ir::IoVariable::GlobalId as i32);
    let c = ctx.ir.const_i(comp);
    gc_emit_sk(ctx, at, I::LOAD, StorageKind::Input, Some(d), &[g, c]);
    d
}

fn gc_vertex_count(ctx: &mut TransformContext, at: NodeId) -> crate::ir::OperandId {
    let vinfo = ctx.rm.reservations.as_ref().unwrap().vertex_info_cb_binding;
    let d = ctx.ir.local();
    let b = ctx.ir.const_i(vinfo);
    let f = ctx.ir.const_i(VERTEX_COUNTS_FIELD);
    let z = ctx.ir.const_i(0);
    gc_emit_sk(ctx, at, I::LOAD, StorageKind::ConstantBuffer, Some(d), &[b, f, z]);
    d
}

fn gc_primitive_id(ctx: &mut TransformContext, at: NodeId, dest: crate::ir::OperandId) -> NodeId {
    let vc = gc_vertex_count(ctx, at);
    let vid = gc_global_id(ctx, at, 0);
    let iid = gc_global_id(ctx, at, 1);
    let base = ctx.ir.local();
    gc_emit(ctx, at, I::MULTIPLY, Some(base), &[iid, vc]);
    gc_emit(ctx, at, I::ADD, Some(dest), &[base, vid])
}

fn gc_base_offset(ctx: &mut TransformContext, at: NodeId, stride: i32, threads: i32) -> crate::ir::OperandId {
    let prim = ctx.ir.local();
    let _ = gc_primitive_id(ctx, at, prim);
    let base = ctx.ir.local();
    let s = ctx.ir.const_i(stride);
    gc_emit(ctx, at, I::MULTIPLY, Some(base), &[prim, s]);
    let inv = gc_global_id(ctx, at, 2);
    let inv_off = ctx.ir.local();
    let s2 = ctx.ir.const_i(stride / threads.max(1));
    gc_emit(ctx, at, I::MULTIPLY, Some(inv_off), &[inv, s2]);
    let combined = ctx.ir.local();
    gc_emit(ctx, at, I::ADD, Some(combined), &[base, inv_off]);
    combined
}

/// vertexElemOffset = (GlobalId[1]*vertexCount + topoRemap[primVertex]) * InputSizePerInvocation + elementOffset.
fn gc_vertex_offset(ctx: &mut TransformContext, at: NodeId, element_offset: i32, prim_vertex: crate::ir::OperandId) -> crate::ir::OperandId {
    let (remap_mem, in_stride) = {
        let r = ctx.rm.reservations.as_ref().unwrap();
        (ctx.rm.local_topology_remap_memory_id, r.input_size_per_invocation)
    };
    let vc = gc_vertex_count(ctx, at);
    let prim_in = ctx.ir.local();
    let m = ctx.ir.const_i(remap_mem);
    gc_emit_sk(ctx, at, I::LOAD, StorageKind::LocalMemory, Some(prim_in), &[m, prim_vertex]);
    let iid = gc_global_id(ctx, at, 1);
    let base = ctx.ir.local();
    gc_emit(ctx, at, I::MULTIPLY, Some(base), &[iid, vc]);
    let vidx = ctx.ir.local();
    gc_emit(ctx, at, I::ADD, Some(vidx), &[base, prim_in]);
    let vbase = ctx.ir.local();
    let s = ctx.ir.const_i(in_stride);
    gc_emit(ctx, at, I::MULTIPLY, Some(vbase), &[vidx, s]);
    if element_offset != 0 {
        let v = ctx.ir.local();
        let c = ctx.ir.const_i(element_offset);
        gc_emit(ctx, at, I::ADD, Some(v), &[vbase, c]);
        v
    } else {
        vbase
    }
}

fn gc_generate_emit_vertex(ctx: &mut TransformContext, n: NodeId) -> NodeId {
    let (vb, ib, stride) = {
        let r = ctx.rm.reservations.as_ref().unwrap();
        (r.geometry_vertex_output_sb_binding, r.geometry_index_output_sb_binding, r.output_size_per_invocation)
    };
    let (vdata, vcount_id, icount_id) = (
        ctx.rm.local_vertex_data_memory_id,
        ctx.rm.local_geo_output_vertex_count_id,
        ctx.rm.local_geo_output_index_count_id,
    );
    let max_out = ctx.definitions.max_output_vertices;
    let threads = ctx.definitions.threads_per_input_primitive.max(1);
    let idx_stride = ctx.definitions.geometry_output_index_buffer_stride();

    let out_prim_vertex = gc_increment_local(ctx, n, vcount_id);
    let base_vertex_off = gc_base_offset(ctx, n, max_out * threads, threads);
    let out_base_vertex = ctx.ir.local();
    gc_emit(ctx, n, I::ADD, Some(out_base_vertex), &[base_vertex_off, out_prim_vertex]);

    let out_prim_index = gc_increment_local(ctx, n, icount_id);
    let base_index_off = gc_base_offset(ctx, n, idx_stride, threads);
    let out_base_index = ctx.ir.local();
    gc_emit(ctx, n, I::ADD, Some(out_base_index), &[base_index_off, out_prim_index]);

    let ib_b = ctx.ir.const_i(ib);
    let z = ctx.ir.const_i(0);
    gc_emit_sk(ctx, n, I::STORE, StorageKind::StorageBuffer, None, &[ib_b, z, out_base_index, out_base_vertex]);

    let base_off = ctx.ir.local();
    let s = ctx.ir.const_i(stride);
    gc_emit(ctx, n, I::MULTIPLY, Some(base_off), &[out_base_vertex, s]);

    let mut last = n;
    for offset in 0..stride {
        let vo = if offset > 0 {
            let v = ctx.ir.local();
            let c = ctx.ir.const_i(offset);
            gc_emit(ctx, n, I::ADD, Some(v), &[base_off, c]);
            v
        } else {
            base_off
        };
        let val = ctx.ir.local();
        let m = ctx.ir.const_i(vdata);
        let o = ctx.ir.const_i(offset);
        gc_emit_sk(ctx, n, I::LOAD, StorageKind::LocalMemory, Some(val), &[m, o]);
        let vb_b = ctx.ir.const_i(vb);
        let z2 = ctx.ir.const_i(0);
        last = gc_emit_sk(ctx, n, I::STORE, StorageKind::StorageBuffer, None, &[vb_b, z2, vo, val]);
    }
    last
}

fn gc_generate_end_primitive(ctx: &mut TransformContext, n: NodeId) -> NodeId {
    let ib = ctx.rm.reservations.as_ref().unwrap().geometry_index_output_sb_binding;
    let threads = ctx.definitions.threads_per_input_primitive.max(1);
    let idx_stride = ctx.definitions.geometry_output_index_buffer_stride();
    let icount_id = ctx.rm.local_geo_output_index_count_id;
    let out_prim_index = gc_increment_local(ctx, n, icount_id);
    let base_index_off = gc_base_offset(ctx, n, idx_stride, threads);
    let out_base_index = ctx.ir.local();
    gc_emit(ctx, n, I::ADD, Some(out_base_index), &[base_index_off, out_prim_index]);
    let ib_b = ctx.ir.const_i(ib);
    let z = ctx.ir.const_i(0);
    let neg1 = ctx.ir.const_i(-1);
    gc_emit_sk(ctx, n, I::STORE, StorageKind::StorageBuffer, None, &[ib_b, z, out_base_index, neg1])
}

#[allow(dead_code)]
fn geometry_to_compute(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    if ctx.stage != ShaderStage::Geometry {
        return Ok(n);
    }
    let inst = ctx.ir.inst(n);
    let sk = ctx.ir.op(n).storage_kind;
    let new_node = match inst {
        I::EMIT_VERTEX => gc_generate_emit_vertex(ctx, n),
        I::END_PRIMITIVE => gc_generate_end_primitive(ctx, n),
        I::LOAD if sk == StorageKind::Input => {
            let io = gc_io(ctx, n);
            if let Some(off) = gc_offset(ctx, n, StorageKind::Input) {
                // input primitive-vertex read -> load from the capture storage buffer.
                let prim_vertex = ctx.ir.src(n, 1); // [io, prim_vertex, ...]
                let elem_off = gc_vertex_offset(ctx, n, off, prim_vertex);
                let binding = ctx.rm.reservations.as_ref().unwrap().vertex_output_sb_binding;
                let dest = ctx.ir.dest(n).ok_or("geometry input load without dest")?;
                let b = ctx.ir.const_i(binding);
                let z = ctx.ir.const_i(0);
                gc_emit_sk(ctx, n, I::LOAD, StorageKind::StorageBuffer, Some(dest), &[b, z, elem_off])
            } else {
                match io {
                    crate::ir::IoVariable::InvocationId => {
                        let d = ctx.ir.dest(n).ok_or("invocation id load without dest")?;
                        let g = gc_global_id(ctx, n, 2);
                        gc_emit(ctx, n, I::COPY, Some(d), &[g])
                    }
                    crate::ir::IoVariable::PrimitiveId => {
                        let d = ctx.ir.dest(n).ok_or("primitive id load without dest")?;
                        gc_primitive_id(ctx, n, d)
                    }
                    _ => n, // GlobalId / subgroup masks: valid, leave as is.
                }
            }
        }
        I::LOAD if sk == StorageKind::Output => {
            if let Some(off) = gc_offset(ctx, n, StorageKind::Output) {
                let mem = ctx.rm.local_vertex_data_memory_id;
                let dest = ctx.ir.dest(n).ok_or("geometry output load without dest")?;
                let m = ctx.ir.const_i(mem);
                let o = ctx.ir.const_i(off);
                gc_emit_sk(ctx, n, I::LOAD, StorageKind::LocalMemory, Some(dest), &[m, o])
            } else {
                n
            }
        }
        I::STORE if sk == StorageKind::Output => {
            if let Some(off) = gc_offset(ctx, n, StorageKind::Output) {
                let value = ctx.ir.src(n, ctx.ir.sources_count(n) - 1);
                let mem = ctx.rm.local_vertex_data_memory_id;
                let m = ctx.ir.const_i(mem);
                let o = ctx.ir.const_i(off);
                gc_emit_sk(ctx, n, I::STORE, StorageKind::LocalMemory, None, &[m, o, value])
            } else {
                n
            }
        }
        _ => n,
    };
    if new_node != n {
        delete_node(ctx.ir, n);
    }
    Ok(new_node)
}

// ---------------------------------------------------------------------------------------------------------------------
// Vertex stage -> capture (the VS-capture of VtG-as-compute): the feeding vertex shader keeps its native vertex fetch but
// writes each vertex's outputs into the VertexOutput storage buffer (the records a geometry kernel then reads), instead of
// to the rasterizer. One record per (instance, vertex) at (instance*vertexCount + vertex) * output_stride + word. The
// shader stays a vertex function with no rasterizer output (the engine draws it with rasterization disabled). Enabled for
// a Vertex stage when Host::vtg_capture is set (the engine pairs a VS-capture with each geometry draw).
fn vc_load_builtin(ctx: &mut TransformContext, at: NodeId, io: crate::ir::IoVariable) -> crate::ir::OperandId {
    let d = ctx.ir.local();
    let v = ctx.ir.const_i(io as i32);
    gc_emit_sk(ctx, at, I::LOAD, StorageKind::Input, Some(d), &[v]);
    d
}

// base word for this invocation's record: (InstanceIndex * vertexCount + VertexIndex) * output_stride.
fn vc_capture_base(ctx: &mut TransformContext, at: NodeId) -> crate::ir::OperandId {
    let stride = ctx.rm.reservations.as_ref().unwrap().output_size_per_invocation;
    let count = gc_vertex_count(ctx, at);
    let vid = vc_load_builtin(ctx, at, crate::ir::IoVariable::VertexIndex);
    let iid = vc_load_builtin(ctx, at, crate::ir::IoVariable::InstanceIndex);
    let base = ctx.ir.local();
    gc_emit(ctx, at, I::MULTIPLY, Some(base), &[iid, count]);
    let idx = ctx.ir.local();
    gc_emit(ctx, at, I::ADD, Some(idx), &[base, vid]);
    let word = ctx.ir.local();
    let s = ctx.ir.const_i(stride);
    gc_emit(ctx, at, I::MULTIPLY, Some(word), &[idx, s]);
    word
}

fn vertex_to_capture(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    if ctx.stage != ShaderStage::Vertex {
        return Ok(n);
    }
    if ctx.ir.inst(n) == I::STORE && ctx.ir.op(n).storage_kind == StorageKind::Output {
        if let Some(off) = gc_offset(ctx, n, StorageKind::Output) {
            let value = ctx.ir.src(n, ctx.ir.sources_count(n) - 1);
            let binding = ctx.rm.reservations.as_ref().unwrap().vertex_output_sb_binding;
            let base = vc_capture_base(ctx, n);
            let addr = if off != 0 {
                let a = ctx.ir.local();
                let o = ctx.ir.const_i(off);
                gc_emit(ctx, n, I::ADD, Some(a), &[base, o]);
                a
            } else {
                base
            };
            let b = ctx.ir.const_i(binding);
            let z = ctx.ir.const_i(0);
            let new = gc_emit_sk(ctx, n, I::STORE, StorageKind::StorageBuffer, None, &[b, z, addr, value]);
            delete_node(ctx.ir, n);
            return Ok(new);
        }
        // An output the capture layout does not cover (not in the offset map): drop the store (not captured).
    }
    Ok(n)
}
