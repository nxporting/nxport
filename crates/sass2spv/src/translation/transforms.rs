// Transformations after optimisation (Translation.Transforms). With the engine's accessor answers only these run:
// DrawParametersReplace (vertex), TexturePass, SharedStoreSmallIntCas (compute with shared memory) and ShufflePass.
// ForcePreciseEnable (reduced precision), VectorComponentSelect (vector indexing bug), SharedAtomicSignedCas (not
// SPIR-V) and the vertex / geometry as compute passes are never enabled.

use super::definitions::{FeatureFlags, NVN_BASE_INSTANCE_BYTE_OFFSET, NVN_BASE_VERTEX_BYTE_OFFSET, NVN_DRAW_INDEX_BYTE_OFFSET};
use super::helper_functions::HelperFunctionName;
use super::optimizations::utils::delete_node;
use super::geometry_mesh::{INPUT_BINDING, OUTPUT_BINDING, OUTPUT_HEADER};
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
    if matches!(stage, ShaderStage::Vertex | ShaderStage::TessellationEvaluation | ShaderStage::Geometry) && ctx.gpu.host_reduced_precision() {
        position_precise(ctx);
    }
    if ctx.rm.geometry_mesh.is_some() {
        run(ctx, geometry_to_arrays)?;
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
// Geometry stage -> a function over arrays in thread memory (translation/geometry_mesh.rs has the layout), for Metal.
// Sources: [io, location, prim_vertex, component] for a user attribute, [io, prim_vertex, component] for a builtin
// (attribute::generate_attribute_load), [io, location, component, value] for an output store. The outputs of the vertex
// being built live in local memory; EMIT_VERTEX appends them as a record. GlobalId holds (0, primitive id, invocation).
fn gc_emit(ctx: &mut TransformContext, at: NodeId, inst: I, dest: Option<crate::ir::OperandId>, srcs: &[crate::ir::OperandId]) -> NodeId {
    let node = ctx.ir.operation(inst, dest, srcs);
    ctx.ir.add_before(at, node)
}

fn gc_emit_sk(ctx: &mut TransformContext, at: NodeId, inst: I, sk: StorageKind, dest: Option<crate::ir::OperandId>, srcs: &[crate::ir::OperandId]) -> NodeId {
    let node = ctx.ir.operation_sk(inst, sk, dest, srcs);
    ctx.ir.add_before(at, node)
}

/// The record word a geometry input / output access names; None for what records do not hold.
fn gc_word(ctx: &TransformContext, n: NodeId, storage: StorageKind) -> Option<i32> {
    let g = ctx.rm.geometry_mesh.as_ref()?;
    let io = crate::ir::IoVariable::from_value(ctx.ir.value(ctx.ir.src(n, 0)));
    let is_store = ctx.ir.inst(n) == I::STORE;
    let last = ctx.ir.sources_count(n) - if is_store { 2 } else { 1 };
    match io {
        crate::ir::IoVariable::UserDefined => g.word(storage, io, ctx.ir.value(ctx.ir.src(n, 1)), ctx.ir.value(ctx.ir.src(n, last))),
        crate::ir::IoVariable::Position | crate::ir::IoVariable::ClipDistance => g.word(storage, io, 0, ctx.ir.value(ctx.ir.src(n, last))),
        _ => g.word(storage, io, 0, 0),
    }
}

fn gc_load_output_array(ctx: &mut TransformContext, at: NodeId, word: i32) -> crate::ir::OperandId {
    let d = ctx.ir.local();
    let (b, z, w) = (ctx.ir.const_i(OUTPUT_BINDING), ctx.ir.const_i(0), ctx.ir.const_i(word));
    gc_emit_sk(ctx, at, I::LOAD, StorageKind::StorageBuffer, Some(d), &[b, z, w]);
    d
}

fn gc_store_output_array(ctx: &mut TransformContext, at: NodeId, word: crate::ir::OperandId, value: crate::ir::OperandId) -> NodeId {
    let (b, z) = (ctx.ir.const_i(OUTPUT_BINDING), ctx.ir.const_i(0));
    gc_emit_sk(ctx, at, I::STORE, StorageKind::StorageBuffer, None, &[b, z, word, value])
}

fn gc_emit_vertex(ctx: &mut TransformContext, n: NodeId) -> NodeId {
    let g = ctx.rm.geometry_mesh.as_ref().unwrap();
    let (words, record, max) = (g.output.len() as i32, g.output_record_words(), g.max_output_vertices);
    let memory = ctx.rm.geometry_vertex_memory_id;
    let count = gc_load_output_array(ctx, n, 0);
    let slot = ctx.ir.local();
    let k = ctx.ir.const_i(max);
    gc_emit(ctx, n, I::MINIMUM_U32, Some(slot), &[count, k]);
    let offset = ctx.ir.local();
    let k = ctx.ir.const_i(record);
    gc_emit(ctx, n, I::MULTIPLY, Some(offset), &[slot, k]);
    let word_at = |ctx: &mut TransformContext, i: i32| {
        let d = ctx.ir.local();
        let k = ctx.ir.const_i(OUTPUT_HEADER + i);
        gc_emit(ctx, n, I::ADD, Some(d), &[offset, k]);
        d
    };
    let starts = gc_load_output_array(ctx, n, 1);
    let at = word_at(ctx, 0);
    gc_store_output_array(ctx, n, at, starts);
    for w in 0..words {
        let value = ctx.ir.local();
        let (m, k) = (ctx.ir.const_i(memory), ctx.ir.const_i(w));
        gc_emit_sk(ctx, n, I::LOAD, StorageKind::LocalMemory, Some(value), &[m, k]);
        let at = word_at(ctx, 1 + w);
        gc_store_output_array(ctx, n, at, value);
    }
    let next = ctx.ir.local();
    let one = ctx.ir.const_i(1);
    gc_emit(ctx, n, I::ADD, Some(next), &[count, one]);
    let (first, second, zero) = (ctx.ir.const_i(0), ctx.ir.const_i(1), ctx.ir.const_i(0));
    gc_store_output_array(ctx, n, first, next);
    gc_store_output_array(ctx, n, second, zero)
}

fn geometry_to_arrays(ctx: &mut TransformContext, n: NodeId) -> Result<NodeId, String> {
    let sk = ctx.ir.op(n).storage_kind;
    let new_node = match ctx.ir.inst(n) {
        I::EMIT_VERTEX => gc_emit_vertex(ctx, n),
        I::END_PRIMITIVE => {
            let (word, one) = (ctx.ir.const_i(1), ctx.ir.const_i(1));
            gc_store_output_array(ctx, n, word, one)
        }
        I::LOAD if sk == StorageKind::Input => {
            let io = crate::ir::IoVariable::from_value(ctx.ir.value(ctx.ir.src(n, 0)));
            if let Some(word) = gc_word(ctx, n, sk) {
                let stride = ctx.rm.geometry_mesh.as_ref().unwrap().input.len() as i32;
                let vertex = ctx.ir.src(n, if io == crate::ir::IoVariable::UserDefined { 2 } else { 1 });
                let dest = ctx.ir.dest(n).ok_or("geometry input load without dest")?;
                let (base, at) = (ctx.ir.local(), ctx.ir.local());
                let k = ctx.ir.const_i(stride);
                gc_emit(ctx, n, I::MULTIPLY, Some(base), &[vertex, k]);
                let k = ctx.ir.const_i(word);
                gc_emit(ctx, n, I::ADD, Some(at), &[base, k]);
                let (b, z) = (ctx.ir.const_i(INPUT_BINDING), ctx.ir.const_i(0));
                gc_emit_sk(ctx, n, I::LOAD, StorageKind::StorageBuffer, Some(dest), &[b, z, at])
            } else {
                let component = match io {
                    crate::ir::IoVariable::PrimitiveId => 1,
                    crate::ir::IoVariable::InvocationId => 2,
                    _ => return Ok(n),
                };
                let dest = ctx.ir.dest(n).ok_or("geometry input load without dest")?;
                let (g, c) = (ctx.ir.const_i(crate::ir::IoVariable::GlobalId as i32), ctx.ir.const_i(component));
                gc_emit_sk(ctx, n, I::LOAD, StorageKind::Input, Some(dest), &[g, c])
            }
        }
        I::LOAD if sk == StorageKind::Output => {
            let Some(word) = gc_word(ctx, n, sk) else { return Ok(n) };
            let dest = ctx.ir.dest(n).ok_or("geometry output load without dest")?;
            let (m, w) = (ctx.ir.const_i(ctx.rm.geometry_vertex_memory_id), ctx.ir.const_i(word));
            gc_emit_sk(ctx, n, I::LOAD, StorageKind::LocalMemory, Some(dest), &[m, w])
        }
        I::STORE if sk == StorageKind::Output => {
            let Some(word) = gc_word(ctx, n, sk) else { return Ok(n) };
            let value = ctx.ir.src(n, ctx.ir.sources_count(n) - 1);
            let (m, w) = (ctx.ir.const_i(ctx.rm.geometry_vertex_memory_id), ctx.ir.const_i(word));
            gc_emit_sk(ctx, n, I::STORE, StorageKind::LocalMemory, None, &[m, w, value])
        }
        _ => return Ok(n),
    };
    delete_node(ctx.ir, n);
    Ok(new_node)
}
